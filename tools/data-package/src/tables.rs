use std::collections::{BTreeMap, HashMap};

#[derive(serde::Deserialize)]
pub(crate) struct TableSchema {
    pub root: String,
    pub tables: dtnext_data::schema::ClassSpecs,
    #[serde(default)]
    pub enums: HashMap<String, BTreeMap<String, i64>>,
}

pub(crate) use dtnext_data::tables::TABLE_NAMES;

pub(crate) fn canonical_table(name: &str) -> Option<&'static str> {
    if !name.is_ascii() {
        return None;
    }
    const HEX_SUFFIX_LEN: usize = 6;
    let base = if name.len() > HEX_SUFFIX_LEN {
        let (table, suffix) = name.split_at(name.len() - HEX_SUFFIX_LEN);
        if suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
            table
        } else {
            name
        }
    } else {
        name
    };
    TABLE_NAMES.iter().find(|t| **t == base).copied()
}
