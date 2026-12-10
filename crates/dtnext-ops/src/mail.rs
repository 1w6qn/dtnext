//! 管理控制通道的定向邮件请求；不复用游戏客户端请求。

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MailDraft {
    pub subject: String,
    pub content: String,
    pub expire_days: i64,
    #[serde(default)]
    pub items: Vec<MailAttachment>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailAttachment {
    pub id: String,
    pub count: i64,
}

pub enum MailOperation {
    List {
        offset: usize,
    },
    Preview(MailDraft),
    Update {
        id: i64,
        draft: MailDraft,
        key: String,
        digest: String,
    },
    Revoke { id: i64 },
    Send {
        draft: MailDraft,
        key: String,
        digest: String,
    },
}

pub enum MailError {
    Invalid(&'static str),
    MissingPlayer,
    Conflict(&'static str),
    Unavailable,
}

pub type MailResult = Result<serde_json::Value, MailError>;
