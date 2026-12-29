//! 玩家状态按分区惰性解析，按存档键序编码全量响应。
//! 写入使相关缓存失效，持久化按分区标脏，客户端增量按脏路径投影。

mod delta;
mod dungeon;
mod economy;
mod evidence;

pub use dungeon::{DungeonStageEntry, DungeonStageField};
pub use economy::WalletCurrency;
pub use evidence::{ExecutionEvidence, Grant};
mod path;
pub use path::{ObjectRow, ObjectSnapshot};
mod changes;
pub use changes::{ChangedPartition, ChangedPartitions, PartitionEncodeCache};
mod slots;
mod snapshot;
pub use snapshot::MEDAL_BOARD_FIELDS;
mod transaction;
pub use transaction::{ObjectStamp, PartitionStamp};

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::Value;

use slots::{encode_key_json, split_top_object, Obj, SplitData, Val};

#[derive(Clone)]
enum Raw {
    /// 与种子/快照缓冲共享的区间（零拷贝）。
    Shared(Arc<Vec<u8>>, Range<usize>),
    /// 自有字节（导入时规范化出来的分区）。
    Owned(Arc<Vec<u8>>),
    /// 低内存模式下的分区，解压后仍是原来的 JSON。
    Packed {
        bytes: Arc<[u8]>,
        json_len: usize,
        from_tree: bool,
    },
}

impl Raw {
    fn try_pack(json: &[u8], from_tree: bool) -> Option<Self> {
        // 小分区的压缩收益有限，避免给频繁读取的状态字段增加解压开销。
        if json.len() < 4096 {
            return None;
        }
        let bytes = lz4_flex::compress(json);
        (bytes.len() < json.len()).then(|| Self::Packed {
            bytes: bytes.into(),
            json_len: json.len(),
            from_tree,
        })
    }

    fn size_hint(&self) -> usize {
        match self {
            Raw::Shared(_, range) => range.len(),
            Raw::Owned(bytes) => bytes.len(),
            Raw::Packed { json_len, .. } => *json_len,
        }
    }

    fn write_into(&self, out: &mut Vec<u8>) {
        match self {
            Raw::Shared(buffer, range) => out.extend_from_slice(&buffer[range.clone()]),
            Raw::Owned(bytes) => out.extend_from_slice(bytes),
            Raw::Packed { bytes, json_len, .. } => {
                let start = out.len();
                out.resize(start + *json_len, 0);
                let written = lz4_flex::decompress_into(bytes, &mut out[start..])
                    .expect("in-memory partition was compressed by LZ4");
                assert_eq!(written, *json_len);
            }
        }
    }

    fn parse_object(&self) -> Result<Obj> {
        match self {
            Raw::Shared(buffer, range) => Obj::parse_object(&buffer[range.clone()]),
            Raw::Owned(bytes) => Obj::parse_object(bytes),
            Raw::Packed { bytes, json_len, .. } => {
                let json = lz4_flex::decompress(bytes, *json_len)?;
                Obj::parse_object(&json)
            }
        }
    }

    fn shares_bytes(&self, other: &Self) -> bool {
        match (self, other) {
            (Raw::Shared(left, left_range), Raw::Shared(right, right_range)) => {
                Arc::ptr_eq(left, right) && left_range == right_range
            }
            (Raw::Owned(left), Raw::Owned(right)) => Arc::ptr_eq(left, right),
            (Raw::Packed { bytes: left, .. }, Raw::Packed { bytes: right, .. }) => {
                Arc::ptr_eq(left, right)
            }
            _ => false,
        }
    }
}

/// 服务端扩展分区随快照和 WAL 恢复，不进入客户端全量或增量响应。
pub const EXT_PARTITION: &str = "dnExt";

struct PartitionKey {
    name: String,
    json: Vec<u8>,
}

enum Replacement {
    Online,
    Restore,
}

#[derive(Clone)]
enum PendingModification {
    Clean,
    Paths(Vec<Vec<String>>),
    Whole,
}

impl PendingModification {
    fn extend(&mut self, paths: impl IntoIterator<Item = Vec<String>>) {
        match self {
            Self::Clean => *self = Self::Paths(paths.into_iter().collect()),
            Self::Paths(pending) => pending.extend(paths),
            Self::Whole => {}
        }
    }
}

