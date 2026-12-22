//! 内容包的索引偏移量相对于 FBO 文件起点。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{bail, ensure, Context, Result};
use memmap2::Mmap;

mod custom_content;
mod projection;
pub mod rule_data;
pub mod enums;
pub mod fbo;
pub mod index;
pub mod manifest;
pub mod record;
pub mod schema;
pub mod resources;
pub mod shop_schedule;
pub use index::Index;
pub use record::{List, Record};
pub use schema::{Kind, Schema};
pub use custom_content::{
    read_custom_content_bytes, CustomContent, CustomContentEntry, CUSTOM_CONTENT_MAX_BYTES,
};

pub struct Package {
    pub root: PathBuf,
    pub content_hash: String,
    /// Only populated by the immutable release verifier; a standalone package has no release.
    pub release: Option<resources::ReleaseIdentity>,
    pub tables: HashMap<String, Table>,
    pub schema: Schema,
    custom_content: Option<custom_content::CustomContent>,
    rule_data: rule_data::RuleData,
    prefix_stage_ids: RwLock<HashMap<&'static str, Arc<[String]>>>,
    projections: projection::ProjectionCache,
}

/// 顶层容器（dict/vec 字段）的元信息：manifest 里每条索引登记一份。
pub struct ContainerMeta {
    pub key_kind: String,
    pub value_type: String,
    pub class: Option<String>,
}

enum TablePayload {
    Fbo(Mmap),
    Json(Vec<u8>),
}

pub struct Table {
    pub name: String,
    payload: TablePayload,
    pub indexes: HashMap<String, Index>,
    pub containers: HashMap<String, ContainerMeta>,
}

impl Package {
    pub fn stage_ids_with_prefix(&self, prefix: &'static str) -> Arc<[String]> {
        if let Some(ids) = self.prefix_stage_ids.read().unwrap().get(prefix) {
            return Arc::clone(ids);
        }
        let mut cache = self.prefix_stage_ids.write().unwrap();
        Arc::clone(cache.entry(prefix).or_insert_with(|| {
            let mut ids = self.keys("stage_table", "Stages").unwrap_or_default();
            ids.retain(|key| key.starts_with(prefix));
            ids.sort_unstable();
            ids.into()
        }))
    }

