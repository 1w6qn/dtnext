use super::scan::parse_int_token;
use super::*;

impl Val {
    pub(crate) fn as_object(&self) -> Option<&Arc<Obj>> {
        match self {
            Self::Obj(obj) => Some(obj),
            _ => None,
        }
    }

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

    pub(crate) fn from_f64(value: f64) -> Result<Val> {
        anyhow::ensure!(value.is_finite(), "non-finite player state value: {value}");
        Ok(Val::Float(value))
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

    pub(crate) fn from_json(value: &Value) -> Result<Val> {
        if let Value::Number(number) = value {
            if let Some(n) = number.as_i64() {
                return Ok(Val::Int(n));
            }
            if number.is_f64() {
                return Ok(Val::Float(number.as_f64().expect("f64 number")));
            }
        }
        if let Value::Object(map) = value {
            return Ok(Val::Obj(Arc::new(Obj::from_json_map(map)?)));
        }
        Ok(Val::Raw(serde_json::to_vec(value)?.into()))
    }

    /// 浮点结算可沿用数值相等的整数，显式整数写入须供 get_i64 读取。
    pub(crate) fn matches_write(&self, other: &Val) -> bool {
        if let (Val::Int(a), Val::Float(b)) = (self, other) {
            return b.fract() == 0.0 && i128::from(*a) == *b as i128;
        }
        self.same_ordered_value(other)
    }

    // 已加载的浮点数保留 JSON 字节，规则新写入的浮点数以 f64 保存。
    pub(super) fn same_ordered_value(&self, other: &Val) -> bool {
        match (self, other) {
            (Val::Int(a), Val::Int(b)) => a == b,
            (Val::Raw(a), Val::Raw(b)) => Arc::ptr_eq(a, b) || a == b,
            (Val::Float(a), Val::Float(b)) => a.to_bits() == b.to_bits(),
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
            (Val::Obj(a), Val::Obj(b)) => Arc::ptr_eq(a, b) || a.same_ordered_values(b),
            _ => false,
        }
    }
}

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