#[derive(Clone)]
struct Partition {
    key: Arc<PartitionKey>,
    /// 原始分区字节，或与解析树相符的压缩字节。
    raw: Option<Raw>,
    tree: Option<Arc<Obj>>,
    /// 最近一次原始表示的长度，仅用于编码缓冲区预分配。
    size_hint: usize,
    modified: PendingModification,
    /// 自上次落库以来被修改（与 delta 脏位分离：delta 每次响应后清空）。
    persist_dirty: bool,
    last_write: Option<&'static std::panic::Location<'static>>,
}

impl Partition {
    fn new(key: String, raw: Option<Raw>) -> Self {
        Self {
            key: Arc::new(PartitionKey { json: encode_key_json(&key), name: key }),
            size_hint: raw.as_ref().map_or(2, Raw::size_hint),
            raw,
            tree: None,
            modified: PendingModification::Clean,
            persist_dirty: false,
            last_write: None,
        }
    }

    fn write_into(&self, out: &mut Vec<u8>) {
        if let Some(raw) = &self.raw {
            raw.write_into(out);
        } else if let Some(tree) = &self.tree {
            tree.encode(out);
        } else {
            out.extend_from_slice(b"{}");
        }
    }

    fn encoded(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.size_hint);
        self.write_into(&mut out);
        out
    }

    fn encoded_view(&self) -> std::borrow::Cow<'_, [u8]> {
        use std::borrow::Cow;
        match &self.raw {
            Some(Raw::Shared(buffer, range)) => Cow::Borrowed(&buffer[range.clone()]),
            Some(Raw::Owned(bytes)) => Cow::Borrowed(bytes),
            _ => Cow::Owned(self.encoded()),
        }
    }

    fn tree_ref(&mut self) -> Result<&Arc<Obj>> {
        let slot = match &mut self.tree {
            Some(tree) => return Ok(tree),
            slot @ None => slot,
        };
        let tree = match &self.raw {
            Some(raw) => raw.parse_object()?,
            None => Obj::empty(),
        };
        // 导入字节解析后可能规范化键，只有槽树自身编码的压缩字节可跨只读访问复用。
        if !matches!(self.raw, Some(Raw::Packed { from_tree: true, .. })) {
            self.raw = None;
        }
        Ok(slot.insert(Arc::new(tree)))
    }

    /// 快照共享期间只在写入所属分区时复制槽树。
    fn tree_mut(&mut self) -> Result<&mut Obj> {
        self.tree_ref()?;
        self.raw = None;
        Ok(Arc::make_mut(self.tree.as_mut().expect("tree is present")))
    }

    fn has_reusable_content(&self) -> bool {
        self.raw.is_some()
            || self.tree.as_ref().is_some_and(|tree| Arc::strong_count(tree) > 1)
    }
}

/// 客户端全量响应及派生刷新证明共用的公开状态标记；同一公开状态的候选态共享。
#[derive(Clone)]
pub struct ClientStamp(Arc<()>);

impl ClientStamp {
    pub fn matches(&self, state: &PlayerState) -> bool {
        state.client_stamp.as_ref().is_some_and(|other| Arc::ptr_eq(&self.0, &other.0))
    }
}

pub struct PlayerState {
    parts: Vec<Partition>,
    index: Arc<HashMap<String, usize>>,
    version: u64,
    client_stamp: Option<ClientStamp>,
    cached_user_bytes: Option<Vec<u8>>,
    deleted: Vec<DeletedValue>,
    evidence: Option<Arc<ExecutionEvidence>>,
}

#[derive(Clone)]
struct DeletedValue {
    path: Vec<String>,
    // 同一响应内重建对象时，客户端还需要删除旧对象中没有恢复的键。
    object: Option<Arc<Obj>>,
}

// 整个分区待发时省略路径，终态由快照提供。
type PendingModificationRow = (String, Option<Vec<Vec<String>>>);
type PendingDeletionRow = (Vec<String>, Option<String>);

