//! 玩家状态（M1）：分区原始字节 + 惰性类型化槽 + dirty + delta。
//!
//! - 顶层每个分区各自保存一份"未修改时的紧凑 JSON 字节"：从种子/快照恢复时与
//!   源缓冲共享（Arc + Range，零拷贝）；只有被第一次修改或深读取时才解析成
//!   slots::Obj（有序键表 + 整型/原始字节叶子）。
//! - 全量 user 响应 = 按存档键序拼接分区字节（未改分区一次 memcpy，改过的分区
//!   直接按槽树写字节），不再把整棵树放进 serde_json::Value。
//! - 修改只标脏对应分区并让相关缓存失效；delta 按"脏路径"投影成字节
//!   （{"modified":{"inventory":{"3003":7}}}），读取即清空。
//! - 键序/未知字段/转义保真：未改字段原样输出，槽树编码与 serde 紧凑输出逐字节
//!   一致（单测 real_save_partition_and_byte_parity 覆盖真实 1.3MB 存档）。
//!
//! 尚未做的事：52 个分区的完整生成式结构体（docs/design.md §5.4-5.6），当前只把
//! 端点真正读写到的标量类型化（整型叶子），数组/嵌套自由形态仍以原始字节透传。

mod slots;

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use serde_json::Value;

use slots::{encode_key_json, split_top_object, DeltaNode, Obj, SplitData, Val};

/// 分区未修改时的数据来源。
enum Raw {
    /// 与种子/快照缓冲共享的区间（零拷贝）。
    Shared(Arc<Vec<u8>>, Range<usize>),
    /// 自有字节（导入时规范化出来的分区）。
    Owned(Vec<u8>),
}

impl Raw {
    fn bytes(&self) -> &[u8] {
        match self {
            Raw::Shared(buffer, range) => &buffer[range.clone()],
            Raw::Owned(bytes) => bytes,
        }
    }

    fn into_vec(self) -> Vec<u8> {
        match self {
            Raw::Shared(buffer, range) => buffer[range].to_vec(),
            Raw::Owned(bytes) => bytes,
        }
    }
}

/// 一个顶层分区（= 存档顶层键）。
struct Partition {
    key: String,
    /// 带引号、已转义的 JSON 键（避免每次拼接重新转义）。
    key_json: Vec<u8>,
    /// 未修改时的紧凑 JSON 字节；解析成槽树后丢弃。
    raw: Option<Raw>,
    /// 类型化槽树（被修改或深读取过）。
    tree: Option<Obj>,
    dirty: bool,
    /// 整个分区都变了（无法按路径投影），delta 里下发完整分区。
    whole: bool,
    /// 脏路径（分区内的键路径，如 ["3003"] 或 ["itempack_mod_6", "", "count"]）。
    paths: Vec<Vec<String>>,
}

impl Partition {
    fn new(key: String, raw: Option<Raw>) -> Self {
        Self {
            key_json: encode_key_json(&key),
            key,
            raw,
            tree: None,
            dirty: false,
            whole: false,
            paths: Vec::new(),
        }
    }

    /// 追加本分区的紧凑 JSON 字节（未改的 raw 直拷，槽树则直接编码）。
    fn write_into(&self, out: &mut Vec<u8>) {
        if let Some(tree) = &self.tree {
            tree.encode(out);
        } else if let Some(raw) = &self.raw {
            out.extend_from_slice(raw.bytes());
        } else {
            out.extend_from_slice(b"{}");
        }
    }

    fn encoded(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write_into(&mut out);
        out
    }

    /// 取槽树（首次访问时从原始字节解析，解析成功后 raw 失效）。
    fn tree_mut(&mut self) -> Result<&mut Obj> {
        if self.tree.is_none() {
            let bytes = match self.raw.take() {
                Some(raw) => raw.into_vec(),
                None => b"{}".to_vec(),
            };
            self.tree = Some(Obj::parse_object(&bytes)?);
        }
        Ok(self.tree.as_mut().expect("tree is present"))
    }
}

