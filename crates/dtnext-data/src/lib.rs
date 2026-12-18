//! 内容包加载器（M0）：mmap manifest 里登记的表与索引，提供按主键取记录。
//!
//! 包目录、schema 与容器索引见 docs/data/01-tables.md。
//! 运行期不解析 FBO、不复制数据；索引记录的是记录表在 FBO 内的绝对字节偏移。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use anyhow::{bail, ensure, Context, Result};
use memmap2::Mmap;

mod custom_content;
mod projection;
mod rule_data;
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

/// 一个内容包（pkg/<content_hash>/）。
pub struct Package {
    pub root: PathBuf,
    pub content_hash: String,
    /// Only populated by the immutable release verifier; a standalone package has no release.
    pub release: Option<resources::ReleaseIdentity>,
    pub tables: HashMap<String, Table>,
    /// 合并后的类字段表 + 枚举名表（运行期解码用）。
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
    /// 值记录的类名（如 clz_Torappu_ItemData）；非记录容器为 None。
    pub class: Option<String>,
}

pub struct Table {
    pub name: String,
    pub decode: String,        // "fbo" | "aes-json"
    pub fbo: Option<Mmap>,     // decode=fbo
    pub json: Option<Vec<u8>>, // decode=aes-json 的明文 JSON
    pub indexes: HashMap<String, Index>,
    pub containers: HashMap<String, ContainerMeta>,
}

