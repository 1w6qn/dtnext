use serde::Deserialize;

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub enum BackupAction {
    Create { id: String, label: String },
    Preview { id: String },
    Restore { id: String, guard: String },
    Delete { id: String },
}

pub enum BackupOperation {
    List,
    Write(BackupAction),
}

pub enum BackupError {
    Invalid(&'static str),
    Missing(&'static str),
    Conflict(&'static str),
    Storage,
}

pub type BackupResult = Result<serde_json::Value, BackupError>;
