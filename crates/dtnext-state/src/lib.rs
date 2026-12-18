//! 玩家状态按分区惰性解析，按存档键序编码全量响应。
//! 写入使相关缓存失效，持久化按分区标脏，客户端增量按脏路径投影。

mod delta;
mod dungeon;
mod economy;

pub use dungeon::{DungeonStageEntry, DungeonStageField};
pub use economy::WalletCurrency;
mod path;
pub use path::ObjectRow;
mod changes;
pub use changes::{ChangedPartitions, PartitionEncodeCache};
mod slots;
mod snapshot;
mod transaction;
pub use transaction::{ObjectStamp, PartitionStamp};

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::Value;

use slots::{encode_key_json, split_top_object, Obj, SplitData, Val};

/// 分区未修改时的数据来源。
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
    /// 带引号、已转义的 JSON 键（避免每次拼接重新转义）。
    json: Vec<u8>,
}

#[derive(Clone)]
struct Partition {
    key: Arc<PartitionKey>,
    /// 原始分区字节，或与解析树相符的压缩字节。
    raw: Option<Raw>,
    /// 类型化槽树（被修改或深读取过）。
    tree: Option<Arc<Obj>>,
    /// 最近一次原始表示的长度，仅用于编码缓冲区预分配。
    size_hint: usize,
    dirty: bool,
    /// 整个分区都变了（无法按路径投影），delta 里下发完整分区。
    whole: bool,
    /// 脏路径（分区内的键路径，如 ["3003"] 或 ["itempack_mod_6", "", "count"]）。
    paths: Vec<Vec<String>>,
    /// 自上次落库以来被修改（与 delta 脏位分离：delta 每次响应后清空）。
    persist_dirty: bool,
}

impl Partition {
    fn new(key: String, raw: Option<Raw>) -> Self {
        Self {
            key: Arc::new(PartitionKey { json: encode_key_json(&key), name: key }),
            size_hint: raw.as_ref().map_or(2, Raw::size_hint),
            raw,
            tree: None,
            dirty: false,
            whole: false,
            paths: Vec::new(),
            persist_dirty: false,
        }
    }

    /// 追加本分区的紧凑 JSON 字节（未改的 raw 直拷，槽树则直接编码）。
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

    fn tree_ref(&mut self) -> Result<&Obj> {
        if self.tree.is_none() {
            let tree = match self.raw.as_ref() {
                Some(raw) => raw.parse_object()?,
                None => Obj::empty(),
            };
            // 解析导入字节可能规范化对象的键。由槽树编码的压缩字节可跨只读访问复用。
            if !matches!(self.raw, Some(Raw::Packed { from_tree: true, .. })) {
                self.raw = None;
            }
            self.tree = Some(Arc::new(tree));
        }
        Ok(self.tree.as_deref().expect("tree is present"))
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

/// 只在生成客户端全量响应时创建，同一公开状态的候选态共享标记。
#[derive(Clone)]
pub struct ClientStamp(Arc<()>);

impl ClientStamp {
    pub fn matches(&self, state: &PlayerState) -> bool {
        state.client_stamp.as_ref().is_some_and(|other| Arc::ptr_eq(&self.0, &other.0))
    }
}

/// 一个玩家的状态。
pub struct PlayerState {
    parts: Vec<Partition>,
    index: Arc<HashMap<String, usize>>,
    version: u64,
    client_stamp: Option<ClientStamp>,
    /// 全量 user 对象字节缓存（None = 需要重建）。
    full: Option<Vec<u8>>,
    deleted: Vec<DeletedValue>,
}

#[derive(Clone)]
struct DeletedValue {
    path: Vec<String>,
    // 同一响应内重建对象时，客户端还需要删除旧对象中没有恢复的键。
    object: Option<Arc<Obj>>,
}

/// 同一客户端会话跨驻留淘汰时暂存尚未投递的删除。
pub struct PendingDeletes(Vec<DeletedValue>);

impl PendingDeletes {
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let rows: Vec<(Vec<String>, Option<String>)> = dtnext_json::from_slice(bytes)?;
        let mut values = Vec::with_capacity(rows.len());
        for (path, old) in rows {
            anyhow::ensure!(path.len() >= 2, "invalid pending deletion path");
            let object = old.as_deref().map(|old| Obj::parse_object(old.as_bytes()))
                .transpose()?.map(Arc::new);
            values.push(DeletedValue { path, object });
        }
        Ok(Self(values))
    }
}

impl PlayerState {
    pub fn has_pending_deletes(&self) -> bool {
        !self.deleted.is_empty()
    }

