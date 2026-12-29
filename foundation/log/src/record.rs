use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

pub const REDACTED: &str = "[REDACTED]";
const FIELD_LIMIT: usize = 8192;

#[derive(Debug, Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "UPPERCASE")]
pub enum Level {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl std::fmt::Display for Level {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Error => "ERROR",
            Self::Warn => "WARN",
            Self::Info => "INFO",
            Self::Debug => "DEBUG",
            Self::Trace => "TRACE",
        })
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Span {
    pub name: String,
    pub fields: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Record {
    pub timestamp: String,
    pub level: Level,
    pub component: String,
    pub target: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
}

pub(crate) fn sensitive_key(key: &str) -> bool {
    if ["密码", "密钥", "令牌", "验证码"].iter().any(|word| key.contains(word)) { return true; }
    let key: String = key.chars().filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase).collect();
    ["token", "secret", "password", "passwd", "credential", "authorization",
     "cookie", "sessionkey", "sessionid", "accesskey", "privatekey", "sdkcred",
     "captcha", "smscode", "phone", "email", "deviceid", "openid", "signature",
     "requestbody", "responsebody", "rawbody", "headers", "密码", "密钥", "令牌", "验证码"]
        .iter().any(|word| key.contains(word))
        || matches!(key.as_str(), "body" | "jwt" | "sign" | "session")
}

fn sensitive_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("bearer ") || lower.contains("basic ")
        || (lower.contains("-----begin") && lower.contains("private key"))
    {
        return true;
    }
    let bytes = lower.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor].is_ascii_alphabetic() || bytes[cursor] == b'_' {
            let start = cursor;
            while cursor < bytes.len() && (bytes[cursor].is_ascii_alphanumeric() || bytes[cursor] == b'_' || bytes[cursor] == b'-') { cursor += 1; }
            let key = &lower[start..cursor];
            let mut next = cursor;
            while next < bytes.len() && (bytes[next].is_ascii_whitespace() || bytes[next] == b'"' || bytes[next] == 39) { next += 1; }
            if sensitive_key(key) && next < bytes.len() && matches!(bytes[next], b'=' | b':') { return true; }
        } else { cursor += 1; }
    }
    for part in lower.split(|c: char| c.is_whitespace() || "&?;,{}".contains(c)) {
        if let Some((key, _)) = part.split_once(['=', ':']) {
            if sensitive_key(key) {
                return true;
            }
        }
        // JWT-shaped values and URL user-info are never useful diagnostics.
        let parts: Vec<_> = part.trim_matches(['"', '\'', '(', ')', '[', ']']).split('.').collect();
        if parts.len() == 3 && parts[0].starts_with("eyj")
            && parts.iter().all(|p| p.len() >= 8 && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'))
        {
            return true;
        }
    }
    lower.split("://").skip(1).any(|part| part.split_once('/').map_or(part, |(host, _)| host).contains('@'))
}

/// Strip terminal control sequences, including OSC hyperlinks, rather than
/// leaking their parameters into a file or rendering control codes in the GUI.
pub fn strip_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(FIELD_LIMIT));
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        let csi = ch == '\u{9b}' || (ch == '\u{1b}' && chars.next_if_eq(&'[').is_some());
        if csi {
            while let Some(c) = chars.next() {
                if ('\x40'..='\x7e').contains(&c) { break; }
            }
        } else if ch == '\u{1b}' && chars.next_if_eq(&']').is_some() {
            while let Some(c) = chars.next() {
                if c == '\u{7}' || (c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) { break; }
            }
        } else if ch == '\n' {
            out.push_str("\\n");
        } else if ch == '\r' {
            out.push_str("\\r");
        } else if ch == '\t' {
            out.push(' ');
        } else if !ch.is_control() {
            out.push(ch);
        }
    }
    out
}

pub fn sanitize(text: &str) -> String {
    let clean = strip_controls(text);
    if sensitive_text(&clean) {
        REDACTED.into()
    } else {
        let mut value: String = clean.chars().take(FIELD_LIMIT).collect();
        if clean.chars().count() > FIELD_LIMIT { value.push_str("…[truncated]"); }
        value
    }
}

pub(crate) fn safe_value(key: &str, value: Value) -> Value {
    if sensitive_key(key) {
        return Value::String(REDACTED.into());
    }
    match value {
        Value::String(s) => Value::String(sanitize(&s)),
        Value::Object(map) => Value::Object(map.into_iter().map(|(k, v)| {
            let v = safe_value(&k, v);
            (sanitize(&k), v)
        }).collect()),
        Value::Array(values) => Value::Array(values.into_iter().take(128).map(|v| safe_value("", v)).collect()),
        other => other,
    }
}

