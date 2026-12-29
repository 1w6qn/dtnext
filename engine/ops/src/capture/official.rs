//! Narrow, shared projection for explicitly authorized official-client observations.
//! No credentials, URL parameters, raw body, raw TCP bytes, user IDs, private text or endpoints cross this boundary.
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const CAPABILITY: u32 = 1;
pub const MAX_BODY_BYTES: usize = 16 * 1024;
pub const MAX_RECORDS: usize = 10_000;
pub const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;
const MAX_TIME: u64 = 253_402_300_799_999;

macro_rules! labels {
    ($name:ident { $($v:ident => $label:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
        #[serde(rename_all = "camelCase")]
        pub enum $name { $($v),+ }
        impl $name {
            pub const fn label(self) -> &'static str {
                match self { $(Self::$v => $label),+ }
            }
        }
    };
    (parse $vis:vis $name:ident { $($v:ident => $label:literal),+ $(,)? }) => {
        labels!($name { $($v => $label),+ });
        impl $name {
            $vis fn parse(s: &str) -> Option<Self> {
                match s { $($label => Some(Self::$v),)+ _ => None }
            }
        }
    }
}
labels!(Source { LiveOfficial => "官服客户端（已验证）", Imported => "手选日志（来源声明）" });
labels!(Protocol { Http => "HTTP", Tcp => "TCP", Sdk => "SDK HTTP" });
labels!(State { Pending => "等待响应", Complete => "完成", Error => "错误", Timeout => "超时", Stopped => "已停止", Observed => "应用层帧" });
labels!(parse pub Method { Get => "GET", Post => "POST", Head => "HEAD", Put => "PUT", Delete => "DELETE" });
labels!(parse Serializer { Server => "ServerNetMsgSerializer", LongService => "LongServiceNetMsgSerializer" });
labels!(Direction { Send => "发送", Receive => "接收" });
labels!(Availability { NotCaptured => "未采集", MetadataOnly => "仅元数据", Projected => "安全业务字段", TooLarge => "超过上限", Undecodable => "无法安全解码" });
labels!(parse Route {
    BattleStart => "/quest/battleStart", BattleFinish => "/quest/battleFinish",
    GachaSingle => "/gacha/advancedGacha", GachaTen => "/gacha/tenAdvancedGacha",
    AutoChess => "/activity/autochessSeason/syncInfo", AutoChessPermanent => "/autoChessPerm/syncInfo",
    ServerTime => "/general/v1/server_time",
    Version => "/config/prod/official/Windows/version",
    RemoteConfig => "/config/prod/official/remote_config",
    Announcement => "/config/prod/announce_meta/Windows/announcement.meta.json",
    ChannelCategories => "/sub-server/communication-channel/api/categories",
    ChannelEmojis => "/sub-server/communication-channel/api/emojis",
    ChannelPosts => "/sub-server/communication-channel/api/posts"
});
impl Route {
    fn origin(self) -> (&'static str, Protocol) {
        match self {
            Self::BattleStart | Self::BattleFinish | Self::GachaSingle | Self::GachaTen
            | Self::AutoChess | Self::AutoChessPermanent | Self::ServerTime => {
                ("ak-gs-gf.hypergryph.com", Protocol::Http)
            }
            Self::Version | Self::RemoteConfig | Self::Announcement => {
                ("ak-conf.hypergryph.com", Protocol::Sdk)
            }
            Self::ChannelCategories | Self::ChannelEmojis | Self::ChannelPosts => {
                ("ak-webview.hypergryph.com", Protocol::Sdk)
            }
        }
    }
    pub fn protocol(self) -> Protocol {
        self.origin().1
    }
    pub fn method_allowed(self, method: Method) -> bool {
        let expected = if self.protocol() == Protocol::Sdk || self == Self::ServerTime {
            Method::Get
        } else {
            Method::Post
        };
        method == expected
    }
    pub fn body_allowed(self) -> bool {
        matches!(
            self,
            Self::BattleStart
                | Self::BattleFinish
                | Self::GachaSingle
                | Self::GachaTen
                | Self::ServerTime
                | Self::Version
        )
    }
}
/// Only fixed, previously established official game/public SDK origins and fixed safe routes.
pub fn classify(url: &str, method: Method) -> Option<Route> {
    if !url.is_ascii()
        || url.len() > 8192
        || url.bytes().any(|b| b.is_ascii_control())
        || url.contains('#')
    {
        return None;
    }
    let u = url.strip_prefix("https://")?;
    let (host, tail) = u.split_at(u.find('/')?);
    let path = tail.split_once('?').map_or(tail, |(p, _)| p);
    let route = Route::parse(path)?;
    (host == route.origin().0 && route.method_allowed(method)).then_some(route)
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "field", content = "value", rename_all = "camelCase")]
pub enum Field {
    // Only fixed semantic fields. Do not retain arbitrary numbers under unknown names.
    Result(i64),
    Status(i64),
    Count(i64),
    UseTicket(i64),
    NewOperator(bool),
    ServerTime(i64),
    ClientVersion(String),
    ResourceVersion(String),
    ReadyType(u8),
    Frozen(bool),
    Slot(u8),
    EmptyCommand(bool),
}
impl Field {
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Result(_) => "result",
            Self::Status(_) => "status",
            Self::Count(_) => "count",
            Self::UseTicket(_) => "useTkt",
            Self::NewOperator(_) => "isNew",
            Self::ServerTime(_) => "serverTime",
            Self::ClientVersion(_) => "clientVersion",
            Self::ResourceVersion(_) => "resVersion",
            Self::ReadyType(_) => "readyType",
            Self::Frozen(_) => "isFrozen",
            Self::Slot(_) => "slotId",
            Self::EmptyCommand(_) => "emptyCommand",
        }
    }
    fn allowed(&self, route: Route, request: bool) -> bool {
        match (self, request) {
            (Self::Result(n) | Self::Status(n), false) => {
                route.body_allowed() && (-1..=9999).contains(n)
            }
            (Self::Count(n), true) => {
                matches!(route, Route::GachaSingle | Route::GachaTen) && (1..=100).contains(n)
            }
            (Self::UseTicket(n), true) => {
                matches!(route, Route::GachaSingle | Route::GachaTen) && (0..=9).contains(n)
            }
            (Self::NewOperator(_), false) => matches!(route, Route::GachaSingle | Route::GachaTen),
            (Self::ServerTime(n), false) => {
                route == Route::ServerTime && (0..=253_402_300_799).contains(n)
            }
            (Self::ClientVersion(v), false) => {
                route == Route::Version && digits_shape(v, '.', &[1..=3, 1..=3, 1..=5])
            }
            (Self::ResourceVersion(v), false) => {
                route == Route::Version
                    && digits_shape(v, '-', &[2..=2, 2..=2, 2..=2, 2..=2, 2..=2, 2..=2, 8..=8])
            }
            _ => false,
        }
    }
}
fn digits_shape(s: &str, separator: char, lengths: &[std::ops::RangeInclusive<usize>]) -> bool {
    let mut parts = s.split(separator);
    lengths.iter().all(|len| {
        parts
            .next()
            .is_some_and(|p| len.contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()))
    }) && parts.next().is_none()
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Payload {
    pub bytes: Option<u64>,
    pub availability: Availability,
    pub fields: Vec<Field>,
}
impl Default for Payload {
    fn default() -> Self {
        Self {
            bytes: None,
            availability: Availability::NotCaptured,
            fields: vec![],
        }
    }
}
impl Payload {
    pub fn metadata(bytes: Option<u64>) -> Self {
        Self {
            bytes,
            availability: Availability::MetadataOnly,
            fields: vec![],
        }
    }

