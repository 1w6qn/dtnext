use anyhow::{Context, Result, ensure};

#[derive(Debug, Clone, serde::Deserialize, serde::Serialize)]
pub struct FieldSpec {
    pub name: String,
    pub slot: usize,
    #[serde(alias = "type")]
    pub ty: String,
}

impl FieldSpec {
    pub fn column(index: usize, name: impl Into<String>, ty: String) -> Self {
        Self {
            name: name.into(),
            slot: column_slot(index),
            ty,
        }
    }
}

pub fn column_slot(index: usize) -> usize {
    4 + 2 * index
}

pub fn field_name(name: &str) -> Result<String> {
    let mut chars = name.chars();
    let first = chars.next().context("empty schema field")?;
    Ok(first.to_uppercase().chain(chars).collect())
}

pub fn class_key(name: &str) -> String {
    format!("clz_{}", name.replace('.', "_"))
}

pub fn enum_key(name: &str) -> String {
    format!("enum__{}", name.replace('.', "_"))
}

/// C# 的 byte 无符号，表结构的 byte 有符号。
pub fn source_scalar(name: &str) -> Option<&'static str> {
    Some(match name {
        "string" | "System.String" => "string",
        "bool" | "System.Boolean" => "bool",
        "sbyte" | "System.SByte" => "byte",
        "byte" | "System.Byte" => "ubyte",
        "short" | "System.Int16" => "short",
        "ushort" | "System.UInt16" => "ushort",
        "int" | "System.Int32" => "int",
        "uint" | "System.UInt32" => "uint",
        "long" | "System.Int64" => "long",
        "ulong" | "System.UInt64" => "ulong",
        "float" | "System.Single" => "float",
        "double" | "System.Double" => "double",
        _ => return None,
    })
}

pub fn split_at_top_level_comma(text: &str) -> Result<(&str, Option<&str>)> {
    let mut depth = 0usize;
    for (i, ch) in text.char_indices() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.checked_sub(1).context("unbalanced generic type")?,
            ',' if depth == 0 => return Ok((text[..i].trim(), Some(text[i + 1..].trim()))),
            _ => {}
        }
    }
    ensure!(depth == 0, "unbalanced generic type");
    Ok((text.trim(), None))
}

pub trait CollectionTables {
    fn define_collection(&mut self, name: String, fields: Vec<FieldSpec>);

    fn vector(&mut self, item: String, nested: bool) -> String {
        let vector = format!("vec:{item}");
        if !nested {
            return vector;
        }
        let wrapper = format!("list_{item}");
        self.define_collection(wrapper.clone(), vec![FieldSpec::column(0, "Items", vector)]);
        wrapper
    }

    fn dictionary(&mut self, key: String, value: String, nested: bool) -> String {
        let pair = format!("dict__{key}__{value}");
        self.define_collection(
            pair.clone(),
            vec![
                FieldSpec::column(0, "Key", key),
                FieldSpec::column(1, "Value", value),
            ],
        );
        self.vector(pair, nested)
    }
}
