use dtnext_data::fbo::{field_pos, read_int, read_table, read_vec, root_table, string_bytes};
use dtnext_data::schema::{
    game_data_consts_slot_shift, is_inline_damage_type_dictionary, GAME_DATA_CONSTS_CLASS,
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::tables::TableSchema;
use dtnext_data::schema::FieldSpec as Field;

impl TableSchema {
    pub(super) fn resolve_game_data_consts_layout(&mut self, fbo: &[u8]) {
        if self.root != GAME_DATA_CONSTS_CLASS {
            return;
        }
        let Some(fields) = self.tables.get_mut(GAME_DATA_CONSTS_CLASS) else { return; };
        let Some(tail) = game_data_consts_slot_shift(fbo,
            fields.iter().map(|field| (field.name.as_str(), field.ty.as_str(), field.slot)),
        ) else { return; };
        for field in fields {
            if tail.contains(&field.slot) {
                field.slot += 2;
            }
        }
    }
}

pub fn load_schemas(dir: &Path) -> Result<BTreeMap<String, TableSchema>> {
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in
        std::fs::read_dir(dir).with_context(|| format!("read schema dir {}", dir.display()))?
    {
        let path = entry?.path();
        if path.extension().and_then(|e| e.to_str()) == Some("json") {
            paths.push(path);
        }
    }
    paths.sort();

    let mut out = BTreeMap::new();
    for path in paths {
        let name = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .with_context(|| format!("invalid schema file name {}", path.display()))?;
        let bytes = std::fs::read(&path).with_context(|| format!("read schema {}", path.display()))?;
        let schema: TableSchema = dtnext_json::from_slice(&bytes)
            .with_context(|| format!("parse schema {}", path.display()))?;
        for (class, fields) in &schema.tables {
            for field in fields {
                field.validate(class).with_context(|| format!("schema {name}"))?;
            }
        }
        out.insert(name.to_owned(), schema);
    }
    Ok(out)
}

/// 同名类或枚举可能跨表冲突，按 schema 文件名排序后取首份定义。
pub fn write_schema_json(
    schemas: &BTreeMap<String, TableSchema>,
    out_path: &Path,
) -> Result<(usize, usize)> {
    let mut classes: BTreeMap<&str, &Vec<Field>> = BTreeMap::new();
    let mut enums = BTreeMap::new();
    for schema in schemas.values() {
        for (class, fields) in &schema.tables {
            classes.entry(class.as_str()).or_insert(fields);
        }
        for (name, members) in &schema.enums {
            enums.entry(name.as_str()).or_insert_with(|| {
                let mut members = members.clone();
                dtnext_data::enums::normalize(name, &mut members);
                members
            });
        }
    }

    #[derive(serde::Serialize)]
    struct SchemaDoc<'a> {
        classes: BTreeMap<&'a str, &'a Vec<Field>>,
        enums: BTreeMap<&'a str, BTreeMap<String, i64>>,
        version: u32,
    }
    let doc = SchemaDoc { classes, enums, version: 1 };
    std::fs::write(out_path, serde_json::to_vec(&doc)?)
        .with_context(|| format!("write schema json {}", out_path.display()))?;
    Ok((doc.classes.len(), doc.enums.len()))
}

fn index_string(buf: &[u8], offset: usize) -> Option<String> {
    Some(String::from_utf8_lossy(string_bytes(buf, offset)?).into_owned())
}

#[derive(Clone, Copy)]
#[repr(u8)]
pub enum KeyKind {
    U32 = 0,
    Utf8 = 1,
}

impl KeyKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::U32 => "u32",
            Self::Utf8 => "utf8",
        }
    }
}

pub struct Container {
    pub field: String,
    pub key_kind: KeyKind,
    pub value_type: String,
    /// 值表或记录表相对 FBO 起点的绝对字节偏移。
    pub record_offsets: Vec<u32>,
    pub keys: Vec<Vec<u8>>,
}

