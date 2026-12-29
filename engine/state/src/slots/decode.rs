use super::scan::{parse_int_token, scan_string, scan_value, ScanInfo, skip_ws};
use super::*;

impl Obj {
    pub(crate) fn parse_object(token: &[u8]) -> Result<Self> {
        let mut i = 0;
        let mut keys = ParsedKeys {
            entries: HashMap::new(),
            enabled: token.len() >= 4096,
        };
        let obj = Self::parse_object_at(token, &mut i, &mut keys)?;
        skip_ws(token, &mut i);
        if i != token.len() {
            bail!("trailing bytes after json object");
        }
        Ok(obj)
    }

    fn parse_object_at<'a>(b: &'a [u8], i: &mut usize, keys: &mut ParsedKeys<'a>) -> Result<Self> {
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
            let raw_key = scan_string(b, i)?;
            let escaped = raw_key.contains(&b'\\');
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
            let (key, head) = keys.get(raw_key, escaped, prefix)?;
            let val = Self::parse_value_at(b, i, keys)?;
            // 解析时索引尚未共享，一次查找同时处理重复键和新键。
            let idx = if let Some(index) = &mut obj.index {
                *Arc::make_mut(index).entry(Arc::clone(&key)).or_insert(obj.entries.len())
            } else {
                obj.position(&key).unwrap_or(obj.len())
            };
            if idx < obj.len() {
                obj.entries[idx].val = val;
            } else {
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

    fn parse_value_at<'a>(b: &'a [u8], i: &mut usize, keys: &mut ParsedKeys<'a>) -> Result<Val> {
        match b.get(*i) {
            Some(b'{') => return Ok(Val::Obj(Arc::new(Self::parse_object_at(b, i, keys)?))),
            Some(b'"') => return Ok(Val::Raw(Arc::from(scan_string(b, i)?))),
            _ => {}
        }
        let start = *i;
        scan_value(b, i, &mut ScanInfo::default())?;
        let token = &b[start..*i];
        Ok(match parse_int_token(token) {
            Some(n) => Val::Int(n),
            None => Val::Raw(Arc::from(token)),
        })
    }
}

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
            let raw_key = scan_string(bytes, &mut i)?;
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
