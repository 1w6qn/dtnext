//! 干员模组目录与解锁条件。

use dtnext_data::{Package, Record};

use crate::tables::UNIEQUIP_TABLE as TABLE;
const EQUIPS: &str = "EquipDict";

pub struct EquipInfo<'a> {
    pub id: String,
    pub char_id: &'a str,
    pub template_id: &'a str,
    pub show_phase: i64,
    pub unlock_phase: i64,
    pub unlock_level: i64,
}

impl<'a> EquipInfo<'a> {
    fn from_record(id: String, char_id: &'a str, row: Record<'a>) -> Self {
        Self {
            id,
            char_id,
            template_id: row.str("TmplId").filter(|id| !id.is_empty()).unwrap_or(char_id),
            show_phase: row.i64("ShowEvolvePhase").unwrap_or(2),
            unlock_phase: row.i64("UnlockEvolvePhase").unwrap_or(0),
            unlock_level: row.i64("UnlockLevel").unwrap_or(0),
        }
    }

    pub fn free_unlock(&self) -> bool {
        self.unlock_phase <= 0 && self.unlock_level <= 0
    }
}

pub fn lookup<'a>(package: &'a Package, id: &str) -> Option<(EquipInfo<'a>, Record<'a>)> {
    let row = package.record(TABLE, EQUIPS, id)?;
    let info = EquipInfo::from_record(id.to_owned(), row.str("CharId")?, row);
    Some((info, row))
}

pub fn char_equips<'a>(package: &'a Package, char_id: &str) -> Vec<EquipInfo<'a>> {
    let keys = package.keys(TABLE, EQUIPS).unwrap_or_default();
    keys.into_iter()
        .filter_map(|id| {
            let row = package.record(TABLE, EQUIPS, &id)?;
            let owner = row.str("CharId").filter(|owner| *owner == char_id)?;
            Some(EquipInfo::from_record(id, owner, row))
        })
        .collect()
}