    pub fn encode_pending_deletes(&self) -> Result<Option<Vec<u8>>> {
        if self.deleted.is_empty() {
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
        Ok(Some(serde_json::to_vec(&rows)?))
    }

    pub fn take_pending_deletes(&mut self) -> Option<PendingDeletes> {
        if self.deleted.is_empty() {
            return None;
        }
        let mut deletes = std::mem::take(&mut self.deleted);
        for removed in &mut deletes {
            if let Some(old) = &mut removed.object {
                *old = Arc::new(old.deletion_shape());
            }
        }
        Some(PendingDeletes(deletes))
    }

    pub fn restore_pending_deletes(&mut self, deletes: PendingDeletes) {
        self.deleted.extend(deletes.0);
    }

    /// 从旧存档 JSON（user 全量对象）导入；先经 serde 规范化再拆分区。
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
            full: None,
            deleted: Vec::new(),
        })
    }

    /// 从分区行（状态库读出的 (分区名, 分区字节)）重建状态。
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
            full: None,
            deleted: Vec::new(),
        })
    }

    /// 未配置 seed_save 时用于登录和同步的最小状态。
    pub fn default_minimal() -> Self {
        Self::from_save_str(MINIMAL_SAVE).expect("minimal save is valid json")
    }

    pub fn partition_count(&self) -> usize {
        self.parts.len()
    }

    pub fn partition_keys(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|p| p.key.name.as_str())
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn client_stamp(&mut self) -> ClientStamp {
        self.client_stamp.get_or_insert_with(|| ClientStamp(Arc::new(()))).clone()
    }

    fn invalidate_public(&mut self) {
        self.client_stamp = None;
        self.full = None;
    }

    /// 释放派生缓存和解析树，保留分区内容、版本及两类脏位。
    pub fn compact_memory(&mut self) {
        self.full = None;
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

    /// 基建 AP 结算快通道（语义见 dtnext_rules::accrue::accrue_char_ap）。
    ///
    /// 一次遍历 building.chars 的条目直接读写叶子：312 名干员 × 2 次写入若走
    /// 路径 API（每层一次哈希 + 每写一次路径字符串分配），tick 里约 0.25-0.4 ms；
    /// 直接遍历条目后只剩标量读写。返回 (推进了 lastApAddTime 的人数, AP 上升人数)。
    pub fn advance_char_ap(&mut self, ts: f64, max_ap: f64) -> (usize, usize) {
        let Some(&idx) = self.index.get("building") else {
            return (0, 0);
        };
        let mut advanced = 0usize;
        let mut recovered = 0usize;
        let whole;
        // 非 whole 时记录脏路径（普通端点调用也会进这里，不能丢 delta）。
        let mut dirty: Vec<Vec<String>> = Vec::new();
        {
            let part = &mut self.parts[idx];
            whole = part.whole;
            let Ok(tree) = part.tree_mut() else {
                return (0, 0);
            };
            let Some(chars) = tree.child_mut("chars") else {
                return (0, 0);
            };
            for (inst, val) in chars.entries_mut() {
                let Val::Obj(ch) = val else {
                    continue;
                };
                let last = ch.leaf_f64("lastApAddTime").unwrap_or(ts);
                let elapsed = ts - last;
                if elapsed <= 0.0 {
                    continue;
                }
                let ch = Arc::make_mut(ch);
                if ch.set_leaf_f64("lastApAddTime", ts) {
                    advanced += 1;
                    if !whole {
                        dirty.push(vec![
                            String::from("chars"),
                            String::from(inst),
                            String::from("lastApAddTime"),
                        ]);
                    }
                }
                let scale = ch.leaf_f64("changeScale").unwrap_or(0.0);
                if scale == 0.0 {
                    continue;
                }
                let before = ch.leaf_f64("ap").unwrap_or(0.0);
                let after = (before + elapsed * scale).clamp(0.0, max_ap);
                if after > before {
                    recovered += 1;
                }
                if after != before && ch.set_leaf_f64("ap", after) && !whole {
                    dirty.push(vec![
                        String::from("chars"),
                        String::from(inst),
                        String::from("ap"),
                    ]);
                }
            }
        }
        if advanced > 0 || recovered > 0 {
            let part = &mut self.parts[idx];
            part.dirty = true;
            part.persist_dirty = true;
            part.paths.append(&mut dirty);
            self.invalidate_public();
            self.version += 1;
        }
        (advanced, recovered)
    }

    /// 基建信赖结算：给一个在岗/助战干员累加信赖（troop.chars 与 troop.charGroup 同步）。
    ///
    /// 实例不在 troop.chars 中时返回 false。
    pub fn add_favor_point(&mut self, inst: &str, gain: f64) -> bool {
        let Some(&idx) = self.index.get("troop") else {
            return false;
        };
        let whole;
        let mut changed = false;
        let mut group_path: Option<String> = None;
        {
            let part = &mut self.parts[idx];
            whole = part.whole;
            let Ok(tree) = part.tree_mut() else {
                return false;
            };
            let Some(chars) = tree.child_mut("chars") else {
                return false;
            };
            let Some(ch) = chars.child_mut(inst) else {
                return false;
            };
            let favor = ch.leaf_f64("favorPoint").unwrap_or(0.0);
            changed |= ch.set_leaf_f64("favorPoint", favor + gain);
            let char_id = ch.leaf_str("charId").unwrap_or_default();
            if !char_id.is_empty() {
                if let Some(groups) = tree.child_mut("charGroup") {
                    if let Some(group) = groups.child_mut(char_id.as_str()) {
                        let group_favor = group.leaf_f64("favorPoint").unwrap_or(0.0);
                        changed |= group.set_leaf_f64("favorPoint", group_favor + gain);
                        group_path = Some(char_id);
                    }
                }
            }
        }
        if changed {
            let part = &mut self.parts[idx];
            part.dirty = true;
            part.persist_dirty = true;
            if !whole {
                part.paths.push(vec![
                    String::from("chars"),
                    String::from(inst),
                    String::from("favorPoint"),
                ]);
                if let Some(char_id) = group_path.as_deref() {
                    part.paths.push(vec![
                        String::from("charGroup"),
                        String::from(char_id),
                        String::from("favorPoint"),
                    ]);
                }
            }
            self.invalidate_public();
            self.version += 1;
        }
        true
    }

    /// 把整个分区标记为脏：下一次 delta 下发完整分区（building/sync 的恒全量响应使用）。
    ///
    /// 不创建不存在的分区；不额外升版本（脏路径/整分区替换已经升过版本，
    /// 这里只提升 delta 粒度）。
    pub fn mark_partition_whole(&mut self, key: &str) -> bool {
        let Some(&idx) = self.index.get(key) else {
            return false;
        };
        let part = &mut self.parts[idx];
        part.persist_dirty = true;
        if part.key.name == EXT_PARTITION {
            return false;
        }
        part.dirty = true;
        part.whole = true;
        self.invalidate_public();
        true
    }

    /// 标脏：segments 为空表示整个分区变了，否则记录分区内的脏路径。
    ///
    /// 整分区已被标记 whole 时不记录路径（也避免每个标量写入分配一份路径字符串）。
    fn mark_dirty(&mut self, idx: usize, segments: &[&str]) {
        let part = &mut self.parts[idx];
        part.persist_dirty = true;
        if part.key.name == EXT_PARTITION {
            self.version += 1;
            return;
        }
        part.dirty = true;
        if segments.is_empty() {
            part.whole = true;
        } else if !part.whole {
            part.paths
                .push(segments.iter().map(|seg| (*seg).to_string()).collect());
        }
        self.invalidate_public();
        self.version += 1;
    }
}

/// 最小可登录状态：保留真实协议必需的顶层分区与 pushFlags。
pub const STANDARD_SQUAD_COUNT: usize = 4;

/// The native game's four regular squad presets, with their stable IDs and empty slots.
pub fn standard_squads() -> Value {
    let squads = (0..STANDARD_SQUAD_COUNT)
        .map(|id| {
            let id = id.to_string();
            (id.clone(), serde_json::json!({"squadId": id, "name": "", "slots": vec![Value::Null; 12]}))
        })
        .collect();
    Value::Object(squads)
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
    "maxAp": 135,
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

/// 把一份完整 user JSON（种子/旧快照/cold blob）拆成 (分区名, 分区字节)。
pub fn split_save_parts(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let split = split_top_object(bytes).map_err(|err| anyhow!("split save json: {err}"))?;
    let mut out = Vec::with_capacity(split.len());
    for part in split {
        let data = match part.data {
            SplitData::Slice(range) => bytes[range].to_vec(),
            SplitData::Owned(data) => data,
        };
        out.push((part.key, data));
    }
    Ok(out)
}
