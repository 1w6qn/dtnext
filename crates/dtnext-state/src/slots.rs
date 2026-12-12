//! 类型化 JSON 槽模型（M1）：对象 / 整型叶子 / 原始字节叶子。
//!
//! 权威状态不再保存 serde_json::Value：
//! - 分区在首次被修改/深读取时解析成 Obj（有序键表，插入序 = 存档键序）；
//! - 数字在能无损表示为 i64 且与原文逐字节一致时存 Val::Int，其余值（字符串、
//!   浮点、数组、null、无法规范化的数字）存 Val::Raw（原始紧凑 JSON 字节）；
//! - 编码是直接写字节：键与 Raw 值零拷贝输出，因此未修改字段/未知字段/键序天然保真。
//!
//! 该模型只把"当前端点真正会读写的东西"（整型标量、嵌套对象里的整型）类型化；
//! 完整 52 分区的生成式结构体留到后续里程碑（见 docs/design.md §5）。

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use anyhow::{bail, Result};
use serde_json::Value;

/// 对象里的一个值。
#[derive(Clone)]
pub(crate) enum Val {
    /// 规范整数（可由 i64 无损表示且原文就是规范十进制）。
    Int(i64),
    /// 浮点数（服务端写入的 f64；编码时按 serde_json 的 f64 格式写出）。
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

/// 一个 JSON 对象：插入序键表 + 名字索引。
#[derive(Clone)]
pub(crate) struct Obj {
    entries: Vec<Entry>,
    // 候选态更新已有字段时，键的位置不变。只有增删字段才分离索引。
    index: Option<Arc<HashMap<Arc<str>, usize>>>,
}

impl Obj {
    const INDEX_THRESHOLD: usize = 8;

    /// 与转成 JSON 对象后比较的语义一致，键序无关，候选态共享的子树无需展开。
    pub(crate) fn same_content(&self, other: &Self) -> bool {
        self.len() == other.len() && self.entries().all(|(key, left)| {
            let Some(right) = other.get(key) else { return false };
            match (left, right) {
                (Val::Obj(a), Val::Obj(b)) => Arc::ptr_eq(a, b) || a.same_content(b),
                (Val::Int(a), Val::Int(b)) => a == b,
                (Val::Raw(a), Val::Raw(b)) if Arc::ptr_eq(a, b) || a == b => true,
                // 不同转义、数值表示和数组仍须按 JSON 值判断。
                _ => left.to_value() == right.to_value(),
            }
        })
    }

    pub(crate) fn empty() -> Self {
        Self {
            entries: Vec::new(),
            index: None,
        }
    }

    /// 由 `serde_json` 对象建槽树（键序与 Value 的 Map 一致）。
    pub(crate) fn from_json_map(map: &serde_json::Map<String, Value>) -> Self {
        let mut obj = Self {
            entries: Vec::with_capacity(map.len()),
            index: (map.len() >= Self::INDEX_THRESHOLD)
                .then(|| Arc::new(HashMap::with_capacity(map.len()))),
        };
        for (key, value) in map {
            obj.append(Arc::from(key.as_str()), entry_head(key), Val::from_json(value));
        }
        obj
    }

    // Deferred deletions compare only keys and object nesting, never old leaf values.
    pub(crate) fn deletion_shape(&self) -> Self {
        let mut entries = Vec::with_capacity(self.len());
        for entry in &self.entries {
            let value = match &entry.val {
                Val::Obj(object) => Val::Obj(Arc::new(object.deletion_shape())),
                _ => Val::Int(0),
            };
            entries.push(Entry {
                key: Arc::clone(&entry.key),
                head: Arc::clone(&entry.head),
                val: value,
            });
        }
        Self { entries, index: self.index.clone() }
    }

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

    /// 解析一个 JSON 对象 token（其余值保留原始字节）。
    pub(crate) fn parse_object(token: &[u8]) -> Result<Self> {
        let mut i = 0;
        let obj = Self::parse_object_at(token, &mut i)?;
        skip_ws(token, &mut i);
        if i != token.len() {
            bail!("trailing bytes after json object");
        }
        Ok(obj)
    }

