use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{fs, path::Path};

#[derive(Default, Deserialize, Serialize)]
pub struct PackageManifest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hot_update: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content_hash: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_tables: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_count: Option<usize>,
    pub tables: Vec<PackageTable>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_container_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index_entry_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schema: Option<PackageSchema>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PackageManifest {
    pub fn load(directory: &Path) -> Result<Self> {
        let path = directory.join("manifest.json");
        let bytes = fs::read(&path).with_context(|| format!("read manifest {}", path.display()))?;
        dtnext_json::from_slice(&bytes).with_context(|| format!("parse manifest {}", path.display()))
    }

    pub fn requires_schema(&self) -> bool {
        self.schema.is_some()
            || self.tables.iter().any(|table| table.indexes.as_ref().is_some_and(|idx| !idx.is_empty()))
    }

    pub fn schema_file(&self) -> &str {
        self.schema
            .as_ref()
            .and_then(|schema| schema.file.as_deref())
            .unwrap_or("schema.json")
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct PackageTable {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_dat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cid: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payload_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indexes: Option<Vec<PackageIndex>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl PackageTable {
    pub fn encoding(&self) -> &str {
        self.decode.as_deref().unwrap_or("fbo")
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct PackageIndex {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub field: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_kind: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub file: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Default, Deserialize, Serialize)]
pub struct PackageSchema {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub classes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enums: Option<usize>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}
