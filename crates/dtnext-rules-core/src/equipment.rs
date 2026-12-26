use crate::prelude::*;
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
            template_id: row.nonempty_str("TmplId").unwrap_or(char_id),
            show_phase: row.i64("ShowEvolvePhase").unwrap_or(2),
            unlock_phase: row.i64_or_zero("UnlockEvolvePhase"),
            unlock_level: row.i64_or_zero("UnlockLevel"),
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
    equip_records(package, char_id).map(|(info, _)| info).collect()
}

pub fn equip_records<'a, 'b>(
    package: &'a Package, char_id: &'b str,
) -> impl Iterator<Item = (EquipInfo<'a>, Record<'a>)> + 'b
where
    'a: 'b,
{
    package.records(TABLE, EQUIPS)
        .filter_map(move |(id, row)| {
            let owner = row.str("CharId").filter(|owner| *owner == char_id)?;
            Some((EquipInfo::from_record(id.to_owned(), owner, row), row))
        })
}
