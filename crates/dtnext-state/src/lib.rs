//! 玩家状态（M0）：分区字节存储 + dirty + delta。
//!
//! 与旧桥接版的差别：不再每请求重新序列化整棵 1.3MB 树。
//! - 顶层每个分区各自缓存紧凑 JSON 字节；
//! - 全量 user 响应 = 按存档键序拼接分区字节（一次 memcpy，无 Value 遍历）；
//! - 修改只标脏对应分区并让相关缓存失效；
//! - delta 按"脏路径"投影（{"modified":{"inventory":{"3003":7}}}），与旧实现
//!   patchesToObject 同形状；读取即清空（与旧实现 get delta 语义一致）。
//!
//! 尚未做的事（M1）：类型化分区结构 + 生成编码器（现在仍走 serde_json Value）。

use std::collections::HashMap;

use anyhow::{bail, Result};
use serde_json::Value;

/// 一个顶层分区（= 存档顶层键）。
struct Partition {
    key: String,
    /// 带引号、已转义的 JSON 键（避免每次拼接重新转义）。
    key_json: Vec<u8>,
    value: Value,
    /// 该分区 value 的紧凑 JSON 字节缓存（None = 待重编码）。
    bytes: Option<Vec<u8>>,
    dirty: bool,
    /// 整个分区都变了（无法按路径投影），delta 里下发完整分区。
    whole: bool,
    /// 脏路径（分区内的键路径，如 ["3003"] 或 ["itempack_mod_6", "", "count"]）。
    paths: Vec<Vec<String>>,
}

impl Partition {
    fn new(key: String, value: Value) -> Self {
        // 键名来自存档，正常是标识符；仍走 serde 转义以保证与整树序列化逐字节一致。
        let key_json = serde_json::to_vec(&key).unwrap_or_else(|_| b"\"\"".to_vec());
        Self {
            key,
            key_json,
            value,
            bytes: None,
            dirty: false,
            whole: false,
            paths: Vec::new(),
        }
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
    /// 从旧存档 JSON（user 全量对象）导入；分区顺序 = 存档键序。
    pub fn from_save_json(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|err| anyhow::anyhow!("parse save json: {err}"))?;
        Self::from_value(value)
    }

    pub fn from_save_str(text: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(text)
            .map_err(|err| anyhow::anyhow!("parse save json: {err}"))?;
        Self::from_value(value)
    }

