use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Edit {
    pub value: Value,
    pub expected: String,
    pub apply: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_action: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run_preview: Option<RunPreview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<RepairAction>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum RepairAction {
    WelcomeGuide {
        #[serde(rename = "sourceUid")]
        source_uid: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        preview: Option<String>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RunPreview {
    pub at: i64,
    pub result: String,
}

#[derive(Debug)]
pub enum EditError {
    Invalid(String),
    Missing,
    Conflict,
    Storage,
}

pub type EditResult = Result<Value, EditError>;