pub struct RecordRef<'a> {
    pub table: &'a Table,
    pub field: String,
    pub key: Vec<u8>,
    pub record_offset: u32,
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

    /// Cache a consumer-owned, immutable projection for this exact package instance.
    /// The data layer owns its lifetime; the consumer owns its type and interpretation.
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
        let mut tables = HashMap::new();
        for table in manifest.tables {
            if table.name.is_empty() || selected.is_some_and(|wanted| !wanted.contains(&table.name.as_str())) {
                continue;
            }
            let decode = table.encoding().to_owned();
            let path = root.join(table.file);
            let (fbo, json_bytes) = if decode == "fbo" {
                let file = std::fs::File::open(&path)
                    .with_context(|| format!("open {}", path.display()))?;
                let mmap = unsafe { Mmap::map(&file) }
                    .with_context(|| format!("mmap {}", path.display()))?;
                (Some(mmap), None)
            } else {
                (
                    None,
                    Some(std::fs::read(&path).with_context(|| format!("read {}", path.display()))?),
                )
            };

            let mut indexes = HashMap::new();
            let mut containers = HashMap::new();
            for idx in table.indexes.unwrap_or_default() {
                if idx.field.is_empty() || idx.file.is_empty() {
                    continue;
                }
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
                    decode,
                    fbo,
                    json: json_bytes,
                    indexes,
                    containers,
                },
            );
        }

        let mut schema = if schema_path.is_file() {
            Schema::load(&schema_path)?
        } else {
            Schema::default()
        };

        if let Some(fbo) = tables.get("gamedata_const").and_then(|table| table.fbo.as_deref()) {
            schema.resolve_game_data_consts_layout(fbo);
        }
        if let Some(fbo) = tables.get("medal_table").and_then(|table| table.fbo.as_deref()) {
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

    /// Attach startup-configured historical rule inputs without changing the official package identity.
    pub fn with_rule_data_dir(mut self, dir: impl AsRef<Path>) -> Result<Self> {
        self.rule_data = rule_data::load(dir.as_ref())?;
        self.projections = projection::ProjectionCache::default();
        Ok(self)
    }

    /// Look up a configured JSON file by stem. Consumers own schema validation and defaults.
    pub fn rule_data(&self, name: &str) -> Option<&[u8]> {
        self.rule_data.get(name).map(Vec::as_slice)
    }

    /// 已加载外置规则文件的数量与字节摘要；不包含内置规则，也不表示每个文件都被消费。
    pub fn rule_data_overlay_revision(&self) -> Option<(usize, String)> {
        rule_data::revision(&self.rule_data)
    }

    /// 给当前基础包添加启动时读取的自定义记录。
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

    /// 按 (表, 容器字段, 主键) 取一条只读记录视图（零拷贝、按字段名取值）。
    pub fn record(&self, table: &str, field: &str, key: &str) -> Option<Record<'_>> {
        let custom = self.custom_content.as_ref()
            .and_then(|content| content.fields(table, field, key));
        let table = self.table(table)?;
        if table.decode != "fbo" {
            return None;
        }
        let class_name = table.containers.get(field)?.class.as_deref()?;
        let class = self.schema.class(class_name)?;
        if let Some(value) = custom {
            return Record::from_json(value, class, &self.schema);
        }
        let offset = table.indexes.get(field)?.find(key.as_bytes())? as usize;
        let buf: &[u8] = table.fbo.as_ref()?;
        Record::new(buf, offset, class, &self.schema)
    }

    /// 按 (表, 容器字段, 主键) 取「字典值是 list<表>」的嵌套记录列表视图。
    ///
    /// 内容包里 dict__string__list_clz_X 这类容器（如 checkin_table.MonthlySubItem）
    /// 的索引 offset 指向值向量的起点，不能当记录表解析；这里按 List 返回。
    pub fn record_list(&self, table: &str, field: &str, key: &str) -> Option<List<'_>> {
        let table = self.table(table)?;
        if table.decode != "fbo" {
            return None;
        }
        let class_name = table.containers.get(field)?.class.as_deref()?;
        let class = self.schema.class(class_name)?;
        let offset = table.indexes.get(field)?.find(key.as_bytes())? as usize;
        let buf: &[u8] = table.fbo.as_ref()?.as_ref();
        List::from_vector(buf, offset, class, &self.schema)
    }

    /// 按有索引的「字典值是字符串列表」容器读数据。
    pub fn record_string_list(&self, table: &str, field: &str, key: &str) -> Option<List<'_>> {
        let table = self.table(table)?;
        if table.decode != "fbo"
            || table.containers.get(field)?.value_type != "dict__string__list_string"
        {
            return None;
        }
        let offset = table.indexes.get(field)?.find(key.as_bytes())? as usize;
        let buf: &[u8] = table.fbo.as_ref()?.as_ref();
        List::from_string_vector(buf, offset, &self.schema)
    }

    /// 按基础包索引顺序遍历单条记录容器，跳过不可读记录。保留原始键，不叠加自定义内容。
    pub fn indexed_records<'a>(
        &'a self,
        table: &str,
        field: &str,
    ) -> impl Iterator<Item = (&'a [u8], Record<'a>)> {
        let source = self.table(table).and_then(|table| {
            let class = self.schema.class(table.containers.get(field)?.class.as_deref()?)?;
            Some((table.indexes.get(field)?, table.fbo.as_ref()?, class))
        });
        source.into_iter().flat_map(move |(index, buf, class)| {
            index.iter().filter_map(move |(key, offset)| {
                Record::new(buf, offset as usize, class, &self.schema).map(|row| (key, row))
            })
        })
    }

    /// 枚举某容器的主键。基础键沿索引顺序，自定义键按字典序追加。
    ///
    /// 用于需要遍历容器而非按主键取单条的场景（如按名称建 `character_table.Characters` 索引）。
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

    /// FBO 表的根记录视图（顶层标量字段，如 building_data 的 LaborRecoverTime）。
    ///
    /// 官方 .fbo 是标准 FlatBuffers 二进制：文件头 4 字节为根表相对偏移。
    /// class_name 需要显式给出（manifest 只登记索引容器，不登记顶层记录的类名）。
    pub fn root_record(&self, table: &str, class_name: &str) -> Option<Record<'_>> {
        let table = self.table(table)?;
        if table.decode != "fbo" {
            return None;
        }
        let class = self.schema.class(class_name)?;
        let buf: &[u8] = table.fbo.as_ref()?;
        let head: [u8; 4] = buf.get(0..4)?.try_into().ok()?;
        let root = u32::from_le_bytes(head) as usize;
        Record::new(buf, root, class, &self.schema)
    }

    /// 枚举值 → 成员名（未知返回 None）。
    pub fn enum_name(&self, enum_name: &str, value: i64) -> Option<&str> {
        self.schema.enum_name(enum_name, value)
    }

    /// 类名 → 类定义。
    pub fn class(&self, name: &str) -> Option<&schema::ClassDef> {
        self.schema.class(name)
    }

    /// 包的 schema 统计：(类数, 枚举数)。
    pub fn schema_stats(&self) -> (usize, usize) {
        (self.schema.class_count(), self.schema.enum_count())
    }
}

impl Table {
    /// 按主键取一条记录。field 是 manifest 里的容器字段名（如 character_table 的 Characters）。
    pub fn get(&self, field: &str, key: &str) -> Result<Option<RecordRef<'_>>> {
        let Some(index) = self.indexes.get(field) else {
            return Ok(None);
        };
        let Some(record_offset) = index.find(key.as_bytes()) else {
            return Ok(None);
        };
        if self.decode != "fbo" {
            bail!("table {} is not fbo; use json()", self.name);
        }
        Ok(Some(RecordRef {
            table: self,
            field: field.to_string(),
            key: key.as_bytes().to_vec(),
            record_offset,
        }))
    }
}

impl<'a> RecordRef<'a> {
    pub fn fbo(&self) -> &'a [u8] {
        self.table.fbo.as_ref().expect("fbo").as_ref()
    }

    /// 记录在 FBO 内的绝对位置（可直接交给 flatbuffers::Table::new）。
    pub fn record_offset(&self) -> usize {
        self.record_offset as usize
    }

    /// 该记录的实际字节范围（典型 FBO 记录：vtable + table + 子对象），M0 只给起点。
    pub fn as_bytes(&self) -> &'a [u8] {
        let fbo = self.fbo();
        let start = self.record_offset() as usize;
        if start >= fbo.len() {
            return &fbo[0..0];
        }
        &fbo[start..]
    }
}