impl PlayerState {
    pub fn restore_pending_delta(&mut self, bytes: &[u8]) -> Result<()> {
        let (modified, rows): (Vec<PendingModificationRow>, Vec<PendingDeletionRow>) =
            dtnext_json::from_slice(bytes)?;
        let mut values = Vec::with_capacity(rows.len());
        for (path, old) in rows {
            anyhow::ensure!(path.len() >= 2, "invalid pending deletion path");
            if path[0] == EXT_PARTITION { continue; }
            let object = old.as_deref().map(|old| Obj::parse_object(old.as_bytes()))
                .transpose()?.map(Arc::new);
            values.push(DeletedValue { path, object });
        }
        let mut pending = Vec::with_capacity(modified.len());
        for (key, paths) in modified {
            anyhow::ensure!(key != EXT_PARTITION, "invalid pending delta partition");
            let &idx = self.index.get(&key).ok_or_else(|| anyhow!("missing pending delta partition {key}"))?;
            pending.push((idx, paths));
        }
        // 快照已保存终态，全部解析成功后只恢复客户端投递标记。
        for (idx, paths) in pending {
            let modified = &mut self.parts[idx].modified;
            match paths {
                Some(paths) => modified.extend(paths),
                None => *modified = PendingModification::Whole,
            }
        }
        self.deleted.extend(values);
        Ok(())
    }

    pub fn encode_pending_delta(&self) -> Result<Option<Vec<u8>>> {
        let modified: Vec<_> = self.parts.iter()
            .filter(|part| part.key.name != EXT_PARTITION)
            .filter_map(|part| match &part.modified {
                PendingModification::Clean => None,
                PendingModification::Paths(paths) => Some((&part.key.name, Some(paths))),
                PendingModification::Whole => Some((&part.key.name, None)),
            })
            .collect();
        if modified.is_empty() && self.deleted.is_empty() {
            return Ok(None);
        }
        let rows: Vec<_> = self.deleted.iter().map(|removed| {
            let old = removed.object.as_ref().map(|object| {
                let mut shape = Vec::new();
                object.encode_deletion_shape(&mut shape);
                String::from_utf8(shape).expect("deletion shape is JSON")
            });
            (&removed.path, old)
        }).collect();
        Ok(Some(serde_json::to_vec(&(modified, rows))?))
    }

    pub fn from_save_json(bytes: &[u8]) -> Result<Self> {
        let value: Value =
            dtnext_json::from_slice(bytes).map_err(|err| anyhow!("parse save json: {err}"))?;
        let compact =
            serde_json::to_vec(&value).map_err(|err| anyhow!("normalize save json: {err}"))?;
        Self::from_save_shared(Arc::new(compact))
    }

    pub fn from_save_str(text: &str) -> Result<Self> {
        Self::from_save_json(text.as_bytes())
    }

    /// 从紧凑存档 JSON 导入，分区字节与传入缓冲共享（多玩家种子零拷贝）。
    pub fn from_save_shared(bytes: Arc<Vec<u8>>) -> Result<Self> {
        let split = split_top_object(&bytes).map_err(|err| anyhow!("parse save json: {err}"))?;
        let mut parts = Vec::with_capacity(split.len());
        let mut index = HashMap::with_capacity(split.len());
        for part in split {
            let raw = match part.data {
                SplitData::Slice(range) => Raw::Shared(Arc::clone(&bytes), range),
                SplitData::Owned(data) => Raw::Owned(Arc::new(data)),
            };
            index.insert(part.key.clone(), parts.len());
            parts.push(Partition::new(part.key, Some(raw)));
        }
        Ok(Self {
            parts,
            index: Arc::new(index),
            version: 0,
            client_stamp: None,
            cached_user_bytes: None,
            deleted: Vec::new(),
            evidence: None,
        })
    }

    pub fn from_parts(parts: Vec<(String, Vec<u8>)>) -> Result<Self> {
        let mut list = Vec::with_capacity(parts.len());
        let mut index = HashMap::with_capacity(parts.len());
        for (key, bytes) in parts {
            index.insert(key.clone(), list.len());
            list.push(Partition::new(key, Some(Raw::Owned(Arc::new(bytes)))));
        }
        Ok(Self {
            parts: list,
            index: Arc::new(index),
            version: 0,
            client_stamp: None,
            cached_user_bytes: None,
            deleted: Vec::new(),
            evidence: None,
        })
    }

