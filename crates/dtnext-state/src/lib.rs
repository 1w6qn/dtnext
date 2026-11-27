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

/// 服务端专用分区：既不下发给客户端（不在 user_bytes / delta 里），
/// 也不参与客户端可见字段；只随状态库落盘与 WAL 重放存在。
pub const EXT_PARTITION: &str = "dnExt";

/// 一个顶层分区（= 存档顶层键）。
struct Partition {
    key: String,
    /// 带引号、已转义的 JSON 键（避免每次拼接重新转义）。
    key_json: Vec<u8>,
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
            key_json: encode_key_json(&key),
            key,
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

/// 一个玩家的状态。
pub struct PlayerState {
    parts: Vec<Partition>,
    index: HashMap<String, usize>,
    version: u64,
    /// 全量 user 对象字节缓存（None = 需要重建）。
    full: Option<Vec<u8>>,
    /// 本响应尚未投影到 `deleted` 的完整路径（含顶层分区名）。
    deleted: Vec<Vec<String>>,
}

impl PlayerState {
    /// 从旧存档 JSON（user 全量对象）导入；先经 serde 规范化再拆分区。
    pub fn from_save_json(bytes: &[u8]) -> Result<Self> {
        let value: Value =
            serde_json::from_slice(bytes).map_err(|err| anyhow!("parse save json: {err}"))?;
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
            index,
            version: 0,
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
            index,
            version: 0,
            full: None,
            deleted: Vec::new(),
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

    /// 准备一次可回滚的业务操作；保留版本、delta 和持久化脏位，写入互不影响。
    /// 调用方必须先完成校验/持久化，再用准备好的状态替换原状态。
    /// 已解析的分区直接共享槽树，未解析的分区共享原始字节。
    pub fn fork(&self) -> Self {
        Self {
            parts: self
                .parts
                .iter()
                .map(|part| Partition {
                    key: part.key.clone(),
                    key_json: part.key_json.clone(),
                    raw: part.raw.clone(),
                    tree: part.tree.clone(),
                    size_hint: part.size_hint,
                    dirty: part.dirty,
                    whole: part.whole,
                    paths: part.paths.clone(),
                    persist_dirty: part.persist_dirty,
                })
                .collect(),
            index: self.index.clone(),
            version: self.version,
            full: None,
            deleted: self.deleted.clone(),
        }
    }

    /// 两个状态是否仍共享此分区的同一份内容，可在比较候选状态时跳过该分区。
    pub fn shares_partition(&self, other: &Self, key: &str) -> bool {
        let (Some(&left), Some(&right)) = (self.index.get(key), other.index.get(key)) else {
            return false;
        };
        let (left, right) = (&self.parts[left], &other.parts[right]);
        let same_tree = matches!((&left.tree, &right.tree),
            (Some(left), Some(right)) if Arc::ptr_eq(left, right));
        same_tree || matches!((&left.raw, &right.raw),
            (Some(left), Some(right)) if left.shares_bytes(right))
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

    /// 全量 user 对象字节（拼接一次，之后复用缓存）。
    pub fn user_bytes(&mut self) -> &[u8] {
        if self.full.is_none() {
            let cap = 2
                + self
                    .parts
                    .iter()
                    .filter(|part| part.key != EXT_PARTITION)
                    .map(|part| part.key_json.len() + 2 + part.size_hint)
                    .sum::<usize>();
            let mut out = Vec::with_capacity(cap);
            out.push(b'{');
            let mut first = true;
            for part in self.parts.iter() {
                if part.key == EXT_PARTITION {
                    continue;
                }
                if !first {
                    out.push(b',');
                }
                first = false;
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
        let deleted_paths = std::mem::take(&mut self.deleted);
        if !dirty && forced.is_empty() && deleted_paths.is_empty() {
            return None;
        }
        let mut node = DeltaNode::default();
        for i in 0..self.parts.len() {
            if !self.parts[i].dirty || self.parts[i].key == EXT_PARTITION {
                continue;
            }
            let part = &mut self.parts[i];
            if part.whole {
                node.insert(&[part.key.clone()], part.encoded());
                continue;
            }
            let key = part.key.clone();
            let paths = std::mem::take(&mut part.paths);
            let Ok(tree) = part.tree_ref() else {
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
            let Ok(tree) = part.tree_ref() else {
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
        // 官方删除投影：路径对到父对象，叶子数组列出要删除的兄弟键，例如
        // {"rlv2":{"current":{"player":{"zoneReward":["RELIC"]}}}}。
        let mut grouped: Vec<(Vec<String>, Vec<String>)> = Vec::new();
        for path in deleted_paths {
            let Some((leaf, parent)) = path.split_last() else {
                continue;
            };
            if parent.is_empty() {
                continue;
            }
            match grouped.iter_mut().find(|(keys, _)| keys == parent) {
                Some((_, leaves)) => leaves.push(leaf.clone()),
                None => grouped.push((parent.to_vec(), vec![leaf.clone()])),
            }
        }
        let mut deleted_node = DeltaNode::default();
        for (parent, leaves) in grouped {
            let Ok(bytes) = serde_json::to_vec(&leaves) else {
                continue;
            };
            deleted_node.insert(&parent, bytes);
        }
        for part in &mut self.parts {
            part.dirty = false;
            part.whole = false;
            part.paths.clear();
        }
        let mut out = Vec::with_capacity(64);
        out.extend_from_slice(b"{\"playerDataDelta\":{\"modified\":");
        node.encode(&mut out);
        out.extend_from_slice(b",\"deleted\":");
        deleted_node.encode(&mut out);
        out.extend_from_slice(b"}}");
        Some(String::from_utf8(out).expect("delta is utf8"))
    }

    /// 全量响应后清脏（全量状态已覆盖客户端视图）。
    pub fn clear_dirty(&mut self) {
        for part in &mut self.parts {
            part.dirty = false;
            part.whole = false;
            part.paths.clear();
        }
        self.deleted.clear();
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

    /// 自上次落库以来被修改的分区（编码后的紧凑 JSON 字节）；读取即清持久化脏位。
    ///
    /// 与 delta 脏位相互独立：delta 每次响应后清空，快照/淘汰仍要知道哪些分区需要写库。
    pub fn take_persist_partitions(&mut self) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for part in &mut self.parts {
            if part.persist_dirty {
                out.push((part.key.clone(), part.encoded()));
                part.persist_dirty = false;
            }
        }
        out
    }

    /// 仍有未落库分区的分区名（诊断/日志用）。
    pub fn persist_dirty_partitions(&self) -> Vec<&str> {
        self.parts
            .iter()
            .filter(|part| part.persist_dirty)
            .map(|part| part.key.as_str())
            .collect()
    }

    /// 全部分区的编码字节（落库首写/迁移用）；读取即清所有持久化脏位。
    ///
    /// 玩家第一次从种子构造时状态库里还没有基线，只写「改过的分区」会丢失其余分区，
    /// 因此首写要走全量镜像；之后再退化为增量写。
    pub fn take_full_partitions(&mut self) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::with_capacity(self.parts.len());
        for part in &mut self.parts {
            out.push((part.key.clone(), part.encoded()));
            part.persist_dirty = false;
        }
        out
    }

    /// 删除一条状态路径（不存在返回 false）；只标持久化脏位，不产生 delta（迁移用）。
    pub fn remove_value(&mut self, path: &[&str]) -> Result<bool> {
        self.remove_value_inner(path, false)
    }

    /// 删除一条状态路径并把删除投影到下一次 delta 的 `deleted` 段。
    pub fn remove_value_with_delta(&mut self, path: &[&str]) -> Result<bool> {
        self.remove_value_inner(path, true)
    }

    fn remove_value_inner(&mut self, path: &[&str], record_delta: bool) -> Result<bool> {
        let Some((head, rest)) = path.split_first() else {
            return Err(anyhow!("empty state path"));
        };
        let Some(&idx) = self.index.get(*head) else {
            return Ok(false);
        };
        if rest.is_empty() {
            return Ok(false);
        }
        let part = &mut self.parts[idx];
        if part.has_reusable_content() && !part.tree_ref()?.contains_at(rest) {
            return Ok(false);
        }
        let removed = part.tree_mut()?.remove_at(rest);
        if !removed {
            return Ok(false);
        }
        part.persist_dirty = true;
        if record_delta && part.key != EXT_PARTITION {
            let full: Vec<String> = path.iter().map(|segment| (*segment).to_string()).collect();
            if !self.deleted.contains(&full) {
                self.deleted.push(full);
            }
        }
        self.full = None;
        self.version += 1;
        Ok(true)
    }

    /// 全量内部字节（含仅服务端字段；落库/迁移用，不发客户端）。
    pub fn storage_bytes(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64);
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
        out
    }

    /// 读一个路径的当前值（返回克隆的 Value；热路径请用 get_i64）。
    pub fn get(&mut self, path: &[&str]) -> Option<Value> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        let tree = self.parts[idx].tree_ref().ok()?;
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
        let tree = self.parts[idx].tree_ref().ok()?;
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
        let tree = self.parts[idx].tree_ref().ok()?;
        let obj = if rest.is_empty() {
            tree
        } else {
            let mut cur = tree;
            for seg in rest {
                cur = match cur.get(seg)? {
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

    /// 指定分区已标脏的叶子路径（None = 分区不存在）。
    pub fn dirty_paths(&self, key: &str) -> Option<Vec<Vec<String>>> {
        let idx = *self.index.get(key)?;
        Some(self.parts[idx].paths.clone())
    }

    /// 指定分区是否被整体替换（delta 需要下发完整分区）。
    pub fn partition_is_whole(&self, key: &str) -> bool {
        match self.index.get(key) {
            Some(&idx) => self.parts[idx].whole,
            None => false,
        }
    }

    /// 追加除 exclude 之外的脏路径（顶层条目，不含外层花括号）。
    ///
    /// 被排除以外的分区若被整体替换（whole）返回 None，调用方退回通用路径。
    /// 成功时清空被写入分区的脏标记（被排除分区保持原样）。
    pub fn append_other_dirty_entries(
        &mut self,
        exclude: &[&str],
        out: &mut Vec<u8>,
    ) -> Option<()> {
        let mut node = DeltaNode::default();
        let mut wrote = false;
        for part in &mut self.parts {
            if !part.dirty || exclude.contains(&part.key.as_str()) {
                continue;
            }
            if part.whole {
                return None;
            }
            let key = part.key.clone();
            let paths = std::mem::take(&mut part.paths);
            let tree = part.tree_ref().ok()?;
            for segments in &paths {
                let Some(bytes) = tree.value_bytes(segments) else {
                    continue;
                };
                let mut path = Vec::with_capacity(segments.len() + 1);
                path.push(key.clone());
                path.extend(segments.iter().cloned());
                node.insert(&path, bytes);
                wrote = true;
            }
            part.dirty = false;
        }
        if wrote {
            node.encode_entries(out);
        }
        Some(())
    }

    /// 把指定分区的完整 JSON 字节追加到 out（未改时直拷原始/共享字节）；
    /// 返回分区是否存在。用于恒下发整分区的端点（building/sync），省掉中间 String。
    pub fn append_partition_json(&mut self, key: &str, out: &mut Vec<u8>) -> bool {
        let Some(&idx) = self.index.get(key) else {
            return false;
        };
        self.parts[idx].write_into(out);
        true
    }

    /// 路径是否存在（只查键，不克隆值；热路径的存在性判断用）。
    pub fn contains(&mut self, path: &[&str]) -> bool {
        let Some((head, rest)) = path.split_first() else {
            return false;
        };
        let Some(&idx) = self.index.get(*head) else {
            return false;
        };
        if rest.is_empty() {
            return true;
        }
        let Ok(tree) = self.parts[idx].tree_ref() else {
            return false;
        };
        tree.contains_at(rest)
    }

    /// 读数组路径的元素个数（只扫描原始字节，不构造 Value；贸易站库存上限判断每 tick 用）。
    pub fn array_len(&mut self, path: &[&str]) -> Option<usize> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        if rest.is_empty() {
            return None;
        }
        self.parts[idx].tree_ref().ok()?.array_len_at(rest)
    }

    /// 读一个浮点字段（生产进度等 processPoint；整数同样可读）。
    ///
    /// 直接读槽树，不构造 serde_json::Value（AP/信赖结算每 tick 读数百次）。
    pub fn get_f64(&mut self, path: &[&str]) -> Option<f64> {
        let (head, rest) = path.split_first()?;
        let idx = *self.index.get(*head)?;
        if rest.is_empty() {
            return None;
        }
        self.parts[idx].tree_ref().ok()?.f64_at(rest)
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
            let Some(Val::Obj(chars)) = tree.get_mut("chars") else {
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
            self.full = None;
            self.version += 1;
        }
        (advanced, recovered)
    }

    /// 基建信赖结算：给一个在岗/助战干员累加信赖（troop.chars 与 troop.charGroup 同步）。
    ///
    /// 返回 false 表示该实例不在 troop.chars（调用方跳过，与参考实现一致）。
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
            let Some(Val::Obj(chars)) = tree.get_mut("chars") else {
                return false;
            };
            let Some(Val::Obj(ch)) = chars.get_mut(inst) else {
                return false;
            };
            let favor = ch.leaf_f64("favorPoint").unwrap_or(0.0);
            changed |= ch.set_leaf_f64("favorPoint", favor + gain);
            let char_id = ch.leaf_str("charId").unwrap_or_default();
            if !char_id.is_empty() {
                if let Some(Val::Obj(groups)) = tree.get_mut("charGroup") {
                    if let Some(Val::Obj(group)) = groups.get_mut(char_id.as_str()) {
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
            self.full = None;
            self.version += 1;
        }
        true
    }

    /// 设置路径值，返回是否真的发生了变化（同值写入不标脏）。
    pub fn set_value(&mut self, path: &[&str], value: Value) -> Result<bool> {
        self.set_leaf(path, Val::from_json(&value))
    }

    /// 写一个浮点标量（不构造 serde_json::Value；浮点以 Val::Float 存储）。
    pub fn set_f64(&mut self, path: &[&str], value: f64) -> Result<bool> {
        self.set_leaf(path, Val::from_f64(value))
    }

    fn set_leaf(&mut self, path: &[&str], next: Val) -> Result<bool> {
        let (head, rest) = path
            .split_first()
            .ok_or_else(|| anyhow!("empty state path"))?;
        let idx = self.ensure_partition(head)?;
        let changed = if rest.is_empty() {
            // 整个分区替换：只保留编码后的字节，标记 whole。
            let mut bytes = Vec::new();
            next.encode(&mut bytes);
            let part = &mut self.parts[idx];
            if part.encoded() == bytes {
                false
            } else {
                part.tree = None;
                part.size_hint = bytes.len();
                part.raw = Some(Raw::Owned(Arc::new(bytes)));
                true
            }
        } else {
            let part = &mut self.parts[idx];
            let unchanged = part.has_reusable_content()
                && part.tree_ref()?.get_at(rest).is_some_and(|old| old.matches_write(&next));
            !unchanged && part.tree_mut()?.set_at(rest, next)?
        };
        if changed {
            self.mark_dirty(idx, rest);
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
        part.tree = Some(Arc::new(Obj::empty()));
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
        part.persist_dirty = true;
        if part.key == EXT_PARTITION {
            // 服务端扩展分区从不下发：只标持久化脏位，不产生 delta。
            return false;
        }
        part.dirty = true;
        part.whole = true;
        self.full = None;
        true
    }

    /// 标脏：segments 为空表示整个分区变了，否则记录分区内的脏路径。
    ///
    /// 整分区已被标记 whole 时不记录路径（也避免每个标量写入分配一份路径字符串）。
    fn mark_dirty(&mut self, idx: usize, segments: &[&str]) {
        let part = &mut self.parts[idx];
        part.persist_dirty = true;
        if part.key == EXT_PARTITION {
            // 服务端扩展分区不进 delta：只维护持久化脏位与版本号。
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