    fn from_value(value: Value) -> Result<Self> {
        let Value::Object(map) = value else {
            bail!("save json must be an object");
        };
        let mut parts = Vec::with_capacity(map.len());
        let mut index = HashMap::with_capacity(map.len());
        for (key, value) in map {
            index.insert(key.clone(), parts.len());
            parts.push(Partition::new(key, value));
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
            let mut cap = 2usize;
            for i in 0..self.parts.len() {
                cap += self.parts[i].key_json.len() + 1;
                cap += self.partition_bytes(i).len();
            }
            let mut out = Vec::with_capacity(cap);
            out.push(b'{');
            for i in 0..self.parts.len() {
                if i > 0 {
                    out.push(b',');
                }
                out.extend_from_slice(&self.parts[i].key_json);
                out.push(b':');
                out.extend_from_slice(self.partition_bytes(i));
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
        let dirty: Vec<usize> = (0..self.parts.len())
            .filter(|&i| self.parts[i].dirty)
            .collect();
        if dirty.is_empty() {
            return None;
        }
        let mut modified = serde_json::Map::with_capacity(dirty.len());
        for &i in &dirty {
            let part = &self.parts[i];
            if part.whole {
                modified.insert(part.key.clone(), part.value.clone());
                continue;
            }
            let mut sub = Value::Object(serde_json::Map::new());
            for segments in &part.paths {
                project_nested(&mut sub, &part.value, segments);
            }
            modified.insert(part.key.clone(), sub);
        }
        for &i in &dirty {
            let part = &mut self.parts[i];
            part.dirty = false;
            part.whole = false;
            part.paths.clear();
        }
        let delta = serde_json::json!({
            "playerDataDelta": { "modified": modified, "deleted": {} }
        });
        Some(serde_json::to_string(&delta).expect("delta is serializable"))
    }

    /// 全量响应后清脏（全量状态已覆盖客户端视图）。
    pub fn clear_dirty(&mut self) {
        for part in &mut self.parts {
            part.dirty = false;
            part.whole = false;
            part.paths.clear();
        }
    }

    pub fn dirty_partitions(&self) -> Vec<&str> {
        self.parts
            .iter()
            .filter(|p| p.dirty)
            .map(|p| p.key.as_str())
            .collect()
    }

    /// 旧实现行为：syncData 前把 pushFlags.status 置为响应 ts（客户端战斗加密 key）。
    /// 同值写入不标脏、不升版本（旧实现"同值写入不产生补丁"）。
    pub fn set_push_flags_status(&mut self, ts: i64) -> Result<bool> {
        self.set_i64(&["pushFlags", "status"], ts)
    }

    pub fn get(&self, path: &[&str]) -> Option<&Value> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let mut cur = &self.parts[idx].value;
        for key in rest {
            cur = cur.get(*key)?;
        }
        Some(cur)
    }

    pub fn get_i64(&self, path: &[&str]) -> Option<i64> {
        self.get(path).and_then(Value::as_i64)
    }

    /// 设置路径值，返回是否真的发生了变化（同值写入不标脏）。
    pub fn set_value(&mut self, path: &[&str], value: Value) -> Result<bool> {
        let (head, rest) = path
            .split_first()
            .ok_or_else(|| anyhow::anyhow!("empty state path"))?;
        let idx = self.ensure_partition(head)?;
        let changed = {
            let mut cur = &mut self.parts[idx].value;
            for key in rest {
                let Some(obj) = cur.as_object_mut() else {
                    bail!("state path {path:?} hits a non-object");
                };
                cur = obj
                    .entry((*key).to_string())
                    .or_insert_with(|| Value::Object(Default::default()));
            }
            if *cur == value {
                false
            } else {
                *cur = value;
                true
            }
        };
        if changed {
            let segments: Vec<String> = rest.iter().map(|s| (*s).to_string()).collect();
            self.mark_dirty(idx, segments);
        }
        Ok(changed)
    }

    pub fn set_i64(&mut self, path: &[&str], value: i64) -> Result<bool> {
        self.set_value(path, Value::from(value))
    }

    // ---- 常用业务读改（M0 只覆盖物品/货币；M1 由生成的结构体方法替代）----

    pub fn inventory_count(&self, item_id: &str) -> i64 {
        self.get(&["inventory", item_id])
            .and_then(Value::as_i64)
            .unwrap_or(0)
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
        self.parts
            .push(Partition::new(key.to_string(), Value::Object(Default::default())));
        self.full = None;
        Ok(idx)
    }

    /// 分区字节：惰性编码，标记 dirty 时被清空。
    fn partition_bytes(&mut self, idx: usize) -> &[u8] {
        let part = &mut self.parts[idx];
        if part.bytes.is_none() {
            part.bytes = Some(serde_json::to_vec(&part.value).unwrap_or_else(|_| b"null".to_vec()));
        }
        part.bytes.as_deref().unwrap_or(b"null")
    }

    /// 标脏：segments 为空表示整个分区变了，否则记录分区内的脏路径。
    fn mark_dirty(&mut self, idx: usize, segments: Vec<String>) {
        let part = &mut self.parts[idx];
        part.dirty = true;
        part.bytes = None;
        if segments.is_empty() {
            part.whole = true;
        } else if !part.whole {
            part.paths.push(segments);
        }
        self.full = None;
        self.version += 1;
    }
}

/// 把 source 沿 segments 定位到的当前值投影进 target（自动建中间对象）。
fn project_nested(target: &mut Value, source: &Value, segments: &[String]) {
    let Some((_, _)) = segments.split_first() else {
        *target = source.clone();
        return;
    };
    let mut cur = source;
    for seg in segments {
        let Some(next) = cur.get(seg) else {
            return;
        };
        cur = next;
    }
    insert_nested(target, segments, cur.clone());
}

fn insert_nested(target: &mut Value, segments: &[String], value: Value) {
    let Some((head, rest)) = segments.split_first() else {
        *target = value;
        return;
    };
    if !target.is_object() {
        *target = Value::Object(serde_json::Map::new());
    }
    let Value::Object(map) = target else { return };
    if rest.is_empty() {
        map.insert(head.clone(), value);
        return;
    }
    let entry = map
        .entry(head.clone())
        .or_insert_with(|| Value::Object(serde_json::Map::new()));
    insert_nested(entry, rest, value);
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
            state.get(&["status", "nickName"]).and_then(|v| v.as_str()),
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
    fn inventory_helpers() {
        let mut state = PlayerState::default_minimal();
        assert_eq!(state.inventory_count("30011"), 5);
        assert_eq!(state.inventory_add("30011", -5).unwrap(), 0);
        assert_eq!(state.inventory_count("missing_item"), 0);
        assert_eq!(state.inventory_add("missing_item", 2).unwrap(), 2);
    }

    #[test]
    fn real_save_partition_and_byte_parity() {
        let Ok(bytes) = std::fs::read(REAL_SAVE) else {
            eprintln!("skip: real save not found at {REAL_SAVE}");
            return;
        };
        let mut state = PlayerState::from_save_json(&bytes).unwrap();
        let whole: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(state.partition_count(), whole.as_object().unwrap().len());
        assert_eq!(state.partition_count(), 52);
        assert_eq!(
            state.user_bytes(),
            serde_json::to_vec(&whole).unwrap().as_slice(),
            "partition assembly must reproduce whole-tree bytes"
        );
        // 单分区改动后仍逐字节一致
        state.set_i64(&["status", "level"], 99).unwrap();
        let mut expected = whole;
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