    /// 未配置 seed_save 时用于登录和同步的最小状态。
    pub fn default_minimal() -> Self {
        Self::from_save_str(MINIMAL_SAVE).expect("minimal save is valid json")
    }

    pub fn partition_keys(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|p| p.key.name.as_str())
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn uid(&mut self) -> Option<String> {
        self.get_str(&["status", "uid"])
    }

    pub fn client_stamp(&mut self) -> ClientStamp {
        self.client_stamp.get_or_insert_with(|| ClientStamp(Arc::new(()))).clone()
    }

    /// 释放派生缓存和解析树，保留分区内容、版本及两类脏位。
    pub fn compact_memory(&mut self) {
        self.cached_user_bytes = None;
        for part in &mut self.parts {
            if let Some(tree) = part.tree.take() {
                if part.raw.is_some() {
                    continue;
                }
                let mut json = Vec::with_capacity(part.size_hint);
                tree.encode(&mut json);
                drop(tree);
                part.size_hint = json.len();
                part.raw = Some(
                    Raw::try_pack(&json, true).unwrap_or_else(|| Raw::Owned(Arc::new(json))),
                );
            } else if let Some(Raw::Owned(json)) = &part.raw {
                if let Some(packed) = Raw::try_pack(json, false) {
                    part.raw = Some(packed);
                }
            }
        }
    }