    fn parse_object_at(b: &[u8], i: &mut usize) -> Result<Self> {
        skip_ws(b, i);
        if b.get(*i) != Some(&b'{') {
            bail!("expected json object");
        }
        *i += 1;
        let mut obj = Self::empty();
        skip_ws(b, i);
        if b.get(*i) == Some(&b'}') {
            *i += 1;
            return Ok(obj);
        }
        loop {
            skip_ws(b, i);
            if b.get(*i) != Some(&b'"') {
                bail!("expected json object key");
            }
            let key_start = *i;
            scan_string_end(b, i)?;
            let raw_key = &b[key_start..*i];
            let escaped = raw_key.contains(&b'\\');
            let key: Arc<str> = if escaped {
                Arc::from(dtnext_json::from_slice::<String>(raw_key)?)
            } else {
                Arc::from(serde_json::from_slice::<&str>(raw_key)?)
            };
            skip_ws(b, i);
            if b.get(*i) != Some(&b':') {
                bail!("expected ':' after json key");
            }
            // 紧凑 JSON 的非首键已有完整前缀。空白和转义仍按规范重新编码。
            let prefix = if !escaped && b[key_start - 1] == b',' && *i == key_start + raw_key.len() {
                Some(&b[key_start - 1..=*i])
            } else {
                None
            };
            *i += 1;
            skip_ws(b, i);
            let val = Self::parse_value_at(b, i)?;
            // 解析时索引尚未共享，一次查找同时处理重复键和新键。
            let idx = if let Some(index) = &mut obj.index {
                *Arc::make_mut(index).entry(Arc::clone(&key)).or_insert(obj.entries.len())
            } else {
                obj.position(&key).unwrap_or(obj.len())
            };
            if idx < obj.len() {
                obj.entries[idx].val = val;
            } else {
                let head = prefix.map(Arc::from).unwrap_or_else(|| entry_head(&key));
                obj.push_entry(key, head, val);
            }
            skip_ws(b, i);
            match b.get(*i) {
                Some(b',') => *i += 1,
                Some(b'}') => {
                    *i += 1;
                    return Ok(obj);
                }
                _ => bail!("expected ',' or '}}' in json object"),
            }
        }
    }

    fn parse_value_at(b: &[u8], i: &mut usize) -> Result<Val> {
        match b.get(*i) {
            Some(b'{') => Ok(Val::Obj(Arc::new(Self::parse_object_at(b, i)?))),
            Some(b'"') => {
                let start = *i;
                scan_string_end(b, i)?;
                Ok(Val::Raw(Arc::from(&b[start..*i])))
            }
            Some(b'[') => {
                let start = *i;
                let mut info = ScanInfo::default();
                scan_value(b, i, &mut info)?;
                Ok(Val::Raw(Arc::from(&b[start..*i])))
            }
            Some(_) => {
                let start = *i;
                let mut info = ScanInfo::default();
                scan_literal(b, i, &mut info)?;
                let token = &b[start..*i];
                match parse_int_token(token) {
                    Some(n) => Ok(Val::Int(n)),
                    None => Ok(Val::Raw(Arc::from(token))),
                }
            }
            None => bail!("unexpected end of json"),
        }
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

    /// 对象键名（插入序）。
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

    /// 编码为紧凑 JSON 对象字节。
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        out.push(b'{');
        for (n, entry) in self.entries.iter().enumerate() {
            out.extend_from_slice(&entry.head[usize::from(n == 0)..]);
            entry.val.encode(out);
        }
        out.push(b'}');
    }

