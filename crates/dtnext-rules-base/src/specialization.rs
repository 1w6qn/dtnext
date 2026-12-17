use dtnext_data::Package;

pub use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, PROFESSION_ENUM};
use dtnext_rules_core::character::{CHAR_PATCH_TABLE, profession_from_mask};

/// 干员职业名（CharacterData.Profession → WARRIOR / PIONEER ...）。
pub fn char_profession(package: &Package, char_id: &str, bit_mask: bool) -> Option<String> {
    let record = package
        .record(CHAR_PATCH_TABLE, "PatchChars", char_id)
        .or_else(|| package.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id))?;
    let value = record.i64("Profession").unwrap_or(0);
    let name = if bit_mask {
        profession_from_mask(package, value)
    } else {
        package.enum_name(PROFESSION_ENUM, value)
    };
    name.map(str::to_string)
}
