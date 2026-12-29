use super::*;

#[derive(Debug, Clone, Deserialize)]
pub(super) struct BodyDef {
    pub(super) mode: GenBodyMode,
    #[serde(default)]
    pub(super) fields: Vec<FieldDef>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct FieldDef {
    pub(super) name: String,
    /// JSON 线名：第一个是主名，其余是客户端版本差异的兼容别名。
    pub(super) wire: Vec<String>,
    pub(super) ty: FieldTy,
    #[serde(default)]
    pub(super) required: bool,
    #[serde(default)]
    pub(super) read: FieldRead,
    #[serde(default)]
    pub(super) command: CommandField,
    /// client（默认，必须是客户端类字段）| compat（客户端类没有该字段，为兼容其它客户端保留）。
    #[serde(default)]
    pub(super) source: Option<String>,
    #[serde(default)]
    pub(super) check: Option<CheckDef>,
}

impl FieldDef {
    pub(super) fn command_type(&self) -> String {
        let required = match self.command.via {
            CommandRead::Parse => return "i64".into(),
            CommandRead::NonZero => return "bool".into(),
            CommandRead::NonNull => return "Option<serde_json::Value>".into(),
            CommandRead::OrDefault | CommandRead::Required => true,
            _ => self.required && self.ty != FieldTy::StringOrNull,
        };
        let ty = match self.ty {
            FieldTy::String | FieldTy::StringOrInteger | FieldTy::StringOrNumber
            | FieldTy::StringOrNull => "String",
            FieldTy::I64 => "i64",
            FieldTy::Bool => "bool",
            FieldTy::I64List => "Vec<i64>",
            FieldTy::StringList => "Vec<String>",
            FieldTy::I64Items => "Vec<Option<i64>>",
            FieldTy::StringItems => "Vec<Option<String>>",
            FieldTy::Json => return "serde_json::Value".into(),
        };
        if required { ty.to_owned() } else { format!("Option<{ty}>") }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum FieldRead {
    #[default]
    Validate,
    Project,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct CommandField {
    pub name: Option<String>,
    pub or: Option<String>,
    #[serde(default)]
    pub via: CommandRead,
}

impl CommandField {
    pub(super) fn argument(&self, source: &str) -> Option<String> {
        let target = self.name.as_deref().unwrap_or(source);
        match self.via {
            CommandRead::Skip => None,
            CommandRead::Direct if target == source && self.or.is_none() => Some(source.to_owned()),
            via => {
                let alt = self.or.as_ref().map(|name| format!(", {name}")).unwrap_or_default();
                Some(format!("{target}: {via:?}({source}{alt})"))
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum CommandRead {
    #[default]
    Direct,
    Decode,
    DecodeOrDefault,
    OrDefault,
    Required,
    Parse,
    NonNull,
    NonZero,
    Into,
    TryInto,
    Skip,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum JsonShape {
    Object,
    Array,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub(super) struct CheckDef {
    pub(super) shape: Option<JsonShape>,
    #[serde(default)]
    pub(super) min: Option<i64>,
    #[serde(default)]
    pub(super) max: Option<i64>,
    #[serde(default)]
    pub(super) non_empty: Option<bool>,
    #[serde(default)]
    pub(super) len_max: Option<usize>,
}

impl CheckDef {
    pub(super) fn has_integer_bounds(&self) -> bool {
        self.min.is_some() || self.max.is_some()
    }
    pub(super) fn has_string_bounds(&self) -> bool {
        self.non_empty.is_some() || self.len_max.is_some()
    }
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct ResponseFieldDef {
    // 缺省由调用方传值。显式 null 对 optional-json 表示省略该字段。
    #[serde(default, deserialize_with = "fixed_value")]
    pub(super) fixed: Option<Value>,
    /// 生成函数参数名（snake_case，delta 字段除外）；默认同时是 JSON 顶层字段名。
    pub(super) name: String,
    /// JSON 顶层字段名；与参数名不同时用它（例如 Rust 关键字 "box"）。
    #[serde(default)]
    pub(super) wire: Option<String>,
    pub(super) kind: RespKind,
    /// client（默认，必须是客户端响应类字段）| compat（客户端类没有、为兼容保留）。
    #[serde(default)]
    pub(super) source: Option<String>,
}

fn fixed_value<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(input).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum RespKind {
    I64,
    Bool,
    Json,
    OptionalJson,
    Delta,
}

impl RespKind {
    pub(super) fn parameter_type(self) -> &'static str {
        match self {
            Self::I64 => "i64",
            Self::Bool => "bool",
            Self::Json | Self::Delta => "&[u8]",
            Self::OptionalJson => "Option<&[u8]>",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum GenBodyMode {
    Lenient,
    NullableObject,
    OptionalObject,
    StrictObject,
    JsonObject,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum FieldTy {
    String,
    StringOrNull,
    StringOrNumber,
    StringOrInteger,
    I64,
    I64List,
    StringList,
    I64Items,
    StringItems,
    Json,
    Bool,
}

impl FieldTy {
    pub(super) fn projection(self) -> Option<&'static str> {
        match self {
            Self::String => Some("project_string"),
            Self::I64 => Some("project_i64"),
            Self::I64List => Some("project_i64_list"),
            Self::I64Items => Some("project_i64_items"),
            Self::StringItems => Some("project_string_items"),
            _ => None,
        }
    }
    pub(super) fn accessor(self, required: bool) -> &'static str {
        match (self, required) {
            (Self::String | Self::StringOrNull, false) => "string",
            (Self::String, true) => "required_string",
            (Self::StringOrNull, true) => "required_nullable_string",
            (Self::StringOrInteger, false) => "string_or_integer",
            (Self::StringOrInteger, true) => "required_string_or_integer",
            (Self::StringOrNumber, false) => "string_or_number",
            (Self::StringOrNumber, true) => "required_string",
            (Self::I64, false) => "i64",
            (Self::I64, true) => "required_i64",
            (Self::I64List, false) => "i64_list",
            (Self::I64List, true) => "required_i64_list",
            (Self::StringList, false) => "string_list",
            (Self::StringList, true) => "required_string_list",
            (Self::Json, false) => "json",
            (Self::Json, true) => "required_json",
            (Self::Bool, false) => "bool",
            (Self::Bool, true) => "required_bool",
            (Self::I64Items | Self::StringItems, _) => {
                unreachable!("item projections have their own reader")
            }
        }
    }
}
