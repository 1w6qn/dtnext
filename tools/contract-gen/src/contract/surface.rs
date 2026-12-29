use super::*;

#[derive(Debug, Deserialize)]
pub(super) struct SurfaceFile {
    #[serde(default)]
    pub(super) version: u32,
    #[serde(default)]
    pub(super) source: String,
    #[serde(default)]
    pub(super) codes: Vec<SurfaceCodeDef>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct SurfaceCodeDef {
    pub(super) code: String,
    pub(super) path: String,
    /// 原始字面量：可能无前导 /、带尾随空格（归一化前的证据）。
    #[serde(default)]
    pub(super) raw_path: String,
    #[serde(rename = "match", default)]
    _kind: SurfaceKind,
    #[serde(rename = "refs", default)]
    _refs: u32,
    #[serde(default)]
    pub(super) note: String,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum SurfaceKind {
    #[default]
    Exact,
    Segment,
    Loose,
    Missing,
}

pub(super) struct SurfaceRow {
    pub(super) code: String,
    pub(super) path: String,
    pub(super) implemented: bool,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct TypeMapFile {
    #[serde(default)]
    pub(super) version: u32,
    #[serde(default)]
    pub(super) source: String,
    #[serde(default)]
    pub(super) stats: TypeMapStats,
    #[serde(default)]
    pub(super) mappings: Vec<TypeMapEntry>,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct TypeMapStats {
    #[serde(default)]
    pub(super) files: usize,
    #[serde(default)]
    pub(super) classes: usize,
    #[serde(default)]
    pub(super) both: usize,
    #[serde(default)]
    pub(super) unmatched: usize,
    #[serde(default)]
    pub(super) bind_pairs: usize,
    #[serde(default)]
    pub(super) bind_hits: usize,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct TypeMapEntry {
    pub(super) path: String,
    #[serde(default)]
    pub(super) request: Option<TypeRefDef>,
    #[serde(default)]
    pub(super) response: Option<TypeRefDef>,
    #[serde(default)]
    pub(super) envelope: String,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct TypeRefDef {
    pub(super) class: String,
    #[serde(default)]
    pub(super) confidence: String,
    #[serde(rename = "base", default)]
    _base: Option<String>,
    #[serde(default)]
    pub(super) fields: Vec<FieldInfoDef>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct FieldInfoDef {
    pub(super) name: String,
    #[serde(default)]
    pub(super) ty: String,
}