fn record_key_fields(fields: &[Field]) -> Vec<&Field> {
    let mut candidates: Vec<&Field> = fields.iter().filter(|f| f.ty == "string").collect();
    // 同优先级沿用 schema 声明顺序。
    candidates.sort_by_key(|f| !f.name.to_ascii_lowercase().ends_with("id"));
    candidates
}

fn key_from_record(buf: &[u8], record_pos: usize, candidates: &[&Field]) -> Option<String> {
    candidates.iter().find_map(|field| {
        let offset = field_pos(buf, record_pos, field.slot)?;
        index_string(buf, offset).filter(|key| !key.is_empty())
    })
}

pub fn build_containers(fbo: &[u8], schema: &TableSchema) -> Result<Vec<Container>> {
    let root_pos = root_table(fbo).context("invalid FBO root table")?;
    let root_fields = schema
        .tables
        .get(&schema.root)
        .with_context(|| format!("schema root {} not found", schema.root))?;

    let mut out = Vec::new();
    for field in root_fields {
        let Some(ty) = field.ty.strip_prefix("vec:") else {
            continue;
        };
        if schema.root == GAME_DATA_CONSTS_CLASS && is_inline_damage_type_dictionary(&field.name, ty) {
            continue;
        }
        let is_dict = ty.starts_with("dict__") || ty.starts_with("kvp__");
        let is_record_vec = ty.starts_with("clz_");
        if !is_dict && !is_record_vec {
            continue;
        }
        let Some(field_off) = field_pos(fbo, root_pos, field.slot) else {
            continue;
        };
        let (len, base) = read_vec(fbo, field_off)
            .with_context(|| format!("invalid vector {}", field.name))?;
        ensure!(len <= (fbo.len() - base) / 4, "truncated vector {}", field.name);

        let mut records = Vec::new();
        let fields = schema.tables.get(ty)
            .with_context(|| format!("{} references missing schema class {ty}", field.name))?;
        let (dict_fields, key_kind, candidates) = if is_dict {
            let key = fields.iter().find(|f| f.name == "Key")
                .with_context(|| format!("{ty} has no Key"))?;
            let value = fields.iter().find(|f| f.name == "Value")
                .with_context(|| format!("{ty} has no Value"))?;
            let kind = match key.ty.as_str() {
                "string" => KeyKind::Utf8,
                "int" | "enum" => KeyKind::U32,
                _ => continue,
            };
            (Some((key, value)), kind, Vec::new())
        } else {
            (None, KeyKind::Utf8, record_key_fields(fields))
        };

        for i in 0..len {
            let Some(elem_pos) = read_table(fbo, base + 4 * i) else {
                continue;
            };
            if let Some((kf, vf)) = dict_fields {
                let Some(key_off) = field_pos(fbo, elem_pos, kf.slot) else {
                    continue;
                };
                let Some(key) = (match key_kind {
                    KeyKind::Utf8 => index_string(fbo, key_off),
                    KeyKind::U32 => read_int(fbo, key_off, 4).map(|n| n.to_string()),
                }) else {
                    continue;
                };
                let Some(value_off) = field_pos(fbo, elem_pos, vf.slot) else {
                    continue;
                };
                let Some(record_pos) = read_table(fbo, value_off) else {
                    continue;
                };
                records.push((key.into_bytes(), record_pos as u32));
            } else {
                let Some(key) = key_from_record(fbo, elem_pos, &candidates) else {
                    continue;
                };
                records.push((key.into_bytes(), elem_pos as u32));
            }
        }

        records.sort_by(|(a, _), (b, _)| a.cmp(b));
        let (keys, record_offsets) = records.into_iter().unzip();

        out.push(Container {
            field: field.name.clone(),
            key_kind,
            value_type: ty.to_string(),
            record_offsets,
            keys,
        });
    }
    Ok(out)
}

pub fn write_index(container: &Container, fbo_len: usize, out_path: &Path) -> Result<()> {
    let bytes = dtnext_data::index::encode_index(
        &container.keys,
        &container.record_offsets,
        container.key_kind as u8,
        fbo_len as u64,
    )?;
    std::fs::write(out_path, bytes)?;
    Ok(())
}
