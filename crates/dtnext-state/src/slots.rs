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

use anyhow::{bail, Result};
use serde_json::Value;

/// 对象里的一个值。
pub(crate) enum Val {
    /// 规范整数（可由 i64 无损表示且原文就是规范十进制）。
    Int(i64),
    /// 其它值的原始紧凑 JSON 字节（保序、保转义、零解析）。
    Raw(Vec<u8>),
    /// 嵌套对象（继续类型化）。
    Obj(Obj),
}

/// 有序键值对（键保留原始转义字节，保证编码逐字节一致）。
pub(crate) struct Entry {
    key: String,
    key_json: Vec<u8>,
    val: Val,
}

/// 一个 JSON 对象：插入序键表 + 名字索引。
pub(crate) struct Obj {
    entries: Vec<Entry>,
    index: HashMap<String, usize>,
}

impl Obj {
    pub(crate) fn empty() -> Self {
        Self {
            entries: Vec::new(),
            index: HashMap::new(),
        }
    }

    #[allow(dead_code)]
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
            let key: String = serde_json::from_slice(raw_key)?;
            let key_json = if raw_key.contains(&b'\\') {
                serde_json::to_vec(&key)?
            } else {
                raw_key.to_vec()
            };
            skip_ws(b, i);
            if b.get(*i) != Some(&b':') {
                bail!("expected ':' after json key");
            }
            *i += 1;
            skip_ws(b, i);
            let val = Self::parse_value_at(b, i)?;
            obj.push(key, key_json, val);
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
            Some(b'{') => Ok(Val::Obj(Self::parse_object_at(b, i)?)),
            Some(b'"') => {
                let start = *i;
                scan_string_end(b, i)?;
                Ok(Val::Raw(b[start..*i].to_vec()))
            }
            Some(b'[') => {
                let start = *i;
                let mut info = ScanInfo::default();
                scan_value(b, i, &mut info)?;
                Ok(Val::Raw(b[start..*i].to_vec()))
            }
            Some(_) => {
                let start = *i;
                let mut info = ScanInfo::default();
                scan_literal(b, i, &mut info)?;
                let token = &b[start..*i];
                match parse_int_token(token) {
                    Some(n) => Ok(Val::Int(n)),
                    None => Ok(Val::Raw(token.to_vec())),
                }
            }
            None => bail!("unexpected end of json"),
        }
    }

    /// 替换（保持原位置）或追加一个键。
    fn push(&mut self, key: String, key_json: Vec<u8>, val: Val) {
        if let Some(&idx) = self.index.get(&key) {
            self.entries[idx].val = val;
            return;
        }
        self.index.insert(key.clone(), self.entries.len());
        self.entries.push(Entry { key, key_json, val });
    }

    /// 对象键名（插入序）。
    pub(crate) fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|entry| entry.key.as_str())
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Val> {
        self.index.get(key).map(|&idx| &self.entries[idx].val)
    }

    pub(crate) fn get_mut(&mut self, key: &str) -> Option<&mut Val> {
        match self.index.get(key) {
            Some(&idx) => Some(&mut self.entries[idx].val),
            None => None,
        }
    }

    /// 设置键值（已存在则保持位置，否则追加）。
    pub(crate) fn set(&mut self, key: &str, val: Val) {
        if let Some(&idx) = self.index.get(key) {
            self.entries[idx].val = val;
            return;
        }
        let key_json = encode_key_json(key);
        self.index.insert(key.to_string(), self.entries.len());
        self.entries.push(Entry {
            key: key.to_string(),
            key_json,
            val,
        });
    }

    /// 编码为紧凑 JSON 对象字节。
    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        out.push(b'{');
        for (n, entry) in self.entries.iter().enumerate() {
            if n > 0 {
                out.push(b',');
            }
            out.extend_from_slice(&entry.key_json);
            out.push(b':');
            entry.val.encode(out);
        }
        out.push(b'}');
    }

    pub(crate) fn to_value(&self) -> Value {
        let mut map = serde_json::Map::new();
        for entry in &self.entries {
            map.insert(entry.key.clone(), entry.val.to_value());
        }
        Value::Object(map)
    }

    #[allow(dead_code)]
    pub(crate) fn get_i64(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(Val::as_i64)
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
            Val::Raw(bytes) => out.extend_from_slice(bytes),
            Val::Obj(obj) => obj.encode(out),
        }
    }

    pub(crate) fn as_i64(&self) -> Option<i64> {
        match self {
            Val::Int(n) => Some(*n),
            Val::Raw(bytes) => parse_int_token(bytes),
            Val::Obj(_) => None,
        }
    }

    pub(crate) fn to_value(&self) -> Value {
        match self {
            Val::Int(n) => Value::from(*n),
            Val::Raw(bytes) => serde_json::from_slice(bytes).unwrap_or(Value::Null),
            Val::Obj(obj) => obj.to_value(),
        }
    }

    pub(crate) fn from_json(value: &Value) -> Val {
        match value {
            Value::Number(number) => match number.as_i64() {
                Some(n) if Value::from(n) == *value => Val::Int(n),
                _ => Val::Raw(serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec())),
            },
            _ => Val::Raw(serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec())),
        }
    }

    /// 两个值编码后字节相同即视为相等（同值写入不标脏的判定）。
    pub(crate) fn encoded_eq(&self, other: &Val) -> bool {
        let mut a = Vec::new();
        let mut b = Vec::new();
        self.encode(&mut a);
        other.encode(&mut b);
        a == b
    }
}

