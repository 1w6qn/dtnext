use std::collections::BTreeSet;
use std::fmt::Write;

use super::*;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct QueryDef {
    values: Encoding,
    #[serde(default)]
    ordered: bool,
    fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "encoding", rename_all = "kebab-case", deny_unknown_fields)]
enum Encoding {
    Raw,
    Percent { max_value_bytes: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    wire: Option<String>,
    #[serde(rename = "type")]
    ty: Type,
    hex_digits: Option<usize>,
}

impl Field {
    fn wire(&self) -> &str {
        self.wire.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Type {
    String,
    I64,
    NonzeroU64,
}

impl QueryDef {
    pub(super) fn validate(&self, path: &str) -> Result<()> {
        if self.fields.is_empty() {
            bail!("empty query schema at {path}; use ignored input for a query-free binding");
        }
        let mut names = BTreeSet::new();
        let mut wires = BTreeSet::new();
        for field in &self.fields {
            if !validate::is_rust_ident(&field.name) || !names.insert(&field.name) {
                bail!("invalid or duplicate query field {} at {path}", field.name);
            }
            let wire = field.wire();
            if wire.is_empty() || wire.contains(['&', '=']) || !wires.insert(wire) {
                bail!("invalid or duplicate query key {wire:?} at {path}");
            }
            if let Some(digits) = field.hex_digits {
                if digits == 0 || field.ty != Type::String {
                    bail!("hex_digits requires a string field and a positive length at {path}");
                }
            }
        }
        Ok(())
    }

    fn render(&self, name: &str, out: &mut String) {
        writeln!(out, "    #[derive(Debug)]\n    pub struct {name} {{").unwrap();
        for field in &self.fields {
            let ty = match field.ty {
                Type::String => "String",
                Type::I64 => "i64",
                Type::NonzeroU64 => "std::num::NonZeroU64",
            };
            writeln!(out, "        pub {}: {ty},", field.name).unwrap();
        }
        writeln!(out, "    }}\n\n    impl {name} {{").unwrap();
        for field in &self.fields {
            if let Some(digits) = field.hex_digits {
                writeln!(
                    out,
                    "        pub fn valid_{}(value: &str) -> bool {{",
                    field.name
                )
                .unwrap();
                writeln!(out, "            value.len() == {digits} && value.bytes().all(|b| b.is_ascii_hexdigit())\n        }}\n").unwrap();
            }
        }
        out.push_str("        pub fn parse(raw: &str) -> Option<Self> {\n");
        let names: Vec<_> = self.fields.iter().map(|f| f.name.as_str()).collect();
        let wires: Vec<_> = self.fields.iter().map(Field::wire).collect();
        let encoding = match self.values {
            Encoding::Raw => "Encoding::Raw".to_owned(),
            Encoding::Percent { max_value_bytes } => {
                format!("Encoding::Percent {{ max_value_bytes: {max_value_bytes} }}")
            }
        };
        writeln!(
            out,
            "            let [{}] = fields(raw, {wires:?}, {}, {encoding})?;",
            names.join(", "),
            self.ordered
        )
        .unwrap();
        for field in &self.fields {
            if field.hex_digits.is_some() {
                writeln!(
                    out,
                    "            if !Self::valid_{0}(&{0}) {{ return None; }}",
                    field.name
                )
                .unwrap();
            }
        }
        out.push_str("            Some(Self {\n");
        for field in &self.fields {
            let conversion = match field.ty {
                Type::String => "into_owned()",
                Type::I64 | Type::NonzeroU64 => "parse().ok()?",
            };
            writeln!(out, "                {0}: {0}.{conversion},", field.name).unwrap();
        }
        out.push_str("            })\n        }\n    }\n\n");
    }
}

pub(super) fn render_queries(handlers: &[HandlerDecl], out: &mut String) {
    out.push_str("\n#[cfg(feature = \"routes\")]\npub mod query {\n    use crate::query::{fields, Encoding};\n\n");
    for handler in handlers {
        if let HandlerInput::Get(Some(query)) = &handler.input {
            query.render(&format!("{}Query", handler.variant), out);
        }
    }
    out.push_str("}\n");
}
