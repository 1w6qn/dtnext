//! DTNext-owned SDK contract; the status values are local, not official SDK ABI.
use serde::{Deserialize, Serialize};

pub const SDK_ROOT: &str = "/dtnext/web-portal/v1";
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub enum Target {
    #[serde(rename = "communication_channel")]
    Channel,
    #[serde(rename = "ak_gacha_log")]
    GachaLog,
    #[serde(rename = "local_activity_bulletin")]
    Bulletin,
}
impl Target {
    pub const ALL: [Self; 3] = [Self::Channel, Self::GachaLog, Self::Bulletin];
    pub fn key(self) -> &'static str {
        match self {
            Self::Channel => "communication_channel",
            Self::GachaLog => "ak_gacha_log",
            Self::Bulletin => "local_activity_bulletin",
        }
    }
    pub fn page(self) -> &'static str {
        match self {
            Self::Channel => "/page/communication-channel",
            Self::GachaLog => "/page/ak-gacha-log",
            Self::Bulletin => "/page/local-activity-bulletin",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Channel => "罗德岛动态频道",
            Self::GachaLog => "本地寻访记录",
            Self::Bulletin => "本地活动公告",
        }
    }
    pub fn kind(self) -> Kind {
        match self {
            Self::Bulletin => Kind::Bulletin,
            _ => Kind::WebPortal,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    WebPortal,
    Bulletin,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Availability {
    Available,
    Unavailable,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub target: Target,
    pub kind: Kind,
    pub title: String,
    pub status: Availability,
    pub red_dot: bool,
    pub red_dot_count: usize,
}
impl State {
    pub fn for_target(target: Target, unread: Option<usize>) -> Self {
        Self {
            target,
            kind: target.kind(),
            title: target.title().to_owned(),
            status: if unread.is_some() {
                Availability::Available
            } else {
                Availability::Unavailable
            },
            red_dot: unread.is_some_and(|n| n != 0),
            red_dot_count: unread.unwrap_or(0),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Open {
    pub target: Target,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub target: Target,
    pub ticket: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Opened {
    pub target: Target,
    pub page: String,
    pub ticket: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    pub session: String,
}
