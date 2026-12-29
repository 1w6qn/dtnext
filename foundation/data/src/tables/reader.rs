use std::{collections::HashMap, path::Path};

use anyhow::{bail, ensure, Context, Result};
use memmap2::Mmap;

use crate::index::KeyKind;
use crate::manifest::{PackageIndex, PackageTable};
use crate::schema::{self, ClassDef, ClassSpecs, FieldType, Kind, Schema};
use crate::{tables, Index, List, Package, Record};

enum Payload {
    Fbo(Mmap),
    Json(Vec<u8>),
}

pub struct Table {
    payload: Payload,
    containers: HashMap<String, Container>,
}

pub struct Container {
    index: Index,
    value_type: String,
    target: Target,
}

/// DPI1 的引用值偏移指向表、向量或字符串本体。旧版内联值索引的偏移没有读取语义。
enum Target {
    Record(String),
    List(Kind, Option<String>),
    Str,
    Keys,
}

impl Container {
    fn open(root: &Path, bytes: usize, spec: PackageIndex, classes: &ClassSpecs) -> Result<Self> {
        let index = Index::open(&root.join(&spec.file), bytes, &spec)?;
        let value_type = spec.value_type;
        let entry = classes
            .get(&value_type)
            .with_context(|| format!("missing index entry schema {value_type}"))?;
        let target = if schema::is_key_value(&value_type) {
            let pair = crate::index::Pair::from_fields(&value_type, entry)?
                .context("unsupported key type")?;
            ensure!(
                index.key_kind() == pair.key_kind,
                "index key type conflicts with schema"
            );
            match schema::parse_kind(&pair.value.ty) {
                (FieldType::Scalar(Kind::Table), Some(name)) => Target::Record(name),
                (FieldType::Scalar(Kind::Str), _) => Target::Str,
                (FieldType::List(kind), class) => Target::List(kind, class),
                _ => Target::Keys,
            }
        } else {
            Target::Record(value_type.clone())
        };
        Ok(Self {
            index,
            value_type,
            target,
        })
    }

    pub fn record_class(&self) -> Option<&str> {
        match &self.target {
            Target::Record(name) => Some(name),
            _ => None,
        }
    }

    pub(crate) fn is_string_dictionary(&self) -> bool {
        self.index.key_kind() == KeyKind::Utf8
            && self
                .value_type
                .strip_prefix("dict__string__")
                .is_some_and(|ty| Some(ty) == self.record_class())
    }

    pub(crate) fn contains(&self, key: &str) -> bool {
        self.index.find(key.as_bytes()).is_some()
    }
}

impl Table {
    pub(crate) fn open(root: &Path, table: PackageTable, classes: &mut ClassSpecs) -> Result<Self> {
        let path = root.join(&table.file);
        let payload = match table.encoding() {
            "fbo" => {
                let file = std::fs::File::open(&path)
                    .with_context(|| format!("open {}", path.display()))?;
                let buf = unsafe { Mmap::map(&file) }
                    .with_context(|| format!("mmap {}", path.display()))?;
                schema::resolve_table_layout(&table.name, &buf, classes);
                Payload::Fbo(buf)
            }
            "aes-json" => Payload::Json(
                std::fs::read(&path).with_context(|| format!("read {}", path.display()))?,
            ),
            other => bail!("unknown payload encoding {other}"),
        };

        let fields = tables::root_class(&table.name).and_then(|name| classes.get(name));
        let mut containers = HashMap::new();
        for spec in table.indexes.unwrap_or_default() {
            let Payload::Fbo(buf) = &payload else {
                bail!("JSON table has a binary index")
            };
            ensure!(
                !spec.field.is_empty() && !spec.file.is_empty(),
                "missing index field or file"
            );
            if let Some(fields) = fields {
                let ty = fields
                    .iter()
                    .find(|f| f.name == spec.field)
                    .map(|f| f.ty.as_str());
                ensure!(
                    ty.and_then(|ty| ty.strip_prefix("vec:")) == Some(spec.value_type.as_str()),
                    "index {} declares {}, schema has {ty:?}",
                    spec.field,
                    spec.value_type
                );
            }
            let field = spec.field.clone();
            let container = Container::open(root, buf.len(), spec, classes)
                .with_context(|| format!("index {field}"))?;
            ensure!(
                containers.insert(field.clone(), container).is_none(),
                "duplicate index {field}"
            );
        }
        Ok(Self {
            payload,
            containers,
        })
    }

    pub fn container(&self, name: &str) -> Option<&Container> {
        self.containers.get(name)
    }

    pub fn fbo(&self) -> Option<&[u8]> {
        match &self.payload {
            Payload::Fbo(bytes) => Some(bytes),
            Payload::Json(_) => None,
        }
    }

    pub fn json(&self) -> Option<&[u8]> {
        match &self.payload {
            Payload::Json(bytes) => Some(bytes),
            Payload::Fbo(_) => None,
        }
    }
}

#[derive(Clone, Copy)]
struct Records<'a> {
    buf: &'a [u8],
    index: &'a Index,
    class: &'a ClassDef,
    schema: &'a Schema,
}