/// 一个玩家的状态。
pub struct PlayerState {
    parts: Vec<Partition>,
    index: HashMap<String, usize>,
    version: u64,
    /// 全量 user 对象字节缓存（None = 需要重建）。
    full: Option<Vec<u8>>,
}

impl PlayerState {
    /// 从旧存档 JSON（user 全量对象）导入；先经 serde 规范化再拆分区。
    pub fn from_save_json(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|err| anyhow!("parse save json: {err}"))?;
        let compact = serde_json::to_vec(&value)
            .map_err(|err| anyhow!("normalize save json: {err}"))?;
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
                SplitData::Owned(data) => Raw::Owned(data),
            };
            index.insert(part.key.clone(), parts.len());
            parts.push(Partition::new(part.key, Some(raw)));
        }
        Ok(Self {
            parts,
            index,
            version: 0,
            full: None,
        })
    }

    /// M0 默认最小状态（无 seed_save 时使用；字段集合只覆盖登录/同步所需的最小面）。
    pub fn default_minimal() -> Self {
        Self::from_save_str(MINIMAL_SAVE).expect("minimal save is valid json")
    }

    pub fn partition_count(&self) -> usize {
        self.parts.len()
    }

    pub fn partition_keys(&self) -> impl Iterator<Item = &str> {
        self.parts.iter().map(|p| p.key.as_str())
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// 全量 user 对象字节（拼接一次，之后复用缓存）。
    pub fn user_bytes(&mut self) -> &[u8] {
        if self.full.is_none() {
            let mut cap = 2 + self.parts.len() * 8;
            for part in &self.parts {
                cap += part.key_json.len() + 1;
                if let Some(raw) = &part.raw {
                    cap += raw.bytes().len();
                }
            }
            let mut out = Vec::with_capacity(cap);
            out.push(b'{');
            for (n, part) in self.parts.iter().enumerate() {
                if n > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(&part.key_json);
                out.push(b':');
                part.write_into(&mut out);
            }
            out.push(b'}');
            self.full = Some(out);
        }
        self.full.as_deref().unwrap_or(b"{}")
    }

    pub fn user_json(&mut self) -> String {
        String::from_utf8_lossy(self.user_bytes()).into_owned()
    }

    /// 导出完整 user 对象字节（多玩家种子/快照用）；顺带刷新全量缓存。
    pub fn to_bytes(&mut self) -> Vec<u8> {
        self.user_bytes().to_vec()
    }

    /// 增量 {"playerDataDelta":{"modified":{分区:嵌套补丁},"deleted":{}}}。
    ///
    /// 只包含脏路径的当前值（旧实现 patchesToObject 同形状），而不是整个分区；
    /// 分区被整体替换时（whole）才下发完整分区。无脏分区返回 None，读取即清空。
    pub fn take_delta_json(&mut self) -> Option<String> {
        self.take_delta_json_with_forced(&[])
    }

    /// 生成增量；forced 中的路径即使未标脏也强制下发当前值。
    ///
    /// forced 元素为完整路径：单元素 = 整分区（下发完整分区字节），
    /// 多元素 = 分区内路径。用于 building/sync 这类"响应恒带某些字段"的端点
    /// （modified.building 与 modified.event.building 必须每次都出现）。
    /// 读取即清空脏标记；无脏分区且 forced 为空时返回 None。
    pub fn take_delta_json_with_forced(&mut self, forced: &[&[&str]]) -> Option<String> {
        let dirty = self.parts.iter().any(|part| part.dirty);
        if !dirty && forced.is_empty() {
            return None;
        }
        let mut node = DeltaNode::default();
        for i in 0..self.parts.len() {
            if !self.parts[i].dirty {
                continue;
            }
            let part = &mut self.parts[i];
            if part.whole {
                node.insert(&[part.key.clone()], part.encoded());
                continue;
            }
            let key = part.key.clone();
            let paths = std::mem::take(&mut part.paths);
            let Ok(tree) = part.tree_mut() else {
                continue;
            };
            for segments in &paths {
                let Some(bytes) = tree.value_bytes(segments) else {
                    continue;
                };
                let mut path = Vec::with_capacity(segments.len() + 1);
                path.push(key.clone());
                path.extend(segments.iter().cloned());
                node.insert(&path, bytes);
            }
        }
        // forced 路径：先收集字节再插入，避免与 parts 的可变借用重叠。
        let mut extra: Vec<(Vec<String>, Vec<u8>)> = Vec::with_capacity(forced.len());
        for path in forced {
            let Some((head, rest)) = path.split_first() else {
                continue;
            };
            let Some(&idx) = self.index.get(*head) else {
                continue;
            };
            let part = &mut self.parts[idx];
            let mut full = Vec::with_capacity(rest.len() + 1);
            full.push(part.key.clone());
            if rest.is_empty() {
                extra.push((full, part.encoded()));
                continue;
            }
            let rest_owned: Vec<String> = rest.iter().map(|seg| (*seg).to_string()).collect();
            let Ok(tree) = part.tree_mut() else {
                continue;
            };
            let Some(bytes) = tree.value_bytes(&rest_owned) else {
                continue;
            };
            full.extend(rest_owned);
            extra.push((full, bytes));
        }
        for (path, bytes) in extra {
            node.insert(&path, bytes);
        }
        for part in &mut self.parts {
            part.dirty = false;
            part.whole = false;
            part.paths.clear();
        }
        let mut out = Vec::with_capacity(64);
        out.extend_from_slice(b"{\"playerDataDelta\":{\"modified\":");
        node.encode(&mut out);
        out.extend_from_slice(b",\"deleted\":{}}}");
        Some(String::from_utf8(out).expect("delta is utf8"))
    }

    /// 全量响应后清脏（全量状态已覆盖客户端视图）。
    pub fn clear_dirty(&mut self) {
        for part in &mut self.parts {
            part.dirty = false;
            part.whole = false;
            part.paths.clear();
        }
    }

    /// 仍以原始/共享字节保存的分区数（诊断与内存预算用）。
    pub fn raw_partitions(&self) -> usize {
        self.parts.iter().filter(|part| part.raw.is_some()).count()
    }

    /// 已解析成类型化槽树的分区数。
    pub fn parsed_partitions(&self) -> usize {
        self.parts.iter().filter(|part| part.tree.is_some()).count()
    }

    pub fn dirty_partitions(&self) -> Vec<&str> {
        self.parts
            .iter()
            .filter(|part| part.dirty)
            .map(|part| part.key.as_str())
            .collect()
    }

    /// 旧实现行为：syncData 前把 pushFlags.status 置为响应 ts（客户端战斗加密 key）。
    /// 同值写入不标脏、不升版本（旧实现"同值写入不产生补丁"）。
    pub fn set_push_flags_status(&mut self, ts: i64) -> Result<bool> {
        self.set_i64(&["pushFlags", "status"], ts)
    }

    /// 读一个路径的当前值（返回克隆的 Value；热路径请用 get_i64）。
    pub fn get(&mut self, path: &[&str]) -> Option<Value> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let tree = self.parts[idx].tree_mut().ok()?;
        if rest.is_empty() {
            return Some(tree.to_value());
        }
        tree.value_at(rest)
    }

    pub fn get_i64(&mut self, path: &[&str]) -> Option<i64> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        if rest.is_empty() {
            return None;
        }
        let tree = self.parts[idx].tree_mut().ok()?;
        tree.i64_at(rest)
    }

    /// 读一个路径上的字符串字段。
    pub fn get_str(&mut self, path: &[&str]) -> Option<String> {
        self.get(path)?.as_str().map(str::to_string)
    }

    /// 对象路径下的键名列表（返回排序后的键；避免为取键名克隆整棵子树）。
    pub fn object_keys(&mut self, path: &[&str]) -> Option<Vec<String>> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let tree = self.parts[idx].tree_mut().ok()?;
        let obj = if rest.is_empty() {
            tree
        } else {
            let mut cur = tree;
            for seg in rest {
                cur = match cur.get_mut(seg)? {
                    Val::Obj(obj) => obj,
                    _ => return None,
                };
            }
            cur
        };
        let mut keys: Vec<String> = obj.keys().map(str::to_string).collect();
        keys.sort();
        Some(keys)
    }

    /// 读一个浮点字段（生产进度等 processPoint；整数同样可读）。
    pub fn get_f64(&mut self, path: &[&str]) -> Option<f64> {
        self.get(path).as_ref().and_then(|value| value.as_f64())
    }

    /// 设置路径值，返回是否真的发生了变化（同值写入不标脏）。
    pub fn set_value(&mut self, path: &[&str], value: Value) -> Result<bool> {
        let (head, rest) = path
            .split_first()
            .ok_or_else(|| anyhow!("empty state path"))?;
        let idx = self.ensure_partition(head)?;
        let next = Val::from_json(&value);
        let changed = if rest.is_empty() {
            // 整个分区替换：只保留编码后的字节，标记 whole。
            let mut bytes = Vec::new();
            next.encode(&mut bytes);
            let part = &mut self.parts[idx];
            if part.encoded() == bytes {
                false
            } else {
                part.tree = None;
                part.raw = Some(Raw::Owned(bytes));
                true
            }
        } else {
            self.parts[idx].tree_mut()?.set_at(rest, next)?
        };
        if changed {
            let segments: Vec<String> = rest.iter().map(|seg| (*seg).to_string()).collect();
            self.mark_dirty(idx, segments);
        }
        Ok(changed)
    }

    pub fn set_i64(&mut self, path: &[&str], value: i64) -> Result<bool> {
        self.set_value(path, Value::from(value))
    }

    // ---- 常用业务读改（M0/M1 只覆盖物品/货币；后续由生成的结构体方法替代）----

    pub fn inventory_count(&mut self, item_id: &str) -> i64 {
        self.get_i64(&["inventory", item_id]).unwrap_or(0)
    }

    /// 增减物品，返回新数量；数量归零保留键（旧实现同样保留）。
    pub fn inventory_add(&mut self, item_id: &str, delta: i64) -> Result<i64> {
        let next = self.inventory_count(item_id).saturating_add(delta);
        self.set_i64(&["inventory", item_id], next)?;
        Ok(next)
    }

    fn ensure_partition(&mut self, key: &str) -> Result<usize> {
        if let Some(&idx) = self.index.get(key) {
            return Ok(idx);
        }
        let idx = self.parts.len();
        self.index.insert(key.to_string(), idx);
        let mut part = Partition::new(key.to_string(), None);
        part.tree = Some(Obj::empty());
        self.parts.push(part);
        self.full = None;
        Ok(idx)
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
        part.dirty = true;
        part.whole = true;
        self.full = None;
        true
    }

    /// 标脏：segments 为空表示整个分区变了，否则记录分区内的脏路径。
    fn mark_dirty(&mut self, idx: usize, segments: Vec<String>) {
        let part = &mut self.parts[idx];
        part.dirty = true;
        if segments.is_empty() {
            part.whole = true;
        } else if !part.whole {
            part.paths.push(segments);
        }
        self.full = None;
        self.version += 1;
    }
}