    /// 结果日志按 JSON 值编码。字段名前缀已在建树时规范化，原始叶子仍可能含转义或非规范数字。
    pub(crate) fn encode_changes(&self, out: &mut Vec<u8>, remaining: usize) -> Result<()> {
        let Some(depth) = remaining.checked_sub(1) else { bail!("partition too deep") };
        out.push(b'{');
        for (i, entry) in self.entries.iter().enumerate() {
            out.extend_from_slice(&entry.head[usize::from(i == 0)..]);
            match &entry.val {
                Val::Obj(child) => child.encode_changes(out, depth)?,
                Val::Raw(bytes) => match bytes.as_ref() {
                    b"null" | b"true" | b"false" => out.extend_from_slice(bytes),
                    b"[]" if depth > 0 => out.extend_from_slice(bytes),
                    [b'"', ..] => match entry.val.string_value() {
                        Some(std::borrow::Cow::Borrowed(_)) => out.extend_from_slice(bytes),
                        text => serde_json::to_writer(&mut *out, &text)?,
                    },
                    _ => {
                        let leaf = entry.val.to_value();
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

    pub(crate) fn to_value(&self) -> Value {
        let mut map = serde_json::Map::with_capacity(self.len());
        for entry in &self.entries {
            map.insert(entry.key.to_string(), entry.val.to_value());
        }
        Value::Object(map)
    }

    /// 沿路径取当前值的编码字节（delta 投影用；路径不存在返回 None）。
    pub(crate) fn value_bytes(&self, segments: &[String]) -> Option<Vec<u8>> {
        let (head, rest) = segments.split_first()?;
        let mut cur = self.get(head)?;
        for seg in rest {
            match cur {
                Val::Obj(obj) => cur = obj.get(seg)?,
                _ => return None,
            }
        }
        let mut out = Vec::new();
        cur.encode(&mut out);
        Some(out)
    }
}

impl Val {
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        match self {
            Val::Int(n) => write_i64(out, *n),
            Val::Float(v) => write_f64(out, *v),
            Val::Raw(bytes) => out.extend_from_slice(bytes),
            Val::Obj(obj) => obj.encode(out),
        }
    }

    /// 数组元素个数（数组以原始字节保存；对象返回条目数）。
    pub(crate) fn array_len(&self) -> Option<usize> {
        match self {
            Val::Raw(bytes) if bytes.first() == Some(&b'[') => count_array_items(bytes),
            Val::Obj(obj) => Some(obj.entries.len()),
            _ => None,
        }
    }

    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Val::Int(n) => Some(*n),
            Val::Raw(bytes) => parse_int_token(bytes),
            Val::Float(_) | Val::Obj(_) => None,
        }
    }

    /// 普通字符串直接向已校验的 JSON 借用；含转义的字符串按同一解码规则还原。
    pub(crate) fn string_value(&self) -> Option<std::borrow::Cow<'_, str>> {
        let Self::Raw(bytes) = self else { return None };
        if bytes.first() != Some(&b'"') {
            return None;
        }
        match serde_json::from_slice::<&str>(bytes) {
            Ok(text) => Some(std::borrow::Cow::Borrowed(text)),
            Err(_) => dtnext_json::from_slice::<String>(bytes).ok().map(std::borrow::Cow::Owned),
        }
    }

    /// 读浮点值（整型/浮点/原始字节都支持；热路径不构造 serde_json::Value）。
    pub(crate) fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Int(n) => Some(*n as f64),
            Val::Float(v) => Some(*v),
            Val::Raw(bytes) => std::str::from_utf8(bytes)
                .ok()
                .and_then(|text| text.parse::<f64>().ok()),
            Val::Obj(_) => None,
        }
    }

    pub(crate) fn from_f64(value: f64) -> Val {
        if value.is_finite() {
            Val::Float(value)
        } else {
            Val::Raw(Arc::from(&b"null"[..]))
        }
    }

    pub(crate) fn to_value(&self) -> Value {
        match self {
            Val::Int(n) => Value::from(*n),
            Val::Float(v) => Value::from(*v),
            Val::Raw(bytes) => match bytes.as_ref() {
                b"null" => Value::Null,
                b"true" => Value::Bool(true),
                b"false" => Value::Bool(false),
                b"[]" => Value::Array(Vec::new()),
                [b'"', ..] => self.string_value()
                    .map(|s| Value::String(s.into_owned()))
                    .unwrap_or(Value::Null),
                _ => dtnext_json::from_slice(bytes).unwrap_or(Value::Null),
            },
            Val::Obj(obj) => obj.to_value(),
        }
    }

