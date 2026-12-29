//! 字段 slot 是 vtable 的字节偏移量，从 4 开始，步长为 2。

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use anyhow::{bail, Context, Result};

mod layout;
pub mod spec;
pub use layout::resolve_table_layout;
pub use spec::FieldSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Integer {
    Signed(u8),
    Unsigned(u8),
}

impl Integer {
    pub fn width(self) -> usize {
        match self {
            Self::Signed(width) | Self::Unsigned(width) => width.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Str,
    Bool,
    F32,
    F64,
    Int(Integer),
    Table,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldType {
    Scalar(Kind),
    List(Kind),
    /// 外层向量的每个元素指向一张只有 slot 4 的包装表。
    NestedList(Kind),
}

impl FieldType {
    pub fn is_inline(self) -> bool {
        matches!(
            self,
            Self::Scalar(Kind::Bool | Kind::Int(_) | Kind::F32 | Kind::F64)
        )
    }

    pub fn is_integer(self) -> bool {
        matches!(self, Self::Scalar(Kind::Int(_)))
    }

    pub fn is_list(self) -> bool {
        matches!(self, Self::List(_) | Self::NestedList(_))
    }
}

pub fn is_key_value(ty: &str) -> bool {
    ty.starts_with("dict__") || ty.starts_with("kvp__")
}

impl FieldSpec {
    pub fn validate(&self, class: &str) -> Result<()> {
        anyhow::ensure!(
            !self.name.is_empty() && !self.ty.is_empty() && self.slot >= 4 && self.slot % 2 == 0,
            "invalid schema field {class}.{self:?}"
        );
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct SchemaField {
    pub name: String,
    pub ty: String,
    pub slot: usize,
    pub kind: FieldType,
    /// 单条记录或向量元素的类名。
    pub class: Option<String>,
}

impl SchemaField {
    pub fn element_type(&self) -> &str {
        element(&self.ty).1
    }

    pub fn is_dictionary(&self) -> bool {
        self.kind == FieldType::List(Kind::Table) && self.element_type().starts_with("dict__")
    }

    fn new(name: String, ty: String, slot: usize) -> Self {
        let (kind, class) = parse_kind(&ty);
        Self {
            name,
            ty,
            slot,
            kind,
            class,
        }
    }
}

#[derive(Debug)]
pub struct ClassDef {
    pub name: String,
    pub fields: Vec<SchemaField>,
    by_name: HashMap<String, usize>,
}

impl ClassDef {
    fn new(name: &str, mut fields: Vec<SchemaField>) -> Self {
        fields.sort_by_key(|field| field.slot);
        let by_name = fields
            .iter()
            .enumerate()
            .map(|(index, field)| (field.name.clone(), index))
            .collect();
        Self {
            name: name.into(),
            fields,
            by_name,
        }
    }

    pub fn field(&self, name: &str) -> Option<&SchemaField> {
        self.by_name.get(name).map(|&i| &self.fields[i])
    }
}

#[derive(Debug, Default)]
pub struct EnumDef {
    by_value: HashMap<i64, String>,
    by_name: BTreeMap<String, i64>,
}

impl EnumDef {
    pub fn name(&self, value: i64) -> Option<&str> {
        self.by_value.get(&value).map(String::as_str)
    }
}

#[derive(Debug, Default)]
pub struct Schema {
    classes: HashMap<String, ClassDef>,
    enums: HashMap<String, EnumDef>,
    declared_enum_count: usize,
}

pub type ClassSpecs = BTreeMap<String, Vec<FieldSpec>>;

impl spec::CollectionTables for ClassSpecs {
    fn define_collection(&mut self, name: String, fields: Vec<FieldSpec>) {
        self.entry(name).or_insert(fields);
    }
}

#[derive(Default, serde::Deserialize)]
pub(crate) struct SchemaDoc {
    version: u32,
    pub classes: ClassSpecs,
    #[serde(default)]
    enums: HashMap<String, BTreeMap<String, i64>>,
}

impl SchemaDoc {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let bytes =
            std::fs::read(path).with_context(|| format!("read schema {}", path.display()))?;
        Self::parse(&bytes).with_context(|| format!("parse schema {}", path.display()))
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        let doc: Self = serde_json::from_slice(bytes).context("schema json")?;
        if doc.version != 1 {
            bail!("unsupported schema version {}", doc.version);
        }
        Ok(doc)
    }

    pub(crate) fn compile(self) -> Result<Schema> {
        let mut schema = Schema::from_classes(self.classes)?;
        schema.declared_enum_count = self.enums.len();
        schema.enums.reserve(self.enums.len());
        for (name, mut by_name) in self.enums {
            if !crate::enums::retain_enum(&name, &mut by_name) {
                continue;
            }
            // 同值别名沿用按名称排序后最后一项的反查结果，正向查询保留所有名称。
            let by_value = by_name
                .iter()
                .map(|(key, &value)| (value, key.clone()))
                .collect();
            schema.enums.insert(name, EnumDef { by_value, by_name });
        }
        Ok(schema)
    }
}

impl Schema {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        SchemaDoc::parse(bytes)?.compile()
    }

    fn from_classes(definitions: ClassSpecs) -> Result<Self> {
        let mut classes = HashMap::with_capacity(definitions.len());
        for (name, fields) in definitions {
            let mut list = Vec::with_capacity(fields.len());
            for field in fields {
                field.validate(&name)?;
                list.push(SchemaField::new(field.name, field.ty, field.slot));
            }
            let class = ClassDef::new(&name, list);
            classes.insert(name, class);
        }
        Ok(Self {
            classes,
            ..Self::default()
        })
    }

    pub fn class(&self, name: &str) -> Option<&ClassDef> {
        self.classes.get(name)
    }

    pub fn class_count(&self) -> usize {
        self.classes.len()
    }

    pub fn enum_count(&self) -> usize {
        self.enums.len()
    }

    /// 发布清单记载磁盘上的定义数，包含运行时已剔除的类型。
    pub fn declared_enum_count(&self) -> usize {
        self.declared_enum_count
    }

    pub fn enum_name(&self, enum_name: &str, value: i64) -> Option<&str> {
        self.enums.get(enum_name)?.name(value)
    }

    pub fn enum_value(&self, enum_name: &str, member: &str) -> Option<i64> {
        self.enums.get(enum_name)?.by_name.get(member).copied()
    }
}

fn element(ty: &str) -> (fn(Kind) -> FieldType, &str) {
    if let Some(elem) = ty.strip_prefix("vec:list_") {
        (FieldType::NestedList, elem)
    } else if let Some(elem) = ty.strip_prefix("vec:").or_else(|| ty.strip_prefix("list_")) {
        (FieldType::List, elem)
    } else {
        (FieldType::Scalar, ty)
    }
}

/// 字典类名中的 list_ 只是名称的一部分。索引和嵌套访问都以 Value 字段声明为准。
pub fn parse_kind(ty: &str) -> (FieldType, Option<String>) {
    let (wrap, elem) = element(ty);
    let kind = match elem {
        "string" => Kind::Str,
        "bool" => Kind::Bool,
        "float" => Kind::F32,
        "double" => Kind::F64,
        "byte" | "int8" => Kind::Int(Integer::Signed(1)),
        "short" | "int16" => Kind::Int(Integer::Signed(2)),
        "int" | "enum" | "int32" => Kind::Int(Integer::Signed(4)),
        "long" | "int64" => Kind::Int(Integer::Signed(8)),
        "ubyte" | "uint8" => Kind::Int(Integer::Unsigned(1)),
        "ushort" | "uint16" => Kind::Int(Integer::Unsigned(2)),
        "uint" | "uint32" => Kind::Int(Integer::Unsigned(4)),
        "ulong" | "uint64" => Kind::Int(Integer::Unsigned(8)),
        _ if elem.starts_with("clz_") || elem.contains("__") => Kind::Table,
        _ => Kind::Unknown,
    };
    (wrap(kind), (kind == Kind::Table).then(|| elem.to_owned()))
}