/// 最小可登录状态：保留真实协议必需的顶层分区与 pushFlags。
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
  "troop": { "curCharInstId": 1, "curSquadCount": 1, "squads": {}, "chars": {} },
  "building": { "status": {}, "chars": {}, "roomSlots": {}, "rooms": {}, "furniture": {} },
  "pushFlags": { "hasGifts": 0, "hasFriendRequest": 0, "hasClues": 0, "hasFreeLevelGP": 0, "status": 0 },
  "homeTheme": { "selected": "default", "themes": {} },
  "background": { "selected": "bg_black", "bgs": {} }
}"#;

#[cfg(test)]
mod tests {
    use super::*;

    /// 真实存档路径（本机存在才跑；无存档时跳过）。
    const REAL_SAVE: &str = r"D:\develop\DoctorateTs\data\user\databases\1.json";

    #[test]
    fn minimal_state_roundtrip() {
        let mut state = PlayerState::default_minimal();
        assert_eq!(
            state.get(&["status", "nickName"]).as_ref().and_then(Value::as_str),
            Some("Doctor")
        );
        assert!(state.user_json().contains(r#""pushFlags""#));
    }

    #[test]
    fn push_flags_status_is_set() {
        let mut state = PlayerState::default_minimal();
        assert!(state.set_push_flags_status(1_700_000_123).unwrap());
        assert_eq!(state.get_i64(&["pushFlags", "status"]), Some(1_700_000_123));
        assert!(state.version() > 0);
    }

    #[test]
    fn same_value_write_is_not_dirty() {
        let mut state = PlayerState::default_minimal();
        assert!(state.set_push_flags_status(1_700_000_123).unwrap());
        // 第一次写入产生的脏增量取出后清空（读取即清空）
        assert!(state.take_delta_json().is_some());
        let version = state.version();
        // 同值写入：不标脏、不升版本
        assert!(!state.set_push_flags_status(1_700_000_123).unwrap());
        assert_eq!(state.version(), version);
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn save_import_requires_object() {
        assert!(PlayerState::from_save_json(b"[1,2,3]").is_err());
        assert!(PlayerState::from_save_json(b"not json").is_err());
    }

    #[test]
    fn partition_assembly_is_byte_identical() {
        let mut state = PlayerState::default_minimal();
        let whole: Value = serde_json::from_str(MINIMAL_SAVE).unwrap();
        assert_eq!(
            state.user_bytes(),
            serde_json::to_vec(&whole).unwrap().as_slice()
        );
        // 改动后仍与整树序列化一致
        state.inventory_add("2001", 7).unwrap();
        state.set_i64(&["status", "level"], 42).unwrap();
        let mut expected = whole;
        expected["inventory"]["2001"] = Value::from(17);
        expected["status"]["level"] = Value::from(42);
        assert_eq!(
            state.user_bytes(),
            serde_json::to_vec(&expected).unwrap().as_slice()
        );
    }

    #[test]
    fn delta_contains_only_dirty_partition() {
        let mut state = PlayerState::default_minimal();
        state.inventory_add("2001", 5).unwrap();
        let delta = state.take_delta_json().expect("dirty -> delta");
        let json: Value = serde_json::from_str(&delta).unwrap();
        let modified = json["playerDataDelta"]["modified"].as_object().unwrap();
        assert_eq!(modified.len(), 1);
        assert_eq!(modified["inventory"]["2001"], 15);
        assert!(json["playerDataDelta"]["deleted"]
            .as_object()
            .unwrap()
            .is_empty());
        // 读取即清空
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn delta_tracks_multiple_partitions_and_clears_on_full_sync() {
        let mut state = PlayerState::default_minimal();
        state.set_push_flags_status(1_700_000_000).unwrap();
        state.set_i64(&["status", "level"], 3).unwrap();
        assert_eq!(state.dirty_partitions(), vec!["status", "pushFlags"]);
        state.clear_dirty();
        assert!(state.dirty_partitions().is_empty());
        assert!(state.take_delta_json().is_none());
    }

    #[test]
    fn forced_delta_paths_are_always_emitted() {
        let mut state = PlayerState::default_minimal();
        // 无脏分区也能强制下发：整分区 + 分区内路径。
        let forced: [&[&str]; 2] = [&["pushFlags"], &["status", "level"]];
        let delta: Value =
            serde_json::from_str(&state.take_delta_json_with_forced(&forced).expect("forced delta"))
                .unwrap();
        let modified = &delta["playerDataDelta"]["modified"];
        assert_eq!(modified["pushFlags"]["status"], 0);
        assert_eq!(modified["status"]["level"], 1);
        // 读取即清空：再取普通 delta 为空。
        assert!(state.take_delta_json().is_none());
        // 脏改动与 forced 合并，且 forced 不额外升版本。
        state.set_i64(&["pushFlags", "status"], 9).unwrap();
        let version = state.version();
        let delta2: Value =
            serde_json::from_str(&state.take_delta_json_with_forced(&forced).unwrap()).unwrap();
        assert_eq!(delta2["playerDataDelta"]["modified"]["pushFlags"]["status"], 9);
        assert_eq!(state.version(), version);
    }

    #[test]
    fn inventory_helpers() {
        let mut state = PlayerState::default_minimal();
        assert_eq!(state.inventory_count("30011"), 5);
        assert_eq!(state.inventory_add("30011", -5).unwrap(), 0);
        assert_eq!(state.inventory_count("missing_item"), 0);
        assert_eq!(state.inventory_add("missing_item", 2).unwrap(), 2);
    }

    #[test]
    fn read_only_access_stays_byte_identical() {
        let mut state = PlayerState::default_minimal();
        // 深读触发分区解析成槽树；输出必须仍与 serde 一致。
        let level = state.get_i64(&["status", "level"]);
        assert_eq!(level, Some(1));
        let whole: Value = serde_json::from_str(MINIMAL_SAVE).unwrap();
        assert_eq!(
            state.user_bytes(),
            serde_json::to_vec(&whole).unwrap().as_slice()
        );
    }

    #[test]
    fn shared_seed_states_are_isolated() {
        let seed = Arc::new(MINIMAL_SAVE.as_bytes().to_vec());
        let mut a = PlayerState::from_save_shared(Arc::clone(&seed)).unwrap();
        let mut b = PlayerState::from_save_shared(Arc::clone(&seed)).unwrap();
        a.inventory_add("30011", -3).unwrap();
        assert_eq!(a.inventory_count("30011"), 2);
        assert_eq!(b.inventory_count("30011"), 5, "seed mutations must not leak");
        let whole: Value = serde_json::from_str(MINIMAL_SAVE).unwrap();
        assert_eq!(
            b.user_bytes(),
            serde_json::to_vec(&whole).unwrap().as_slice()
        );
        assert!(b.take_delta_json().is_none());
    }

    #[test]
    fn shared_seed_parity_with_serde() {
        let seed = Arc::new(MINIMAL_SAVE.as_bytes().to_vec());
        let mut state = PlayerState::from_save_shared(seed).unwrap();
        let whole: Value = serde_json::from_str(MINIMAL_SAVE).unwrap();
        assert_eq!(
            state.user_bytes(),
            serde_json::to_vec(&whole).unwrap().as_slice()
        );
    }

    #[test]
    fn real_save_partition_and_byte_parity() {
        let Ok(bytes) = std::fs::read(REAL_SAVE) else {
            eprintln!("skip: real save not found at {REAL_SAVE}");
            return;
        };
        let whole: Value = serde_json::from_slice(&bytes).unwrap();
        let expected = serde_json::to_vec(&whole).unwrap();
        // 两条导入路径（serde 规范化 / 与缓冲共享）都必须逐字节一致。
        for shared in [false, true] {
            let mut state = if shared {
                PlayerState::from_save_shared(Arc::new(bytes.clone())).unwrap()
            } else {
                PlayerState::from_save_json(&bytes).unwrap()
            };
            assert_eq!(state.partition_count(), whole.as_object().unwrap().len());
            assert_eq!(state.partition_count(), 52);
            assert_eq!(state.user_bytes(), expected.as_slice(), "shared={shared}");
            // 单分区改动后仍逐字节一致
            state.set_i64(&["status", "level"], 99).unwrap();
            let mut expected = whole.clone();
            expected["status"]["level"] = Value::from(99);
            assert_eq!(
                state.user_bytes(),
                serde_json::to_vec(&expected).unwrap().as_slice()
            );
            let delta: Value = serde_json::from_str(&state.take_delta_json().unwrap()).unwrap();
            assert_eq!(
                delta["playerDataDelta"]["modified"]
                    .as_object()
                    .unwrap()
                    .len(),
                1
            );
        }
    }
}