impl Record {
    #[cfg(feature = "runtime")]
    pub(crate) fn encode(mut self, format: crate::Format) -> io::Result<String> {
        let render = |record: &Record| match format {
            crate::Format::Text => Ok(record.text()),
            crate::Format::Json => serde_json::to_string(record).map_err(io::Error::other),
        };
        let line = render(&self)?;
        if line.len() <= 32 * 1024 || (self.fields.is_empty() && self.spans.is_empty()) {
            return Ok(line);
        }
        self.fields.clear();
        self.fields.insert("truncated".into(), Value::Bool(true));
        self.spans.clear();
        render(&self)
    }

    pub fn text(&self) -> String {
        let mut line = format!("{} {} {} {}: {}", self.timestamp, self.level,
            self.component, self.target, self.message);
        for span in &self.spans {
            line.push_str(" span=");
            line.push_str(&span.name);
            for (key, value) in &span.fields {
                line.push_str(&format!(" {key}={value}"));
            }
        }
        for (key, value) in &self.fields {
            line.push_str(&format!(" {key}={value}"));
        }
        line
    }

    fn sanitize(&mut self) {
        self.timestamp = sanitize(&self.timestamp);
        self.component = sanitize(&self.component);
        self.target = sanitize(&self.target);
        self.message = sanitize(&self.message);
        sanitize_fields(&mut self.fields);
        for span in &mut self.spans {
            span.name = sanitize(&span.name);
            sanitize_fields(&mut span.fields);
        }
    }
}

fn sanitize_fields(fields: &mut BTreeMap<String, Value>) {
    *fields = std::mem::take(fields).into_iter()
        .map(|(key, value)| (sanitize(&key), safe_value(&key, value)))
        .collect();
}

pub fn level(line: &str) -> Option<Level> {
    let line = line.trim_start_matches('\u{feff}');
    if let Ok(record) = serde_json::from_slice::<Record>(line.as_bytes()) {
        return Some(record.level);
    }
    let clean = strip_controls(line);
    if let Some(level) = text_level(&clean) {
        return Some(level);
    }
    let lower = clean.to_ascii_lowercase();
    let code = lower.split(" · ").skip(1).find_map(|part| {
        part.split_whitespace().next()?.parse::<u16>().ok().filter(|n| (100..600).contains(n))
    });
    if code.is_some_and(|n| n >= 500)
        || ["exception", "logerror", "failed", "panic", "crash", "mismatch", "invalid", "missing", "错误", "失败"]
            .iter().any(|word| lower.contains(word)) || lower.starts_with("error")
    {
        Some(Level::Error)
    } else if code.is_some_and(|n| n >= 400)
        || ["warning", "timeout", "skipped", "警告", "超时"].iter().any(|word| lower.contains(word))
    {
        Some(Level::Warn)
    } else {
        None
    }
}

fn text_level(clean: &str) -> Option<Level> {
    clean.split_whitespace().take(4).find_map(|token| {
        match token.trim_matches(['[', ']', ':']) {
            "ERROR" | "FATAL" => Some(Level::Error),
            "WARN" | "WARNING" => Some(Level::Warn),
            "INFO" => Some(Level::Info),
            "DEBUG" => Some(Level::Debug),
            "TRACE" => Some(Level::Trace),
            _ => None,
        }
    })
}

/// Bounded read, newest first. The partial first line is discarded.
pub fn tail(path: &Path, byte_limit: usize, line_limit: usize, char_limit: usize) -> io::Result<Vec<String>> {
    let limit = byte_limit.clamp(1, 1024 * 1024) as u64;
    let mut file = File::open(path)?;
    let start = file.metadata()?.len().saturating_sub(limit);
    // Include one look-behind byte: the window may already start on a full line.
    let offset = start.saturating_sub(1);
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(limit + (start - offset)).read_to_end(&mut bytes)?;
    if start > 0 {
        let complete = bytes.iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| i + 1);
        bytes.drain(..complete);
    }
    Ok(String::from_utf8_lossy(&bytes).lines().rev()
        .map(|line| line.trim_start_matches('\u{feff}'))
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let clean = if let Ok(mut record) = serde_json::from_slice::<Record>(line.as_bytes()) {
                record.sanitize();
                record.text()
            } else {
                let text = sanitize(line);
                if text == REDACTED {
                    // Keep only the declared severity, never a prefix from the original line.
                    text_level(&strip_controls(line)).map_or(text, |level| format!("{level} {REDACTED}"))
                } else {
                    text
                }
            };
            clean.chars().take(char_limit.min(FIELD_LIMIT)).collect::<String>()
        })
        .filter(|line| !line.trim().is_empty())
        .take(line_limit.min(10000)).collect())
}