impl Obj {
    /// 沿路径取当前值的克隆（路径不存在返回 None）。
    pub(crate) fn value_at(&self, segments: &[&str]) -> Option<Value> {
        let (head, rest) = segments.split_first()?;
        let mut cur = self.get(head)?;
        for seg in rest {
            match cur {
                Val::Obj(obj) => cur = obj.get(seg)?,
                _ => return None,
            }
        }
        Some(cur.to_value())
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

    /// 设置嵌套路径（中间缺失的键按空对象补齐）；返回是否真的改变。
    pub(crate) fn set_at(&mut self, segments: &[&str], val: Val) -> Result<bool> {
        let Some((head, rest)) = segments.split_first() else {
            bail!("empty state path");
        };
        if rest.is_empty() {
            if let Some(old) = self.get(head) {
                if old.encoded_eq(&val) {
                    return Ok(false);
                }
            }
            self.set(head, val);
            return Ok(true);
        }
        if self.get(head).is_none() {
            self.set(head, Val::Obj(Obj::empty()));
        }
        match self.get_mut(head) {
            Some(Val::Obj(inner)) => inner.set_at(rest, val),
            _ => bail!("state path {segments:?} hits a non-object"),
        }
    }
}

/// delta 的投影树：路径前缀合并，叶子是当前值的编码字节。
#[derive(Default)]
pub(crate) struct DeltaNode {
    entries: Vec<(String, DeltaNode)>,
    leaf: Option<Vec<u8>>,
}

impl DeltaNode {
    pub(crate) fn insert(&mut self, segments: &[String], value: Vec<u8>) {
        let Some((head, rest)) = segments.split_first() else {
            self.leaf = Some(value);
            return;
        };
        let idx = match self.entries.iter().position(|(key, _)| key == head) {
            Some(idx) => idx,
            None => {
                self.entries.push((head.clone(), DeltaNode::default()));
                self.entries.len() - 1
            }
        };
        self.entries[idx].1.insert(rest, value);
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        out.push(b'{');
        for (n, (key, node)) in self.entries.iter().enumerate() {
            if n > 0 {
                out.push(b',');
            }
            out.extend_from_slice(&encode_key_json(key));
            out.push(b':');
            match &node.leaf {
                Some(bytes) => out.extend_from_slice(bytes),
                None => node.encode(out),
            }
        }
        out.push(b'}');
    }
}

/// 写 i64（无 fmt 分配）。
pub(crate) fn write_i64(out: &mut Vec<u8>, n: i64) {
    if n == 0 {
        out.push(b'0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    let mut v = n.unsigned_abs();
    while v > 0 {
        i -= 1;
        buf[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    if n < 0 {
        out.push(b'-');
    }
    out.extend_from_slice(&buf[i..]);
}

/// 键的 JSON 编码（简单键直接加引号，含转义字符时才走 serde）。
pub(crate) fn encode_key_json(key: &str) -> Vec<u8> {
    let simple = key.bytes().all(|b| b >= 0x20 && b != b'"' && b != b'\\');
    if simple {
        let mut out = Vec::with_capacity(key.len() + 2);
        out.push(b'"');
        out.extend_from_slice(key.as_bytes());
        out.push(b'"');
        out
    } else {
        serde_json::to_vec(key).unwrap_or_else(|_| b"\"\"".to_vec())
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
            let key: String = serde_json::from_slice(raw_key)?;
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
                let value: Value = serde_json::from_slice(&bytes[value_start..value_end])?;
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
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'"' => {
                *i = j + 1;
                return Ok(j + 1);
            }
            _ => j += 1,
        }
    }
    bail!("unterminated json string")
}

fn scan_string_info(b: &[u8], i: &mut usize, info: &mut ScanInfo) -> Result<()> {
    let start = *i;
    let end = scan_string_end(b, i)?;
    let token = &b[start..end];
    if token
        .windows(2)
        .any(|w| w[0] == b'\\' && (w[1] == b'u' || w[1] == b'/'))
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
    if token.is_empty() || token.len() > 20 {
        return None;
    }
    let text = std::str::from_utf8(token).ok()?;
    let n: i64 = text.parse().ok()?;
    if n.to_string().as_bytes() == token {
        Some(n)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn object_parse_preserves_raw_leaves_and_order() {
        let token = br#"{"b":"x","a":12,"c":[1,2],"d":{"e":-3,"f":null}}"#;
        let obj = Obj::parse_object(token).unwrap();
        let mut out = Vec::new();
        obj.encode(&mut out);
        assert_eq!(out, token);
        assert_eq!(obj.get_i64("a"), Some(12));
        assert_eq!(obj.len(), 4);
        assert!(matches!(obj.get("c"), Some(Val::Raw(_))));
        match obj.get("d") {
            Some(Val::Obj(inner)) => {
                assert_eq!(inner.get_i64("e"), Some(-3));
                assert!(matches!(inner.get("f"), Some(Val::Raw(_))));
            }
            _ => panic!("d should be a nested object"),
        }
    }

    #[test]
    fn set_keeps_position_and_appends_new_key() {
        let mut obj = Obj::parse_object(br#"{"a":1,"b":2}"#).unwrap();
        obj.set("a", Val::Int(9));
        obj.set("c", Val::Int(3));
        let mut out = Vec::new();
        obj.encode(&mut out);
        assert_eq!(out, br#"{"a":9,"b":2,"c":3}"#);
    }

    #[test]
    fn value_bytes_projects_nested_path() {
        let obj = Obj::parse_object(br#"{"x":{"y":{"z":7}},"s":"v"}"#).unwrap();
        let path = vec!["x".to_string(), "y".to_string(), "z".to_string()];
        assert_eq!(obj.value_bytes(&path).unwrap(), b"7");
        let path = vec!["s".to_string()];
        assert_eq!(obj.value_bytes(&path).unwrap(), b"\"v\"");
        assert!(obj
            .value_bytes(&["x".to_string(), "nope".to_string()])
            .is_none());
    }

    #[test]
    fn split_top_object_compacts_whitespace_and_floats() {
        let input = br#"{ "status" : { "level" : 1 } , "x" : [1.5, 2] }"#;
        let parts = split_top_object(input).unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0].key, "status");
        match &parts[0].data {
            SplitData::Owned(bytes) => assert_eq!(bytes, br#"{"level":1}"#),
            SplitData::Slice(_) => panic!("partition with whitespace must be normalized"),
        }
        match &parts[1].data {
            SplitData::Owned(bytes) => assert_eq!(bytes, br#"[1.5,2]"#),
            SplitData::Slice(_) => panic!("float array must be normalized"),
        }
    }

    #[test]
    fn split_top_object_slices_compact_input() {
        let input = br#"{"a":{"b":true},"c":null}"#;
        let parts = split_top_object(input).unwrap();
        assert_eq!(parts.len(), 2);
        match &parts[0].data {
            SplitData::Slice(range) => assert_eq!(&input[range.clone()], br#"{"b":true}"#),
            SplitData::Owned(_) => panic!("compact object should be sliced"),
        }
        match &parts[1].data {
            SplitData::Slice(range) => assert_eq!(&input[range.clone()], b"null"),
            SplitData::Owned(_) => panic!("compact literal should be sliced"),
        }
    }

    #[test]
    fn delta_node_merges_paths() {
        let mut node = DeltaNode::default();
        node.insert(&["inventory".to_string(), "1".to_string()], b"5".to_vec());
        node.insert(&["inventory".to_string(), "2".to_string()], b"6".to_vec());
        node.insert(
            &[
                "consumable".to_string(),
                "9".to_string(),
                "".to_string(),
                "count".to_string(),
            ],
            b"1".to_vec(),
        );
        let mut out = Vec::new();
        node.encode(&mut out);
        assert_eq!(
            out,
            br#"{"inventory":{"1":5,"2":6},"consumable":{"9":{"":{"count":1}}}}"#
        );
    }

    #[test]
    fn write_i64_matches_std() {
        for n in [0i64, 1, -1, 42, -42, i64::MAX, i64::MIN, 1_700_000_000] {
            let mut out = Vec::new();
            write_i64(&mut out, n);
            assert_eq!(std::str::from_utf8(&out).unwrap(), n.to_string());
        }
    }
}
