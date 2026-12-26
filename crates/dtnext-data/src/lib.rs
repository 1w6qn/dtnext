//! 内容包的索引偏移量相对于 FBO 文件起点。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{ensure, Context, Result};

mod custom_content;
pub mod enums;
pub mod fbo;
pub mod index;
pub mod manifest;
mod projection;
pub mod record;
pub mod resources;
pub mod schema;
pub mod shop_schedule;
mod table;
pub mod tables;
pub use custom_content::{
    read_custom_content_bytes, CustomContent, CustomContentEntry, CUSTOM_CONTENT_MAX_BYTES,
};
pub use index::Index;
pub use record::{List, Record};
pub use schema::{FieldType, Kind, Schema};
pub use table::{Container, Table};

pub struct Package {
    pub root: PathBuf,
    pub content_hash: String,
    /// Only populated by the immutable release verifier; a standalone package has no release.
    pub release: Option<resources::ReleaseIdentity>,
    tables: HashMap<String, Table>,
    pub schema: Schema,
    custom_content: Option<custom_content::CustomContent>,
    custom_rlv2_layouts: bool,
    prefix_stage_ids: RwLock<HashMap<&'static str, Arc<[String]>>>,
    projections: projection::ProjectionCache,
    local_inputs: std::sync::OnceLock<Vec<Arc<dyn std::any::Any + Send + Sync>>>,
}

impl Package {
    pub fn stage_ids_with_prefix(&self, prefix: &'static str) -> Arc<[String]> {
        if let Some(ids) = self.prefix_stage_ids.read().unwrap().get(prefix) {
            return Arc::clone(ids);
        }
        let mut cache = self.prefix_stage_ids.write().unwrap();
        Arc::clone(cache.entry(prefix).or_insert_with(|| {
            let mut ids: Vec<_> = self
                .key_iter(tables::STAGE_TABLE, "Stages")
                .into_iter()
                .flatten()
                .filter(|key| key.starts_with(prefix))
                .map(str::to_owned)
                .collect();
            ids.sort_unstable();
            ids.into()
        }))
    }

    /// A builder may request other projection types, but must not recursively request itself.
    pub fn cached_projection<T: Send + Sync + 'static>(&self, build: impl FnOnce() -> T) -> Arc<T> {
        self.projections.get_or_init(build)
    }

    /// Inputs authored outside the native tables, bound to this package instance.
    pub fn bind_rule_inputs(
        &self,
        inputs: Vec<Arc<dyn std::any::Any + Send + Sync>>,
    ) -> Result<()> {
        let mut types = std::collections::HashSet::new();
        ensure!(
            inputs
                .iter()
                .all(|input| types.insert(input.as_ref().type_id())),
            "duplicate local rule input type"
        );
        if let Err(other) = self.local_inputs.set(inputs) {
            let same = self.local_inputs.get().is_some_and(|active| {
                active.len() == other.len()
                    && other
                        .iter()
                        .all(|value| active.iter().any(|old| Arc::ptr_eq(old, value)))
            });
            ensure!(
                same,
                "different local rule inputs already bound to this package instance"
            );
        }
        Ok(())
    }

    pub fn rule_input<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.local_inputs
            .get()?
            .iter()
            .find_map(|value| value.downcast_ref())
    }

    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        Self::load(dir.as_ref(), None)
    }

    /// 只打开所列业务表及其全部登记索引，使用与完整内容包相同的 schema 和记录读取规则。
    pub fn open_tables(dir: impl AsRef<Path>, names: &[&str]) -> Result<Self> {
        Self::load(dir.as_ref(), Some(names))
    }

    fn load(dir: &Path, selected: Option<&[&str]>) -> Result<Self> {
        Self::from_manifest(
            dir.to_path_buf(),
            manifest::PackageManifest::load(dir)?,
            selected,
        )
    }

    fn from_manifest(
        root: PathBuf,
        manifest: manifest::PackageManifest,
        selected: Option<&[&str]>,
    ) -> Result<Self> {
        let schema_path = root.join(manifest.schema_file());
        let mut doc = if manifest.requires_schema() || schema_path.try_exists()? {
            schema::SchemaDoc::load(&schema_path)?
        } else {
            schema::SchemaDoc::default()
        };
        let mut tables = HashMap::new();
        for table in manifest.tables {
            ensure!(
                !table.name.is_empty(),
                "missing table name for {}",
                table.file
            );
            if selected.is_some_and(|wanted| !wanted.contains(&table.name.as_str())) {
                continue;
            }
            let name = table.name.clone();
            let table = Table::open(&root, table, &mut doc.classes)
                .with_context(|| format!("table {name}"))?;
            ensure!(
                tables.insert(name.clone(), table).is_none(),
                "duplicate table {name}"
            );
        }
        Ok(Package {
            root,
            content_hash: manifest.content_hash,
            release: None,
            tables,
            schema: doc
                .compile()
                .with_context(|| format!("compile schema {}", schema_path.display()))?,
            custom_content: None,
            custom_rlv2_layouts: false,
            prefix_stage_ids: RwLock::default(),
            projections: projection::ProjectionCache::default(),
            local_inputs: Default::default(),
        })
    }

    /// Explicit local RLV2 profile; never derived from the client package.
    pub fn with_custom_rlv2_rules(mut self, enabled: bool) -> Self {
        self.custom_rlv2_layouts = enabled;
        self
    }

    pub fn allows_custom_rlv2_rules(&self) -> bool {
        self.custom_rlv2_layouts
    }

    pub fn allows_custom_rlv2_layouts(&self) -> bool {
        self.custom_rlv2_layouts
    }

    pub fn with_custom_content(self, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let bytes = read_custom_content_bytes(path)
            .with_context(|| format!("读取自定义内容 {}", path.display()))?;
        self.with_custom_content_bytes(&bytes)
            .with_context(|| format!("加载自定义内容 {}", path.display()))
    }

    /// 使用调用方已读取的清单，使校验和导出使用相同的字节。
    pub fn with_custom_content_bytes(mut self, bytes: &[u8]) -> Result<Self> {
        ensure!(self.custom_content.is_none(), "内容包已加载自定义内容");
        let content = custom_content::CustomContent::load(&self, bytes)?;
        self.custom_content = Some(content);
        self.prefix_stage_ids = RwLock::default();
        self.projections = projection::ProjectionCache::default();
        if let Some(content) = &self.custom_content {
            content
                .validate_references(&self)
                .context("校验自定义内容引用")?;
        }
        Ok(self)
    }

    pub fn custom_content_summary(&self) -> Option<(&str, usize)> {
        self.custom_content
            .as_ref()
            .map(|content| (content.sha256(), content.records().len()))
    }

    /// 释放基础包并取出已完成表间引用校验的自定义内容。
    pub fn into_custom_content(self) -> Option<CustomContent> {
        self.custom_content
    }

    pub fn enum_name(&self, enum_name: &str, value: i64) -> Option<&str> {
        self.schema.enum_name(enum_name, value)
    }

    pub fn enum_text<'a>(
        &'a self,
        enum_name: &str,
        value: &'a serde_json::Value,
    ) -> Option<&'a str> {
        value
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| self.enum_name(enum_name, value.as_i64()?))
    }

    pub fn enum_value(&self, enum_name: &str, member: &str) -> Option<i64> {
        self.schema.enum_value(enum_name, member)
    }

    pub fn class(&self, name: &str) -> Option<&schema::ClassDef> {
        self.schema.class(name)
    }

    pub fn schema_stats(&self) -> (usize, usize) {
        (self.schema.class_count(), self.schema.enum_count())
    }
}