impl<'a> Records<'a> {
    fn read(self, offset: u32) -> Option<Record<'a>> {
        Record::new(self.buf, offset as usize, self.class, self.schema)
    }

    fn iter(self) -> impl Iterator<Item = (&'a [u8], Record<'a>)> {
        self.index
            .iter()
            .filter_map(move |(key, offset)| Some((key, self.read(offset)?)))
    }
}

impl Package {
    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.get(name)
    }

    pub fn table_count(&self) -> usize {
        self.tables.len()
    }

    pub fn root_class(&self, table: &str) -> Option<&ClassDef> {
        self.class(tables::root_class(table)?)
    }

    pub fn root(&self, table: &str) -> Option<Record<'_>> {
        let buf = self.table(table)?.fbo()?;
        Record::root(buf, self.root_class(table)?, &self.schema)
    }

    fn record_source(&self, table: &str, field: &str) -> Option<Records<'_>> {
        let table = self.table(table)?;
        let container = table.container(field)?;
        Some(Records {
            buf: table.fbo()?,
            index: &container.index,
            class: self.class(container.record_class()?)?,
            schema: &self.schema,
        })
    }

    pub fn record(&self, table: &str, field: &str, key: &str) -> Option<Record<'_>> {
        let rows = self.record_source(table, field)?;
        if let Some(value) = self
            .custom_content
            .as_ref()
            .and_then(|c| c.fields(table, field, key))
        {
            return Record::from_json(value, rows.class, &self.schema);
        }
        rows.read(rows.index.find(key.as_bytes())?)
    }

    pub fn str(&self, table: &str, field: &str, key: &str) -> Option<&str> {
        let table = self.table(table)?;
        let container = table.container(field)?;
        let Target::Str = container.target else {
            return None;
        };
        let offset = container.index.find(key.as_bytes())? as usize;
        let buf = table.fbo()?;
        let (len, start) = crate::fbo::vector_layout(buf, offset, 1)?;
        std::str::from_utf8(&buf[start..start + len]).ok()
    }

    pub fn list(&self, table: &str, field: &str, key: &str) -> Option<List<'_>> {
        let table = self.table(table)?;
        let container = table.container(field)?;
        let Target::List(kind, name) = &container.target else {
            return None;
        };
        let class = match name {
            Some(name) => Some(self.class(name)?),
            None => None,
        };
        let offset = container.index.find(key.as_bytes())?;
        List::from_vector(table.fbo()?, offset as usize, *kind, class, &self.schema)
    }

    /// 按原始索引顺序保留字节键和重复项，跳过不可读记录，不含自定义内容。
    pub fn indexed_records<'a>(
        &'a self,
        table: &str,
        field: &str,
    ) -> impl Iterator<Item = (&'a [u8], Record<'a>)> {
        self.record_source(table, field)
            .into_iter()
            .flat_map(Records::iter)
    }

    /// 与 keys 一致的次序，保留未能解码的键。按偏移直接读行，不逐键二分回查。
    pub fn record_entries<'a>(
        &'a self,
        table: &str,
        field: &str,
    ) -> Option<impl Iterator<Item = (&'a str, Option<Record<'a>>)>> {
        let rows = self.record_source(table, field)?;
        let native = rows
            .index
            .entries()
            .map(move |(key, offset)| (key, rows.read(offset)));
        let custom = self
            .custom_rows(table, field)
            .map(move |(key, fields)| (key, Record::from_json(fields, rows.class, rows.schema)));
        Some(native.chain(custom))
    }

    pub fn records<'a>(
        &'a self,
        table: &str,
        field: &str,
    ) -> impl Iterator<Item = (&'a str, Record<'a>)> {
        self.record_entries(table, field)
            .into_iter()
            .flatten()
            .filter_map(|(key, row)| Some((key, row?)))
    }

    fn custom_rows<'a>(
        &'a self,
        table: &str,
        field: &str,
    ) -> impl Iterator<Item = (&'a str, &'a serde_json::Value)> {
        self.custom_content
            .as_ref()
            .and_then(|c| Some((c, c.rows(table, field)?)))
            .into_iter()
            .flat_map(|(content, rows)| {
                rows.iter()
                    .map(move |(key, &i)| (key.as_str(), &content.records()[i].fields))
            })
    }

    /// 索引不存在时返回 None，与索引中没有该键区分。
    pub fn contains_key(&self, table: &str, field: &str, key: &str) -> Option<bool> {
        let source = self.table(table)?.container(field)?;
        Some(
            source.contains(key)
                || self
                    .custom_content
                    .as_ref()
                    .is_some_and(|c| c.fields(table, field, key).is_some()),
        )
    }

    /// 基础键按索引顺序，自定义键按字典序追加。
    pub fn key_iter<'a>(
        &'a self,
        table: &str,
        field: &str,
    ) -> Option<impl Iterator<Item = &'a str>> {
        let index = &self.table(table)?.container(field)?.index;
        let native = index.entries().map(|(key, _)| key);
        let custom = self.custom_rows(table, field).map(|(key, _)| key);
        Some(native.chain(custom))
    }

    pub fn keys(&self, table: &str, field: &str) -> Option<Vec<String>> {
        Some(self.key_iter(table, field)?.map(str::to_owned).collect())
    }
}
