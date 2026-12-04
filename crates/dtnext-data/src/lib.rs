//! 内容包加载器（M0）：mmap manifest 里登记的表与索引，提供按主键取记录。
//!
//! 设计：docs/data/04-assets.md §4。
//! 运行期不解析 FBO、不复制数据；索引记录的是记录表在 FBO 内的绝对字节偏移。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use memmap2::Mmap;

mod custom_content;
pub mod index;
pub mod record;
pub mod schema;
pub mod resources;
pub mod shop_schedule;
pub use index::Index;
pub use record::{List, Record};
pub use schema::{Kind, Schema};
pub use custom_content::CUSTOM_CONTENT_MAX_BYTES;

/// 一个内容包（pkg/<content_hash>/）。
pub struct Package {
    pub root: PathBuf,
    pub content_hash: String,
    pub tables: HashMap<String, Table>,
    /// 合并后的类字段表 + 枚举名表（运行期解码用）。
    pub schema: Schema,
    custom_content: Option<custom_content::CustomContent>,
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
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        Self::load(dir.as_ref(), None)
    }

    /// 只打开所列业务表及其全部登记索引，使用与完整内容包相同的 schema 和记录读取规则。
    pub fn open_tables(dir: impl AsRef<Path>, names: &[&str]) -> Result<Self> {
        Self::load(dir.as_ref(), Some(names))
    }

    fn load(dir: &Path, selected: Option<&[&str]>) -> Result<Self> {
        let root = dir.to_path_buf();
        let manifest_path = root.join("manifest.json");
        let text = std::fs::read_to_string(&manifest_path)
            .with_context(|| format!("read manifest {}", manifest_path.display()))?;
        let json: serde_json::Value = serde_json::from_str(&text).context("parse manifest json")?;
        let content_hash = json
            .get("content_hash")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let tables_json = json
            .get("tables")
            .and_then(|v| v.as_array())
            .ok_or_else(|| anyhow::anyhow!("manifest has no tables"))?;

        let mut tables = HashMap::new();
        for table in tables_json {
            let name = table.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.is_empty() || selected.is_some_and(|wanted| !wanted.contains(&name)) {
                continue;
            }
            let name = name.to_owned();
            let decode = table
                .get("decode")
                .and_then(|v| v.as_str())
                .unwrap_or("fbo")
                .to_string();
            let rel = table.get("file").and_then(|v| v.as_str()).unwrap_or("");
            let path = root.join(rel);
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
            if let Some(arr) = table.get("indexes").and_then(|v| v.as_array()) {
                for idx in arr {
                    let field = idx
                        .get("field")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let file = idx.get("file").and_then(|v| v.as_str()).unwrap_or("");
                    if field.is_empty() || file.is_empty() {
                        continue;
                    }
                    let key_kind = idx
                        .get("key_kind")
                        .and_then(|v| v.as_str())
                        .unwrap_or("utf8")
                        .to_string();
                    let value_type = idx
                        .get("value_type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let class = value_type.find("clz_").map(|i| value_type[i..].to_string());
                    let fpath = root.join(file);
                    let index = Index::open(&fpath)
                        .with_context(|| format!("open index {}", fpath.display()))?;
                    containers.insert(
                        field.clone(),
                        ContainerMeta {
                            key_kind,
                            value_type,
                            class,
                        },
                    );
                    indexes.insert(field, index);
                }
            }

            tables.insert(
                name.clone(),
                Table {
                    name,
                    decode,
                    fbo: fbo,
                    json: json_bytes,
                    indexes,
                    containers,
                },
            );
        }

        // 运行期 schema（类字段表 + 枚举名表）；旧内容包可能没有，缺失时降级为空表
        let schema_file = json
            .get("schema")
            .and_then(|v| v.get("file"))
            .and_then(|v| v.as_str())
            .unwrap_or("schema.json");
        let schema_path = root.join(schema_file);
        let mut schema = if schema_path.is_file() {
            Schema::load(&schema_path)?
        } else {
            Schema::default()
        };

        if let Some(fbo) = tables.get("medal_table").and_then(|table| table.fbo.as_deref()) {
            schema.resolve_medal_layout(fbo).context("resolve medal_table schema")?;
        }
        Ok(Package {
            root,
            content_hash,
            tables,
            schema,
            custom_content: None,
        })
    }

    /// 给当前基础包添加启动时读取的自定义记录。
    pub fn with_custom_content(self, path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let bytes = custom_content::read(path)
            .with_context(|| format!("读取自定义内容 {}", path.display()))?;
        self.with_custom_content_bytes(&bytes)
            .with_context(|| format!("加载自定义内容 {}", path.display()))
    }

    /// 使用调用方已读取的清单，使校验和导出使用相同的字节。
    pub fn with_custom_content_bytes(mut self, bytes: &[u8]) -> Result<Self> {
        ensure!(self.custom_content.is_none(), "内容包已加载自定义内容");
        let content = custom_content::CustomContent::load(&self, bytes)?;
        self.custom_content = Some(content);
        if let Some(content) = &self.custom_content {
            content
                .validate_references(&self)
                .context("校验自定义内容引用")?;
        }
        Ok(self)
    }

    pub fn custom_content_summary(&self) -> Option<(&str, usize)> {
        self.custom_content.as_ref().map(|content| content.summary())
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
            .and_then(|content| content.rows(table, field))
            .and_then(|rows| rows.get(key));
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
