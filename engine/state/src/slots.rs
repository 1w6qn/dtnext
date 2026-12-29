//! JSON 槽树按插入顺序保留对象键，未类型化的叶子保留紧凑 JSON 字节。

mod decode;
mod scan;
mod values;
mod write;

pub(crate) use decode::{split_top_object, SplitData};
use write::entry_head;
pub(crate) use write::{encode_key_json, write_f64, write_i64, write_key_json};

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use anyhow::{bail, Result};
use serde_json::Value;

#[derive(Clone)]
pub(crate) enum Val {
    /// 规范整数（可由 i64 无损表示且原文就是规范十进制）。
    Int(i64),
    Float(f64),
    /// 其它值的原始紧凑 JSON 字节（保序、保转义、零解析）。
    Raw(Arc<[u8]>),
    /// 候选状态写入时只复制路径上的对象，兄弟子树继续共享。
    Obj(Arc<Obj>),
}

/// 有序键值对（键保留原始转义字节，保证编码逐字节一致）。
#[derive(Clone)]
pub(crate) struct Entry {
    key: Arc<str>,
    /// 编码前缀（逗号 + 键 + 冒号；编码热路径一次 extend 写完整键与分隔符，首位去掉前导逗号）。
    head: Arc<[u8]>,
    val: Val,
}

#[derive(Clone)]
pub(crate) struct Obj {
    entries: Vec<Entry>,
    // 候选态更新已有字段时，键的位置不变。只有增删字段才分离索引。
    index: Option<Arc<HashMap<Arc<str>, usize>>>,
}

// A large partition contains thousands of rows with the same field names. Share the
// decoded name and its encoded key head while parsing one partition, never between users.
type ParsedKey = (Arc<str>, Arc<[u8]>);
struct ParsedKeys<'a> {
    entries: HashMap<&'a [u8], ParsedKey>,
    enabled: bool,
}

impl<'a> ParsedKeys<'a> {
    fn get(&mut self, raw: &'a [u8], escaped: bool, prefix: Option<&[u8]>) -> Result<ParsedKey> {
        let memoize = self.enabled && raw.len() <= 64;
        if memoize {
            if let Some(pair) = self.entries.get(raw) {
                return Ok(pair.clone());
            }
        }
        let key: Arc<str> = if escaped {
            Arc::from(dtnext_json::from_slice::<String>(raw)?)
        } else {
            Arc::from(serde_json::from_slice::<&str>(raw)?)
        };
        let head = prefix.map(Arc::from).unwrap_or_else(|| entry_head(&key));
        let pair = (key, head);
        if memoize && self.entries.len() < 128 {
            self.entries.insert(raw, pair.clone());
        }
        Ok(pair)
    }
}

impl Obj {
    const INDEX_THRESHOLD: usize = 8;

    /// 保留规则可观察的键序、值类型和浮点位模式，不做 JSON 数值归一化。
    pub(crate) fn same_ordered_values(&self, other: &Self) -> bool {
        self.len() == other.len()
            && self.entries().zip(other.entries())
                .all(|((ka, a), (kb, b))| ka == kb && a.same_ordered_value(b))
    }

    pub(crate) fn empty() -> Self {
        Self {
            entries: Vec::new(),
            index: None,
        }
    }

    pub(crate) fn from_json_map(map: &serde_json::Map<String, Value>) -> Result<Self> {
        let mut obj = Self {
            entries: Vec::with_capacity(map.len()),
            index: (map.len() >= Self::INDEX_THRESHOLD)
                .then(|| Arc::new(HashMap::with_capacity(map.len()))),
        };
        for (key, value) in map {
            obj.append(Arc::from(key.as_str()), entry_head(key), Val::from_json(value)?);
        }
        Ok(obj)
    }

    // Deferred deletions compare only keys and object nesting, never old leaf values.
    pub(crate) fn encode_deletion_shape(&self, out: &mut Vec<u8>) {
        out.push(b'{');
        for (index, entry) in self.entries.iter().enumerate() {
            out.extend_from_slice(&entry.head[usize::from(index == 0)..]);
            match &entry.val {
                Val::Obj(object) => object.encode_deletion_shape(out),
                _ => out.push(b'0'),
            }
        }
        out.push(b'}');
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    /// 仅追加已确认不存在的键。
    fn append(&mut self, key: Arc<str>, head: Arc<[u8]>, val: Val) {
        if let Some(index) = &mut self.index {
            Arc::make_mut(index).insert(key.clone(), self.entries.len());
        }
        self.push_entry(key, head, val);
    }

    fn push_entry(&mut self, key: Arc<str>, head: Arc<[u8]>, val: Val) {
        self.entries.push(Entry { key, head, val });
        if self.index.is_none() && self.len() == Self::INDEX_THRESHOLD {
            let index = self.entries.iter().enumerate()
                .map(|(i, entry)| (Arc::clone(&entry.key), i))
                .collect();
            self.index = Some(Arc::new(index));
        }
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.key.as_ref())
    }