    pub(crate) fn from_json(value: &Value) -> Val {
        match value {
            Value::Number(number) => {
                if let Some(n) = number.as_i64() {
                    if Value::from(n) == *value {
                        return Val::Int(n);
                    }
                }
                if number.is_f64() {
                    if let Some(v) = number.as_f64() {
                        return Val::Float(v);
                    }
                }
                Val::Raw(serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec()).into())
            }
            // 对象要建成槽树而不是原始字节：否则后续对它的嵌套路径写入会命中
            // 「state path ... hits a non-object」（战斗凭证写 settled 就是这种用法）。
            Value::Object(map) => Val::Obj(Arc::new(Obj::from_json_map(map))),
            _ => Val::Raw(serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec()).into()),
        }
    }

    /// 判断写入是否可复用现有槽值，避免在 AP 和信赖结算时编码两次标量。
    pub(crate) fn matches_write(&self, other: &Val) -> bool {
        match (self, other) {
            (Val::Int(a), Val::Int(b)) => a == b,
            (Val::Raw(a), Val::Raw(b)) => a == b,
            (Val::Float(a), Val::Float(b)) => a.to_bits() == b.to_bits(),
            // 浮点结算沿用数值相等的现有整数；显式整数写入须供 get_i64 读取。
            (Val::Int(a), Val::Float(b)) => b.fract() == 0.0 && *a as f64 == *b,
            (Val::Float(_), Val::Int(_)) => false,
            (Val::Int(a), Val::Raw(b)) | (Val::Raw(b), Val::Int(a)) => {
                let mut tmp = Vec::new();
                write_i64(&mut tmp, *a);
                tmp.as_slice() == b.as_ref()
            }
            (Val::Float(a), Val::Raw(b)) | (Val::Raw(b), Val::Float(a)) => {
                let mut tmp = Vec::new();
                write_f64(&mut tmp, *a);
                tmp.as_slice() == b.as_ref()
            }
            _ => {
                let mut a = Vec::new();
                let mut b = Vec::new();
                self.encode(&mut a);
                other.encode(&mut b);
                a == b
            }
        }
    }
}

/// 数一个合法紧凑 JSON 数组的字面元素个数（跳过字符串与嵌套结构）。
fn count_array_items(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut i = 1;
    while i < bytes.len() && (bytes[i] as char).is_ascii_whitespace() {
        i += 1;
    }
    if bytes.get(i) == Some(&b']') {
        return Some(0);
    }
    let mut depth = 1i32;
    let mut count = 1usize;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        i += 1;
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'[' | b'{' => depth += 1,
            b']' | b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(count);
                }
            }
            b',' if depth == 1 => count += 1,
            _ => {}
        }
    }
    None
}

impl Obj {
    /// 沿路径读数组元素个数（只扫描原始字节，不构造 Value）。
    pub(crate) fn array_len_at(&self, segments: &[&str]) -> Option<usize> {
        let (head, rest) = segments.split_first()?;
        let mut cur = self.get(head)?;
        for seg in rest {
            match cur {
                Val::Obj(obj) => cur = obj.get(seg)?,
                _ => return None,
            }
        }
        cur.array_len()
    }

    pub(crate) fn get_at(&self, segments: &[&str]) -> Option<&Val> {
        let (head, rest) = segments.split_first()?;
        let mut cur = self.get(head)?;
        for seg in rest {
            match cur {
                Val::Obj(obj) => cur = obj.get(seg)?,
                _ => return None,
            }
        }
        Some(cur)
    }

    /// 沿路径取当前值的克隆（路径不存在返回 None）。
    pub(crate) fn value_at(&self, segments: &[&str]) -> Option<Value> {
        self.get_at(segments).map(Val::to_value)
    }

    /// 路径是否存在（只查键，不克隆值）。
    pub(crate) fn contains_at(&self, segments: &[&str]) -> bool {
        segments.is_empty() || self.get_at(segments).is_some()
    }

    pub(crate) fn i64_at(&self, segments: &[&str]) -> Option<i64> {
        let (head, rest) = segments.split_first()?;
        let mut cur = self.get(head)?;
        for seg in rest {
            match cur {
                Val::Obj(obj) => cur = obj.get(seg)?,
                _ => return None,
            }
        }
        cur.as_i64()
    }

    /// 遍历直接子条目（键 + 可变值），供热路径批量读写叶子。
    pub(crate) fn entries_mut(&mut self) -> impl Iterator<Item = (&str, &mut Val)> {
        self.entries
            .iter_mut()
            .map(|entry| (entry.key.as_ref(), &mut entry.val))
    }

    /// 读直接子键的字符串值（字符串叶子以原始字节保存，仅这里解析一次）。
    pub(crate) fn leaf_str(&self, key: &str) -> Option<String> {
        match self.get(key)? {
            Val::Raw(bytes) => dtnext_json::from_slice(bytes).ok(),
            _ => None,
        }
    }