    /// 规则给出各行的新计时和可选心情值；所有行准备成功后才更新槽树。
    #[track_caller]
    pub fn update_building_char_ap(
        &mut self,
        mut project: impl FnMut(ObjectRow<'_>) -> Result<Option<(f64, Option<f64>)>>,
    ) -> Result<usize> {
        let Some(&idx) = self.index.get("building") else { return Ok(0) };
        let part = &mut self.parts[idx];
        let Some(chars) = part.tree_ref()?.get("chars").and_then(Val::as_object) else {
            return Ok(0);
        };
        let mut pending = Vec::new();
        for (inst, value) in chars.shared_entries() {
            let Some(row) = value.as_object() else { continue };
            let Some((time, ap)) = project(ObjectRow(value))? else { continue };
            let time = row.changed_f64("lastApAddTime", time)?;
            let ap = match ap {
                Some(ap) => row.changed_f64("ap", ap)?,
                None => None,
            };
            if time.is_some() || ap.is_some() {
                pending.push((Arc::clone(inst), time, ap));
            }
        }
        if pending.is_empty() { return Ok(0); }

        let whole = matches!(part.modified, PendingModification::Whole);
        let chars = part.tree_mut()?.child_mut("chars").expect("prepared building chars");
        let mut dirty = Vec::new();
        let mut advanced = 0;
        for (inst, time, ap) in pending {
            advanced += usize::from(time.is_some());
            let row = chars.child_mut(&inst).expect("prepared building character");
            for (field, value) in [("lastApAddTime", time), ("ap", ap)] {
                if let Some(value) = value {
                    row.set(field, value);
                    if !whole {
                        dirty.push(vec!["chars".into(), inst.to_string(), field.into()]);
                    }
                }
            }
        }
        if let Some(modified) = self.record_write(idx) {
            modified.extend(dirty);
        }
        Ok(advanced)
    }

    /// 干员实例和同组干员的信赖值须同步结算。
    #[track_caller]
    pub fn add_favor_point(&mut self, inst: &str, char_id: &str, gain: f64) -> Result<f64> {
        let &idx = self.index.get("troop").ok_or_else(|| anyhow!("missing troop partition"))?;
        let part = &mut self.parts[idx];
        let tree = part.tree_ref()?;
        let ch = tree.get_at(&["chars", inst]).and_then(Val::as_object)
            .ok_or_else(|| anyhow!("missing troop character {inst}"))?;
        let favor = ch.leaf_f64("favorPoint")?.unwrap_or(0.0);
        let ch_value = ch.changed_f64("favorPoint", favor + gain)?;
        let group_value = match tree.get_at(&["charGroup", char_id]).and_then(Val::as_object) {
            Some(group) => {
                let before = group.leaf_f64("favorPoint")?.unwrap_or(0.0);
                group.changed_f64("favorPoint", before + gain)?
            }
            None => None,
        };
        if ch_value.is_none() && group_value.is_none() { return Ok(favor); }

        let whole = matches!(part.modified, PendingModification::Whole);
        let tree = part.tree_mut()?;
        let mut dirty = Vec::new();
        for (section, id, value) in [("chars", inst, ch_value), ("charGroup", char_id, group_value)] {
            if let Some(value) = value {
                tree.child_mut(section).and_then(|rows| rows.child_mut(id))
                    .expect("prepared favor row").set("favorPoint", value);
                if !whole {
                    dirty.push(vec![section.into(), id.into(), "favorPoint".into()]);
                }
            }
        }
        if let Some(modified) = self.record_write(idx) {
            modified.extend(dirty);
        }
        Ok(favor)
    }

    /// 仅提升客户端投递粒度，允许在批量写入前调用。
    pub fn mark_partition_whole(&mut self, key: &str) -> bool {
        let Some(&idx) = self.index.get(key) else {
            return false;
        };
        if key == EXT_PARTITION {
            return false;
        }
        self.parts[idx].modified = PendingModification::Whole;
        true
    }

    /// 每次实际写入只记一次版本，只有公开分区参与客户端投递。
    #[track_caller]
    fn record_write(&mut self, idx: usize) -> Option<&mut PendingModification> {
        self.version += 1;
        let part = &mut self.parts[idx];
        part.persist_dirty = true;
        if part.key.name == EXT_PARTITION {
            return None;
        }
        part.last_write = Some(std::panic::Location::caller());
        self.client_stamp = None;
        self.cached_user_bytes = None;
        Some(&mut part.modified)
    }
}

pub const STANDARD_SQUAD_COUNT: usize = 4;
pub const STANDARD_SQUAD_SLOTS: usize = 12;

pub fn standard_squads() -> serde_json::Map<String, Value> {
    (0..STANDARD_SQUAD_COUNT)
        .map(|id| {
            let id = id.to_string();
            let squad = serde_json::json!({
                "squadId": id,
                "name": "",
                "slots": vec![Value::Null; STANDARD_SQUAD_SLOTS],
            });
            (id, squad)
        })
        .collect()
}

const MINIMAL_SAVE: &str = r#"{
  "status": {
    "nickName": "Doctor",
    "nickNumber": "0001",
    "level": 1,
    "exp": 0,
    "socialPoint": 0,
    "gachaTicket": 0,
    "tenGachaTicket": 0,
    "instantFinishTicket": 0,
    "hggShard": 0,
    "lggShard": 0,
    "registerTs": 1700000000,
    "lastApAddTime": 1700000000,
    "ap": 0,
    "mainStageProgress": "main_00-01",
    "secretary": "char_002_amiya",
    "secretarySkinId": "char_002_amiya#1",
    "buyApRemainTimes": 0,
    "androidDiamond": 0,
    "iosDiamond": 0,
    "currentTs": 1700000000,
    "flags": {}
  },
  "inventory": { "2001": 10, "30011": 5 },
  "troop": { "curCharInstId": 1, "curSquadCount": 4, "chars": {}, "squads": {
    "0":{"squadId":"0","name":"","slots":[null,null,null,null,null,null,null,null,null,null,null,null]},
    "1":{"squadId":"1","name":"","slots":[null,null,null,null,null,null,null,null,null,null,null,null]},
    "2":{"squadId":"2","name":"","slots":[null,null,null,null,null,null,null,null,null,null,null,null]},
    "3":{"squadId":"3","name":"","slots":[null,null,null,null,null,null,null,null,null,null,null,null]}
  } },
  "building": { "status": {}, "chars": {}, "roomSlots": {}, "rooms": {}, "furniture": {}, "assist": [-1, -1, -1, -1, -1] },
  "pushFlags": { "hasGifts": 0, "hasFriendRequest": 0, "hasClues": 0, "hasFreeLevelGP": 0, "status": 0 },
  "homeTheme": { "selected": "default", "themes": {} },
  "background": { "selected": "bg_black", "bgs": {} }
}"#;