    /// A builder may request other projection types, but must not recursively request itself.
    pub fn cached_projection<T: Send + Sync + 'static>(
        &self,
        build: impl FnOnce() -> T,
    ) -> Arc<T> {
        self.projections.get_or_init(build)
    }

    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        Self::load(dir.as_ref(), None)
    }

    /// 只打开所列业务表及其全部登记索引，使用与完整内容包相同的 schema 和记录读取规则。
    pub fn open_tables(dir: impl AsRef<Path>, names: &[&str]) -> Result<Self> {
        Self::load(dir.as_ref(), Some(names))
    }

    fn load(dir: &Path, selected: Option<&[&str]>) -> Result<Self> {
        Self::from_manifest(dir.to_path_buf(), manifest::PackageManifest::load(dir)?, selected)
    }

    fn from_manifest(
        root: PathBuf,
        manifest: manifest::PackageManifest,
        selected: Option<&[&str]>,
    ) -> Result<Self> {
        let schema_path = root.join(manifest.schema_file());
        let requires_schema = manifest.requires_schema();
        let mut tables = HashMap::new();
        for table in manifest.tables {
            anyhow::ensure!(!table.name.is_empty(), "missing table name for {}", table.file);
            if selected.is_some_and(|wanted| !wanted.contains(&table.name.as_str())) {
                continue;
            }
            let path = root.join(&table.file);
            let payload = match table.encoding() {
                "fbo" => {
                    let file = std::fs::File::open(&path)
                        .with_context(|| format!("open {}", path.display()))?;
                    let mmap = unsafe { Mmap::map(&file) }
                        .with_context(|| format!("mmap {}", path.display()))?;
                    TablePayload::Fbo(mmap)
                }
                "aes-json" => TablePayload::Json(
                    std::fs::read(&path).with_context(|| format!("read {}", path.display()))?,
                ),
                other => bail!("table {}: unknown payload encoding {other}", table.name),
            };

            let mut indexes = HashMap::new();
            let mut containers = HashMap::new();
            for idx in table.indexes.unwrap_or_default() {
                anyhow::ensure!(
                    !idx.field.is_empty() && !idx.file.is_empty(),
                    "missing index field or file in table {}", table.name
                );
                // 旧发行的生成器可能把此内联枚举误当成记录偏移；只读原 FBO 向量。
                if table.name == "gamedata_const"
                    && schema::is_inline_damage_type_dictionary(&idx.field, &idx.value_type)
                {
                    continue;
                }
                let value_type = idx.value_type;
                let class = value_type.find("clz_").map(|i| value_type[i..].to_string());
                let fpath = root.join(idx.file);
                let index = Index::open(&fpath)
                    .with_context(|| format!("open index {}", fpath.display()))?;
                containers.insert(
                    idx.field.clone(),
                    ContainerMeta {
                        key_kind: idx.key_kind.unwrap_or_else(|| "utf8".to_owned()),
                        value_type,
                        class,
                    },
                );
                indexes.insert(idx.field, index);
            }

            let name = table.name;
            tables.insert(
                name.clone(),
                Table {
                    name,
                    payload,
                    indexes,
                    containers,
                },
            );
        }

        let mut schema = if requires_schema || schema_path.try_exists()? {
            Schema::load(&schema_path)?
        } else {
            Schema::default()
        };

        if let Some(fbo) = tables.get("gamedata_const").and_then(Table::fbo) {
            schema.resolve_game_data_consts_layout(fbo);
        }
        if let Some(fbo) = tables.get("medal_table").and_then(Table::fbo) {
            schema.resolve_medal_layout(fbo);
        }
        Ok(Package {
            root,
            content_hash: manifest.content_hash,
            release: None,
            tables,
            schema,
            custom_content: None,
            rule_data: Default::default(),
            prefix_stage_ids: RwLock::default(),
            projections: projection::ProjectionCache::default(),
        })
    }

    pub fn with_rule_data_dir(mut self, dir: impl AsRef<Path>) -> Result<Self> {
        ensure!(self.release.is_none(), "rule_data_dir cannot override an immutable resource release");
        ensure!(self.rule_data.is_empty(), "content package already has rule data");
        let bundle = rule_data::Bundle::open(dir.as_ref())?;
        bundle.check_standalone(&self.content_hash)?;
        ensure!(self.table_content_hash() == self.content_hash,
            "standalone content tables do not match their declared content_hash");
        self.install_rule_data(bundle);
        Ok(self)
    }

    fn table_content_hash(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut tables: Vec<_> = self.tables.iter().collect();
        tables.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
        let mut hasher = Sha256::new();
        for (name, table) in tables {
            let (encoding, bytes): (_, &[u8]) = match &table.payload {
                TablePayload::Fbo(bytes) => ("fbo", bytes),
                TablePayload::Json(bytes) => ("aes-json", bytes),
            };
            let line = format!("{name}:{encoding}:{}\n", resources::sha256(bytes));
            hasher.update(line.as_bytes());
        }
        format!("{:x}", hasher.finalize())
    }

    fn install_rule_data(&mut self, bundle: rule_data::Bundle) {
        self.rule_data = bundle.into_entries();
        self.projections = projection::ProjectionCache::default();
    }

    pub fn rule_data_summary(&self) -> Option<rule_data::Summary> {
        rule_data::summary(&self.rule_data)
    }

    pub fn rule_data(&self, name: &str) -> Option<&[u8]> {
        self.rule_data.get(name).map(Vec::as_slice)
    }

    pub fn rule_data_overlay_revision(&self) -> Option<(usize, String)> {
        rule_data::revision(&self.rule_data)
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

    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.get(name)
    }

    pub fn table_count(&self) -> usize {
        self.tables.len()
    }

    pub fn record(&self, table: &str, field: &str, key: &str) -> Option<Record<'_>> {
        let custom = self.custom_content.as_ref()
            .and_then(|content| content.fields(table, field, key));
        let table = self.table(table)?;
        let buf = table.fbo()?;
        let class_name = table.containers.get(field)?.class.as_deref()?;
        let class = self.schema.class(class_name)?;
        if let Some(value) = custom {
            return Record::from_json(value, class, &self.schema);
        }
        let offset = table.indexes.get(field)?.find(key.as_bytes())? as usize;
        Record::new(buf, offset, class, &self.schema)
    }

    /// 字典中的列表索引指向向量起点，不能按单条记录解析。
    pub fn record_list(&self, table: &str, field: &str, key: &str) -> Option<List<'_>> {
        let table = self.table(table)?;
        let buf = table.fbo()?;
        let class_name = table.containers.get(field)?.class.as_deref()?;
        let class = self.schema.class(class_name)?;
        let offset = table.indexes.get(field)?.find(key.as_bytes())? as usize;
        List::from_vector(buf, offset, Kind::VecTable, Some(class), &self.schema)
    }

    pub fn record_string_list(&self, table: &str, field: &str, key: &str) -> Option<List<'_>> {
        let table = self.table(table)?;
        let buf = table.fbo()?;
        if table.containers.get(field)?.value_type != "dict__string__list_string" {
            return None;
        }
        let offset = table.indexes.get(field)?.find(key.as_bytes())? as usize;
        List::from_vector(buf, offset, Kind::VecStr, None, &self.schema)
    }

    /// 按基础包索引顺序遍历单条记录容器，跳过不可读记录。保留原始键，不叠加自定义内容。
    pub fn indexed_records<'a>(
        &'a self,
        table: &str,
        field: &str,
    ) -> impl Iterator<Item = (&'a [u8], Record<'a>)> {
        let source = self.table(table).and_then(|table| {
            let class = self.schema.class(table.containers.get(field)?.class.as_deref()?)?;
            Some((table.indexes.get(field)?, table.fbo()?, class))
        });
        source.into_iter().flat_map(move |(index, buf, class)| {
            index.iter().filter_map(move |(key, offset)| {
                Record::new(buf, offset as usize, class, &self.schema).map(|row| (key, row))
            })
        })
    }

    /// 枚举某容器的主键。基础键沿索引顺序，自定义键按字典序追加。
    pub fn keys(&self, table: &str, field: &str) -> Option<Vec<String>> {
        let table = self.table(table)?;
        let index = table.indexes.get(field)?;
        let mut keys: Vec<_> = index
            .iter()
            .map(|(key, _)| String::from_utf8_lossy(key).into_owned())
            .collect();
        if let Some(rows) = self.custom_content.as_ref()
            .and_then(|content| content.rows(&table.name, field))
        {
            keys.extend(rows.keys().cloned());
        }
        Some(keys)
    }

    /// manifest 未登记根记录的类名，调用方必须显式传入。
    pub fn root_record(&self, table: &str, class_name: &str) -> Option<Record<'_>> {
        let table = self.table(table)?;
        let buf = table.fbo()?;
        let class = self.schema.class(class_name)?;
        let head: [u8; 4] = buf.get(0..4)?.try_into().ok()?;
        let root = u32::from_le_bytes(head) as usize;
        Record::new(buf, root, class, &self.schema)
    }

    pub fn enum_name(&self, enum_name: &str, value: i64) -> Option<&str> {
        self.schema.enum_name(enum_name, value)
    }

    pub fn enum_text<'a>(&'a self, enum_name: &str, value: &'a serde_json::Value) -> Option<&'a str> {
        value.as_str().filter(|s| !s.is_empty())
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

impl Table {
    pub fn fbo(&self) -> Option<&[u8]> {
        match &self.payload {
            TablePayload::Fbo(bytes) => Some(bytes),
            TablePayload::Json(_) => None,
        }
    }

    pub fn json(&self) -> Option<&[u8]> {
        match &self.payload {
            TablePayload::Json(bytes) => Some(bytes),
            TablePayload::Fbo(_) => None,
        }
    }
}
