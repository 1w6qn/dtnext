pub mod gold {
    use serde::Deserialize;

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct GoldEdit {
        pub gold: i64,
        pub expected: Option<i64>,
    }

    pub enum GoldError {
        Invalid,
        Missing,
        Conflict,
        Storage,
    }

    pub type GoldResult = Result<serde_json::Value, GoldError>;

    /// Authorization routes are excluded before diagnostic traffic is retained.
    pub fn is_credential_path(target: &str) -> bool {
        let path = target
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .trim_end_matches('/');
        path.ends_with("/lua-console-grant") || path.ends_with("/lua-console-gold")
    }
}

pub mod mail {
    //! 管理控制通道的定向邮件请求；不复用游戏客户端请求。

    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct MailDraft {
        pub subject: String,
        pub content: String,
        pub expire_days: i64,
        #[serde(default)]
        pub sender_id: String,
        #[serde(default)]
        pub collection_id: String,
        #[serde(default)]
        pub items: Vec<MailAttachment>,
    }

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct MailAttachment {
        pub id: String,
        pub count: i64,
        #[serde(default, rename = "expiresAt")]
        pub expires_at: Option<i64>,
    }

    pub enum MailOperation {
        List {
            offset: usize,
        },
        Templates,
        Preview(MailDraft),
        Update {
            id: i64,
            draft: MailDraft,
            key: String,
            digest: String,
        },
        Revoke {
            id: i64,
        },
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
}

pub mod earned_progress {
    use serde::Deserialize;

    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Claim {
        /// Current actor revision returned by the dry-run.
        pub expected_revision: u64,
    }

    #[derive(Debug)]
    pub enum Error {
        Unavailable,
        Missing,
        Conflict,
    }

    pub type Result = std::result::Result<serde_json::Value, Error>;
}
