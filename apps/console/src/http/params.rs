use super::protocol::ApiError;
use std::borrow::Cow;
use std::str::FromStr;

pub(super) struct Query<'a>(Vec<(Cow<'a, str>, Cow<'a, str>)>);

impl<'a> Query<'a> {
    pub(super) fn new(raw: &'a str) -> Self {
        let fields = raw
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                (decode(name, true), decode(value, true))
            })
            .collect();
        Self(fields)
    }

    // 重复参数沿用首次出现的值。
    pub(super) fn get(&self, key: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_ref())
    }

    pub(super) fn nonblank(&self, key: &str) -> Option<&str> {
        self.get(key).filter(|value| !value.trim().is_empty())
    }

    pub(super) fn parse<T: FromStr>(
        &self,
        key: &str,
        message: &str,
    ) -> Result<Option<T>, ApiError> {
        self.get(key)
            .map(|s| s.parse().map_err(|_| ApiError::invalid_param(message)))
            .transpose()
    }

    pub(super) fn number<T: FromStr>(
        &self,
        key: &str,
        message: &str,
    ) -> Result<Option<T>, ApiError> {
        self.nonblank(key)
            .map(|s| {
                s.trim()
                    .parse()
                    .map_err(|_| ApiError::invalid_param(message))
            })
            .transpose()
    }
}

pub(super) fn path_segments(path: &str) -> Vec<Cow<'_, str>> {
    // 分段先于解码，路径中的 + 是字面字符，%2F 仍属于当前段。
    path.split('/')
        .filter(|part| !part.is_empty())
        .map(|part| decode(part, false))
        .collect()
}

fn decode(input: &str, plus_as_space: bool) -> Cow<'_, str> {
    let bytes = input.as_bytes();
    if !bytes.contains(&b'%') && !(plus_as_space && bytes.contains(&b'+')) {
        return Cow::Borrowed(input);
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        if let (b'%', [hi, lo, remaining @ ..]) = (byte, tail) {
            if let (Some(hi), Some(lo)) = ((*hi as char).to_digit(16), (*lo as char).to_digit(16)) {
                out.push((hi * 16 + lo) as u8);
                rest = remaining;
                continue;
            }
        }
        out.push(if plus_as_space && byte == b'+' {
            b' '
        } else {
            byte
        });
    }
    Cow::Owned(
        String::from_utf8(out)
            .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned()),
    )
}