    /// 读直接子键的浮点值（不构造 serde_json::Value）。
    pub(crate) fn leaf_f64(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Val::as_f64)
    }

    /// 写直接子键的浮点值；返回是否真的变化（同值跳过，便于聚合脏标记）。
    pub(crate) fn set_leaf_f64(&mut self, key: &str, value: f64) -> bool {
        let next = Val::from_f64(value);
        if let Some(old) = self.get_mut(key) {
            if old.matches_write(&next) {
                return false;
            }
            *old = next;
        } else {
            self.append(Arc::from(key), entry_head(key), next);
        }
        true
    }

    /// 沿路径读浮点值（不构造 serde_json::Value）。
    pub(crate) fn f64_at(&self, segments: &[&str]) -> Option<f64> {
        let (head, rest) = segments.split_first()?;
        let mut cur = self.get(head)?;
        for seg in rest {
            match cur {
                Val::Obj(obj) => cur = obj.get(seg)?,
                _ => return None,
            }
        }
        cur.as_f64()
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

    /// 设置嵌套路径（中间缺失的键按空对象补齐）；返回是否真的改变。
    pub(crate) fn set_at(&mut self, segments: &[&str], val: Val) -> Result<bool> {
        let Some((head, rest)) = segments.split_first() else {
            bail!("empty state path");
        };
        if rest.is_empty() {
            if let Some(old) = self.get(head) {
                if old.matches_write(&val) {
                    return Ok(false);
                }
            }
            self.set(head, val);
            return Ok(true);
        }
        if self.get(head).is_none() {
            self.set(head, Val::Obj(Arc::new(Obj::empty())));
        }
        match self.child_mut(head) {
            Some(inner) => inner.set_at(rest, val),
            _ => bail!("state path {segments:?} hits a non-object"),
        }
    }
}

/// delta 的投影树：路径前缀合并，叶子是当前值的编码字节。
#[derive(Default)]
pub(crate) struct DeltaNode {
    entries: Vec<(String, DeltaNode)>,
    // 小对象直接扫描。宽对象的索引只负责查找，编码始终按 entries 的首次插入顺序。
    index: Option<Box<HashMap<String, usize>>>,
    leaf: Option<Vec<u8>>,
}

impl DeltaNode {
    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn insert(&mut self, segments: impl IntoIterator<Item = String>, value: Vec<u8>) {
        let mut node = self;
        for key in segments {
            node = node.child(key);
        }
        node.leaf = Some(value);
    }

    pub(crate) fn child(&mut self, head: String) -> &mut Self {
        let found = match &self.index {
            Some(index) => index.get(&head).copied(),
            None => self.entries.iter().position(|(key, _)| *key == head),
        };
        let idx = found.unwrap_or_else(|| {
            let idx = self.entries.len();
            self.entries.push((head, DeltaNode::default()));
            if let Some(index) = &mut self.index {
                index.insert(self.entries[idx].0.clone(), idx);
            } else if self.entries.len() == 32 {
                let index = self.entries.iter().enumerate()
                    .map(|(i, (key, _))| (key.clone(), i))
                    .collect();
                self.index = Some(Box::new(index));
            }
            idx
        });
        &mut self.entries[idx].1
    }

    /// 只写条目（不带外层花括号与前导逗号），供手工续写已开头的 modified 对象。
    pub(crate) fn encode_entries(&self, out: &mut Vec<u8>) {
        for (n, (key, node)) in self.entries.iter().enumerate() {
            if n > 0 {
                out.push(b',');
            }
            write_key_json(out, key);
            out.push(b':');
            match &node.leaf {
                Some(bytes) => out.extend_from_slice(bytes),
                None => node.encode(out),
            }
        }
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        out.push(b'{');
        self.encode_entries(out);
        out.push(b'}');
    }
}

/// 写 f64（与 serde_json 的 f64 文本逐字节一致，无中间 String）。
///
/// 刻意不做「整值浮点写整数文本」的快路径：它只省约 10% 编码时间，却会让
/// 响应里所有整值浮点字面量从 220.0 变成 220（真实档一轮 1344 处漂移），
/// 逐字节回归门随之失效；编码收益远小于验证强度，故只保留输出等价的变换。
pub(crate) fn write_f64(out: &mut Vec<u8>, value: f64) {
    if serde_json::to_writer(&mut *out, &value).is_err() {
        out.extend_from_slice(b"null");
    }
}

