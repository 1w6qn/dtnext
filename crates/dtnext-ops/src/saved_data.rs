pub mod backup {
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
}

pub mod save_edit {
    use serde::Deserialize;
    use serde_json::Value;

    #[derive(Clone, Debug, Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub struct Edit {
        pub value: Value,
        pub expected: String,
        pub apply: bool,
        pub run_action: Option<Value>,
        pub run_preview: Option<RunPreview>,
        pub repair: Option<RepairAction>,
    }

    #[derive(Clone, Debug, Deserialize)]
    #[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
    pub enum RepairAction {
        WelcomeGuide {
            #[serde(rename = "sourceUid")]
            source_uid: String,
            preview: Option<String>,
        },
    }

    #[derive(Clone, Debug, Deserialize)]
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
}
