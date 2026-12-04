use std::collections::BTreeMap;

use dtnext_data::{Package, Record};

use crate::roster::Operator;

pub enum CharacterForm {
    Base,
    Current,
}

pub fn character<'a>(pkg: &'a Package, op: &Operator, form: CharacterForm) -> Option<Record<'a>> {
    if let CharacterForm::Current = form {
        if let Some(id) = op.tmpl_id.as_deref().filter(|id| *id != op.char_id) {
            return pkg.record("char_patch_table", "PatchChars", id);
        }
    }
    pkg.record("character_table", "Characters", &op.char_id)
}

pub fn skill_level<'a>(pkg: &'a Package, id: &str, level: i32) -> Option<Record<'a>> {
    let index = usize::try_from(level).ok()?.checked_sub(1)?;
    pkg.record("skill_table", "Skills", id)?
        .list("Levels")?
        .table(index)
}

pub fn selected_skill<'a>(pkg: &'a Package, op: &Operator) -> Option<Record<'a>> {
    skill_level(pkg, op.skill_id.as_deref()?, op.skill_level)
}

pub fn unlocked<'a>(bundle: Option<Record<'a>>, op: &Operator) -> Option<Record<'a>> {
    let rows = bundle?.list("Candidates")?;
    (0..rows.len())
        .rev()
        .filter_map(|i| rows.table(i))
        .find(|row| {
            let cond = row.table("UnlockCondition");
            let phase = cond.and_then(|c| c.i64("Phase")).unwrap_or(0);
            let level = cond.and_then(|c| c.i64("Level")).unwrap_or(1);
            (i64::from(op.phase), i64::from(op.level)) >= (phase, level)
                && i64::from(op.potential_rank) >= row.i64("RequiredPotentialRank").unwrap_or(0)
        })
}

pub fn blackboard_entries<'a>(
    row: Option<Record<'a>>,
    field: &str,
) -> impl Iterator<Item = (&'a str, Option<f64>)> {
    row.and_then(|row| row.list(field))
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |i| list.table(i)))
        .filter_map(|entry| Some((entry.str("Key")?, entry.f32("Value").map(f64::from))))
}

pub fn blackboard(row: Option<Record<'_>>) -> BTreeMap<&str, f64> {
    blackboard_entries(row, "Blackboard")
        .filter_map(|(key, value)| Some((key, value?)))
        .collect()
}

pub fn first_blackboard_value(row: Option<Record<'_>>, key: &str) -> Option<f64> {
    blackboard_entries(row, "Blackboard")
        .find(|(k, _)| *k == key)
        .map(|(_, value)| value.unwrap_or_default())
}