/// 00..99 的两位十进制字节表（整数编码一次写两位，少一半除法）。
const DIGIT_PAIRS: &[u8; 200] = b"00010203040506070809101112131415161718192021222324252627282930313233343536373839404142434445464748495051525354555657585960616263646566676869707172737475767778798081828384858687888990919293949596979899";

/// 写 i64（无 fmt 分配；两位一组，热路径为时间戳等 10 位整数）。
pub(crate) fn write_i64(out: &mut Vec<u8>, n: i64) {
    if n == 0 {
        out.push(b'0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut v = n.unsigned_abs();
    while v >= 100 {
        let pair = ((v % 100) as usize) * 2;
        v /= 100;
        i -= 2;
        buf[i] = DIGIT_PAIRS[pair];
        buf[i + 1] = DIGIT_PAIRS[pair + 1];
    }
    if v >= 10 {
        let pair = (v as usize) * 2;
        i -= 2;
        buf[i] = DIGIT_PAIRS[pair];
        buf[i + 1] = DIGIT_PAIRS[pair + 1];
    } else {
        i -= 1;
        buf[i] = b'0' + v as u8;
    }
    if n < 0 {
        out.push(b'-');
    }
    out.extend_from_slice(&buf[i..]);
}

fn entry_head(key: &str) -> Arc<[u8]> {
    let mut head = Vec::with_capacity(key.len() + 4);
    head.push(b',');
    write_key_json(&mut head, key);
    head.push(b':');
    head.into()
}

pub(crate) fn encode_key_json(key: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(key.len() + 2);
    write_key_json(&mut out, key);
    out
}

pub(crate) fn write_key_json(out: &mut Vec<u8>, key: &str) {
    let simple = key.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\');
    if simple {
        out.push(b'"');
        out.extend_from_slice(key.as_bytes());
        out.push(b'"');
    } else {
        serde_json::to_writer(out, key).expect("string key is JSON");
    }
}

// ---- 扫描：顶层分区切分 + token 规范化 ----

/// 顶层对象切分出来的一份分区数据。
pub(crate) enum SplitData {
    /// 输入本身就是规范紧凑 JSON，可直接按区间零拷贝引用。
    Slice(Range<usize>),
    /// 需要规范化（含空白/浮点/转义）后的独立字节。
    Owned(Vec<u8>),
}

pub(crate) struct SplitPart {
    pub key: String,
    pub data: SplitData,
}

/// 把顶层 JSON 对象切成 (key, 紧凑 value 字节)；输入按插入序返回，重复键保留首位置末值。
pub(crate) fn split_top_object(bytes: &[u8]) -> Result<Vec<SplitPart>> {
    let mut i = 0;
    skip_ws(bytes, &mut i);
    if bytes.get(i) != Some(&b'{') {
        bail!("save json must be an object");
    }
    i += 1;
    let mut out: Vec<SplitPart> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    skip_ws(bytes, &mut i);
    if bytes.get(i) == Some(&b'}') {
        i += 1;
    } else {
        loop {
            skip_ws(bytes, &mut i);
            if bytes.get(i) != Some(&b'"') {
                bail!("expected partition key");
            }
            let key_start = i;
            scan_string_end(bytes, &mut i)?;
            let raw_key = &bytes[key_start..i];
            let key: String = dtnext_json::from_slice(raw_key)?;
            skip_ws(bytes, &mut i);
            if bytes.get(i) != Some(&b':') {
                bail!("expected ':' after partition key");
            }
            i += 1;
            skip_ws(bytes, &mut i);
            let value_start = i;
            let mut info = ScanInfo::default();
            scan_value(bytes, &mut i, &mut info)?;
            let value_end = i;
            let data = if info.ws || info.string_exotic || info.floatish {
                let value: Value = dtnext_json::from_slice(&bytes[value_start..value_end])?;
                SplitData::Owned(serde_json::to_vec(&value)?)
            } else {
                SplitData::Slice(value_start..value_end)
            };
            match index.get(&key) {
                Some(&idx) => out[idx].data = data,
                None => {
                    index.insert(key.clone(), out.len());
                    out.push(SplitPart { key, data });
                }
            }
            skip_ws(bytes, &mut i);
            match bytes.get(i) {
                Some(b',') => i += 1,
                Some(b'}') => {
                    i += 1;
                    break;
                }
                _ => bail!("expected ',' or '}}' after partition value"),
            }
        }
    }
    skip_ws(bytes, &mut i);
    if i != bytes.len() {
        bail!("trailing bytes after save json");
    }
    Ok(out)
}

#[derive(Default)]
struct ScanInfo {
    ws: bool,
    string_exotic: bool,
    floatish: bool,
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while matches!(b.get(*i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        *i += 1;
    }
}

fn skip_ws_info(b: &[u8], i: &mut usize, info: &mut ScanInfo) {
    let start = *i;
    skip_ws(b, i);
    if *i != start {
        info.ws = true;
    }
}

/// 扫过一个字符串 token（i 指向起始引号），返回结束后的位置。
fn scan_string_end(b: &[u8], i: &mut usize) -> Result<usize> {
    let mut j = *i + 1;
    while let Some(offset) = b.get(j..).and_then(|rest| memchr::memchr2(b'"', b'\\', rest)) {
        j += offset;
        if b[j] == b'"' {
            *i = j + 1;
            return Ok(j + 1);
        }
        j += 2;
    }
    bail!("unterminated json string")
}

fn scan_string_info(b: &[u8], i: &mut usize, info: &mut ScanInfo) -> Result<()> {
    let start = *i;
    let end = scan_string_end(b, i)?;
    let token = &b[start..end];
    if !info.string_exotic && memchr::memchr_iter(b'\\', token)
        .any(|pos| matches!(token.get(pos + 1), Some(b'u' | b'/')))
    {
        info.string_exotic = true;
    }
    Ok(())
}

fn scan_value(b: &[u8], i: &mut usize, info: &mut ScanInfo) -> Result<()> {
    skip_ws_info(b, i, info);
    match b.get(*i) {
        Some(b'"') => scan_string_info(b, i, info),
        Some(b'{') => {
            *i += 1;
            skip_ws_info(b, i, info);
            if b.get(*i) == Some(&b'}') {
                *i += 1;
                return Ok(());
            }
            loop {
                skip_ws_info(b, i, info);
                if b.get(*i) != Some(&b'"') {
                    bail!("expected json object key");
                }
                scan_string_info(b, i, info)?;
                skip_ws_info(b, i, info);
                if b.get(*i) != Some(&b':') {
                    bail!("expected ':' in json object");
                }
                *i += 1;
                scan_value(b, i, info)?;
                skip_ws_info(b, i, info);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b'}') => {
                        *i += 1;
                        return Ok(());
                    }
                    _ => bail!("expected ',' or '}}' in json object"),
                }
            }
        }
        Some(b'[') => {
            *i += 1;
            skip_ws_info(b, i, info);
            if b.get(*i) == Some(&b']') {
                *i += 1;
                return Ok(());
            }
            loop {
                scan_value(b, i, info)?;
                skip_ws_info(b, i, info);
                match b.get(*i) {
                    Some(b',') => *i += 1,
                    Some(b']') => {
                        *i += 1;
                        return Ok(());
                    }
                    _ => bail!("expected ',' or ']' in json array"),
                }
            }
        }
        Some(_) => scan_literal(b, i, info),
        None => bail!("unexpected end of json"),
    }
}

fn scan_literal(b: &[u8], i: &mut usize, info: &mut ScanInfo) -> Result<()> {
    let mut j = *i;
    let mut prev_digit = false;
    while j < b.len() {
        let c = b[j];
        if matches!(c, b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r') {
            break;
        }
        if prev_digit && (c == b'.' || c == b'e' || c == b'E') {
            info.floatish = true;
        }
        prev_digit = c.is_ascii_digit();
        j += 1;
    }
    if j == *i {
        bail!("unexpected byte in json value");
    }
    *i = j;
    Ok(())
}

/// 规范整数判定：只接受可被 i64 表示、且与 i64 十进制表示逐字节一致的数字 token。
fn parse_int_token(token: &[u8]) -> Option<i64> {
    if token.len() > 20 {
        return None;
    }
    match token {
        [b'0'] => Some(0),
        [b'1'..=b'9', ..] | [b'-', b'1'..=b'9', ..] => {
            std::str::from_utf8(token).ok()?.parse().ok()
        }
        _ => None,
    }
}
