use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TimelineSource {
    Endpoint,
    Command,
    Control,
    Period,
    System,
}

impl TimelineSource {
    pub const OPTIONS: [(Self, &'static str); 5] = [
        (Self::Endpoint, "契约请求"),
        (Self::Command, "分片指令"),
        (Self::Control, "管理操作"),
        (Self::Period, "周期结算"),
        (Self::System, "后台写入"),
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Endpoint => "endpoint",
            Self::Command => "command",
            Self::Control => "control",
            Self::Period => "period",
            Self::System => "system",
        }
    }
}

impl FromStr for TimelineSource {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, String> {
        Self::OPTIONS
            .into_iter()
            .map(|(source, _)| source)
            .find(|source| source.as_str() == value)
            .ok_or_else(|| {
                let names = Self::OPTIONS.map(|(source, _)| source.as_str());
                format!("source 必须为 {}", names.join("、"))
            })
    }
}

#[derive(Clone, Debug)]
pub struct Path(Vec<String>);

impl Path {
    pub fn partition(key: String) -> Result<Self, &'static str> {
        if key.is_empty() {
            return Err("历史路径缺少分区名");
        }
        Ok(Self(vec![key]))
    }
}

impl FromStr for Path {
    type Err = &'static str;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let path = raw
            .strip_prefix('/')
            .filter(|path| !path.is_empty() && !path.starts_with('/'))
            .ok_or("path 必须是包含分区名的绝对 JSON Pointer，如 /status/gold")?;
        let mut segments = Vec::new();
        for segment in path.split('/') {
            let mut decoded = String::with_capacity(segment.len());
            let mut chars = segment.chars();
            while let Some(ch) = chars.next() {
                decoded.push(match ch {
                    '~' => match chars.next() {
                        Some('0') => '~',
                        Some('1') => '/',
                        _ => return Err("JSON Pointer 中 ~ 只能用作 ~0 或 ~1 转义"),
                    },
                    _ => ch,
                });
            }
            segments.push(decoded);
        }
        Ok(Self(segments))
    }
}

impl std::ops::Deref for Path {
    type Target = [String];

    fn deref(&self) -> &[String] {
        &self.0
    }
}

pub fn pointer(segments: &[String]) -> String {
    let mut path = String::new();
    for key in segments {
        path.push('/');
        for ch in key.chars() {
            match ch {
                '~' => path.push_str("~0"),
                '/' => path.push_str("~1"),
                _ => path.push(ch),
            }
        }
    }
    path
}

impl fmt::Display for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&pointer(self))
    }
}

pub enum TimelineQuery {
    List {
        item_id: Option<String>,
        operation: Option<String>,
        path: Option<Path>,
        source: Option<TimelineSource>,
    },
    Event(u64),
    Diff {
        from: u64,
        to: u64,
        path: Option<Path>,
    },
    At {
        seq: u64,
        path: Path,
    },
}

impl TimelineQuery {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::At { path, .. } => Some(path),
            Self::List { path, .. } | Self::Diff { path, .. } => path.as_ref(),
            Self::Event(_) => None,
        }
    }
}

pub type TimelineResult = Result<Option<Value>, String>;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub seq: String,
    pub ts: i64,
    pub operation: String,
    pub op: u16,
    pub endpoint: Option<String>,
    pub source: Option<TimelineSource>,
    pub command: Option<String>,
    pub origin: Option<String>,
    #[serde(default)]
    pub auxiliary: usize,
    pub durability: String,
    pub partitions: Vec<String>,
    pub omitted: Vec<String>,
    pub change_count: usize,
    pub snapshot: bool,
    pub stage_id: Option<String>,
    pub phase: Option<Phase>,
    pub rewards_truncated: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Change {
    pub path: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub before: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub after: Option<Value>,
}

// 字段不存在代表增删，显式 null 仍是可还原的值。
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Serialize, Deserialize)]
pub struct Reward {
    pub source: String,
    pub id: String,
    pub count: i64,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Start,
    Finish,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Battle {
    pub phase: Phase,
    pub stage_id: Option<String>,
    pub facts: Value,
}

#[derive(Serialize, Deserialize)]
pub struct Record {
    pub event: Summary,
    pub changes: Vec<Change>,
    pub writers: BTreeMap<String, String>,
    pub rules: Vec<String>,
    pub rewards: Vec<Reward>,
    pub battle: Option<Battle>,
}