    fn project_fields(&mut self, route: Route, request: bool) {
        self.fields.retain(|field| field.allowed(route, request));
        self.fields.truncate(16);
        self.availability = if self.fields.is_empty() {
            Availability::MetadataOnly
        } else {
            Availability::Projected
        };
    }
}

pub fn project_payload(
    route: Route,
    request: bool,
    raw: Option<&str>,
    bytes: Option<u64>,
    truncated: bool,
) -> Payload {
    if !route.body_allowed() {
        return Payload::metadata(bytes);
    }
    let mut p = Payload { bytes, ..Payload::default() };
    if truncated
        || bytes.is_some_and(|n| n > MAX_BODY_BYTES as u64)
        || raw.is_some_and(|s| s.len() > MAX_BODY_BYTES)
    {
        p.availability = Availability::TooLarge;
        return p;
    }
    let Some(raw) = raw else { return p };
    let Ok(body @ Value::Object(_)) = serde_json::from_str(raw) else {
        p.availability = Availability::Undecodable;
        return p;
    };
    let fields = &mut p.fields;
    if request {
        fields.extend(body["count"].as_i64().map(Field::Count));
        fields.extend(body["useTkt"].as_i64().map(Field::UseTicket));
    } else {
        fields.extend(body["result"].as_i64().map(Field::Result));
        fields.extend(body["status"].as_i64().map(Field::Status));
        fields.extend(body["serverTime"].as_i64().map(Field::ServerTime));
        if route == Route::Version {
            fields.extend(body["clientVersion"].as_str().map(|v| Field::ClientVersion(v.to_owned())));
            fields.extend(body["resVersion"].as_str().map(|v| Field::ResourceVersion(v.to_owned())));
        }
        let is_new = body["charGet"]["isNew"].as_bool().or_else(|| body["isNew"].as_bool());
        fields.extend(is_new.map(Field::NewOperator));
    }
    p.project_fields(route, request);
    p
}
labels!(TcpContext { AutoChessIrrp => "卫戍协议 IRRP（导入日志标注）" });
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TcpMeta {
    pub serializer: Serializer,
    /// An explicit log annotation, not inferred from a generic serializer or message number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<TcpContext>,
    pub direction: Direction,
    pub main: u32,
    pub sub: Option<u64>,
    pub bytes: u64,
    pub decoded: bool,
}
impl TcpMeta {
    pub fn checked(mut self) -> Option<Self> {
        // Known join and authentication-bearing message classes must not be exposed.
        if matches!(self.main, 0 | 5 | 6) {
            return None;
        }
        // A long-service sub-ID can identify a session. Never retain it.
        self.sub = None;
        self.decoded = false;
        Some(self)
    }
    /// Narrow, fixed-width command projection from the existing AutoChess IRRP wire codec.
    /// Generic application messages are *not* identified as AutoChess by code alone.
    fn known_command(&self) -> bool {
        self.context == Some(TcpContext::AutoChessIrrp)
            && self.serializer == Serializer::Server
            && self.direction == Direction::Send
            && matches!(
                (self.main, self.bytes),
                (307 | 319 | 331 | 333, 1) | (315 | 321, 0)
            )
    }
    fn accepts(&self, payload: &Payload) -> bool {
        payload.availability == Availability::Projected
            && payload.bytes == Some(self.bytes)
            && matches!(
                (self.main, payload.fields.as_slice()),
                (307, [Field::ReadyType(_)])
                    | (319, [Field::Frozen(_)])
                    | (331 | 333, [Field::Slot(_)])
                    | (315 | 321, [Field::EmptyCommand(true)])
            )
    }
    fn decode(&self, hex: Option<&str>, truncated: bool) -> Option<Field> {
        if truncated || !self.known_command() {
            return None;
        }
        let hex = hex?;
        if self.bytes == 0 {
            return hex.is_empty().then_some(Field::EmptyCommand(true));
        }
        if hex.len() != 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = u8::from_str_radix(hex, 16).ok()?;
        match (self.main, byte) {
            (307, v) => Some(Field::ReadyType(v)),
            (319, 0 | 1) => Some(Field::Frozen(byte == 1)),
            (331 | 333, v) => Some(Field::Slot(v)),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SafeRecord {
    pub seq: u64,
    pub updated_seq: u64,
    pub at_ms: u64,
    pub source: Source,
    pub protocol: Protocol,
    pub state: State,
    pub duration_ms: Option<u64>,
    pub status: Option<u16>,
    pub method: Option<Method>,
    pub route: Option<Route>,
    pub tcp: Option<TcpMeta>,
    pub request: Payload,
    pub response: Payload,
}
impl SafeRecord {
    pub fn completed(&self) -> bool {
        self.state != State::Pending
    }
    pub fn subject(&self) -> String {
        if let Some(route) = self.route {
            format!(
                "{} {}",
                self.method.map(Method::label).unwrap_or(""),
                route.label()
            )
        } else if let Some(tcp) = &self.tcp {
            format!(
                "{} · {} · {}",
                tcp.serializer.label(),
                tcp.direction.label(),
                tcp.main
            )
        } else {
            "不可用".into()
        }
    }
    pub fn checked(mut self) -> Option<Self> {
        if self.seq == 0 || self.updated_seq < self.seq || self.at_ms > MAX_TIME {
            return None;
        }
        self.duration_ms = self.duration_ms.filter(|ms| *ms <= 86_400_000);
        self.status = self.status.filter(|s| (100..=599).contains(s));
        match self.protocol {
            Protocol::Http | Protocol::Sdk => {
                let route = self.route?;
                let method = self.method?;
                if route.protocol() != self.protocol
                    || !route.method_allowed(method)
                    || self.tcp.is_some()
                    || self.state == State::Observed
                {
                    return None;
                }
                for (p, request) in [(&mut self.request, true), (&mut self.response, false)] {
                    if !route.body_allowed() {
                        *p = Payload::metadata(p.bytes);
                    } else if p.availability == Availability::Projected {
                        p.project_fields(route, request);
                    } else {
                        p.fields.clear();
                    }
                }
            }
            Protocol::Tcp => {
                if self.route.is_some()
                    || self.method.is_some()
                    || self.status.is_some()
                    || self.state != State::Observed
                {
                    return None;
                }
                let mut meta = self.tcp.take()?.checked()?;
                // Only explicitly imported logs can carry a protocol-context annotation.
                // Neither live generic messages nor unlabelled imported logs are decoded.
                let known = self.source == Source::Imported && meta.known_command();
                if !known {
                    meta.context = None;
                }
                meta.decoded = known && meta.accepts(&self.request);
                if !meta.decoded {
                    self.request = Payload::metadata(None);
                }
                self.response = Payload::metadata(None);
                self.tcp = Some(meta);
                self.duration_ms = None;
            }
        }
        Some(self)
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SafePage {
    pub capability: u32,
    pub session: u64,
    pub active: bool,
    pub supported: bool,
    pub producer_ready: bool,
    pub last_seq: u64,
    pub dropped: u64,
    pub rows: Vec<SafeRecord>,
    pub adapters: Vec<String>,
}
pub fn supported_adapter(adapter: &str) -> bool {
    matches!(
        adapter,
        "BestHTTP" | "UnityWebRequest" | "TCP" | "HGSDK/QtNetwork"
    )
}

mod import;
pub use import::{import_document, project_import};