    /// 按存档插入顺序借用对象成员，不构造子树的 JSON 副本。
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, &Val)> {
        self.shared_entries().map(|(key, value)| (key.as_ref(), value))
    }

    pub(crate) fn shared_entries(&self) -> impl ExactSizeIterator<Item = (&Arc<str>, &Val)> {
        self.entries.iter().map(|entry| (&entry.key, &entry.val))
    }

    fn position(&self, key: &str) -> Option<usize> {
        match &self.index {
            Some(index) => index.get(key).copied(),
            None => self.entries.iter().position(|entry| entry.key.as_ref() == key),
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Val> {
        self.position(key).map(|idx| &self.entries[idx].val)
    }

    fn get_mut(&mut self, key: &str) -> Option<&mut Val> {
        let idx = self.position(key)?;
        Some(&mut self.entries[idx].val)
    }

    pub(crate) fn child_mut(&mut self, key: &str) -> Option<&mut Obj> {
        let Val::Obj(child) = self.get_mut(key)? else { return None };
        Some(Arc::make_mut(child))
    }

    /// 设置键值（已存在则保持位置，否则追加）。
    pub(crate) fn set(&mut self, key: &str, val: Val) {
        if let Some(old) = self.get_mut(key) {
            *old = val;
            return;
        }
        self.append(Arc::from(key), entry_head(key), val);
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        out.push(b'{');
        for (n, entry) in self.entries.iter().enumerate() {
            out.extend_from_slice(&entry.head[usize::from(n == 0)..]);
            entry.val.encode(out);
        }
        out.push(b'}');
    }

    /// 结果日志按 JSON 值编码。字段名前缀已在建树时规范化，原始叶子仍可能含转义或非规范数字。
    pub(crate) fn encode_changes(
        &self,
        out: &mut Vec<u8>,
        remaining: usize,
        mut children: Option<&mut crate::PartitionEncodeCache>,
    ) -> Result<()> {
        let Some(depth) = remaining.checked_sub(1) else { bail!("partition too deep") };
        out.push(b'{');
        for (i, entry) in self.entries.iter().enumerate() {
            out.extend_from_slice(&entry.head[usize::from(i == 0)..]);
            match &entry.val {
                Val::Obj(child) => match children.as_deref_mut() {
                    Some(cache) => cache.append(child, out, depth)?,
                    None => child.encode_changes(out, depth, None)?,
                },
                Val::Raw(bytes) => match bytes.as_ref() {
                    b"null" | b"true" | b"false" => out.extend_from_slice(bytes),
                    b"[]" if depth > 0 => out.extend_from_slice(bytes),
                    [b'"', ..] => match entry.val.string_value() {
                        Some(std::borrow::Cow::Borrowed(_)) => out.extend_from_slice(bytes),
                        Some(text) => serde_json::to_writer(&mut *out, &text)?,
                        None => bail!("invalid JSON string in partition"),
                    },
                    _ => {
                        let leaf: Value = dtnext_json::from_slice(bytes)?;
                        if !dtnext_json::fits_depth(&leaf, depth) {
                            bail!("partition too deep");
                        }
                        serde_json::to_writer(&mut *out, &leaf)?;
                    }
                },
                value => value.encode(out),
            }
        }
        out.push(b'}');
        Ok(())
    }

    pub(crate) fn to_map(&self) -> serde_json::Map<String, Value> {
        let mut map = serde_json::Map::with_capacity(self.len());
        for entry in &self.entries {
            map.insert(entry.key.to_string(), entry.val.to_value());
        }
        map
    }

    pub(crate) fn to_value(&self) -> Value {
        Value::Object(self.to_map())
    }
}

impl Obj {
    pub(crate) fn get_at(&self, segments: &[impl AsRef<str>]) -> Option<&Val> {
        let (head, rest) = segments.split_first()?;
        let mut value = self.get(head.as_ref())?;
        for segment in rest {
            value = value.as_object()?.get(segment.as_ref())?;
        }
        Some(value)
    }

    pub(crate) fn leaf_f64(&self, key: &str) -> Result<Option<f64>> {
        self.get(key).map(|value| {
            value.as_f64().filter(|v| v.is_finite())
                .ok_or_else(|| anyhow::anyhow!("invalid numeric state field {key}"))
        }).transpose()
    }

    pub(crate) fn changed_f64(&self, key: &str, value: f64) -> Result<Option<Val>> {
        let next = Val::from_f64(value)?;
        Ok((!self.get(key).is_some_and(|old| old.matches_write(&next))).then_some(next))
    }

    pub(crate) fn remove_at(&mut self, segments: &[&str]) -> Option<Val> {
        let (head, rest) = segments.split_first()?;
        if rest.is_empty() {
            let pos = self.position(head)?;
            let removed = self.entries.remove(pos);
            if self.len() < Self::INDEX_THRESHOLD {
                self.index = None;
            } else if let Some(index) = &mut self.index {
                let index = Arc::make_mut(index);
                index.remove(*head);
                for (n, entry) in self.entries.iter().enumerate().skip(pos) {
                    *index.get_mut(&entry.key).expect("indexed entry") = n;
                }
            }
            return Some(removed.val);
        }
        self.child_mut(head)?.remove_at(rest)
    }

    pub(crate) fn set_at(&mut self, parents: &[&str], key: &str, value: Val) -> Result<()> {
        let mut target = self;
        for &name in parents {
            let index = match target.position(name) {
                Some(index) => index,
                None => {
                    let index = target.len();
                    target.append(Arc::from(name), entry_head(name), Val::Obj(Arc::new(Obj::empty())));
                    index
                }
            };
            let Val::Obj(child) = &mut target.entries[index].val else {
                bail!("state path {parents:?} hits a non-object at {name}");
            };
            target = Arc::make_mut(child);
        }
        target.set(key, value);
        Ok(())
    }
}
