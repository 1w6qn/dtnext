use crate::prelude::*;
use crate::tables::UNIEQUIP_TABLE as TABLE;
const EQUIPS: &str = "EquipDict";

pub fn unlocked(entry: &impl JsonFields) -> bool {
    entry.field_i64("locked") == Some(0) || entry.field_bool("locked") == Some(false)
}

pub fn selectable(entry: &Value) -> bool {
    unlocked(entry) && (entry.field_i64("hide") == Some(0) || entry.field_bool("hide") == Some(false))
}

pub struct EquipInfo<'a> {
    pub id: String,
    pub char_id: &'a str,
    pub template_id: &'a str,
    pub show_phase: i64,
    pub unlock_phase: i64,
    pub unlock_level: i64,
}

impl<'a> EquipInfo<'a> {
    fn from_record(id: String, char_id: &'a str, row: Record<'a>) -> Option<Self> {
        Some(Self {
            id,
            char_id,
            template_id: row.nonempty_str("TmplId").unwrap_or(char_id),
            show_phase: row.enum_value("ShowEvolvePhase")?,
            unlock_phase: row.enum_value("UnlockEvolvePhase")?,
            unlock_level: row.i64("UnlockLevel")?,
        })
    }

    pub fn available_at(&self, phase: i64, level: i64) -> bool {
        phase >= self.show_phase && (phase, level) >= (self.unlock_phase, self.unlock_level)
    }

    pub fn free_unlock(&self) -> bool {
        self.unlock_phase <= 0 && self.unlock_level <= 0
    }
}

pub fn reconcile_profile(
    infos: &[EquipInfo<'_>],
    template: &str,
    phase: i64,
    existing: Option<&Map<String, Value>>,
    selected: Option<&str>,
) -> (Map<String, Value>, Option<String>) {
    let mut equips = existing.cloned().unwrap_or_default();
    let mut current = None;
    for info in infos {
        if info.template_id != template {
            equips.remove(&info.id);
            continue;
        }
        let mut entry = match equips.remove(&info.id) {
            Some(Value::Object(row)) => row,
            _ => Map::new(),
        };
        // 基础模组入职时即已解锁，但在 ShowEvolvePhase 前不显示也不装备。
        let visible = phase >= info.show_phase;
        let unlocked = info.free_unlock() || unlocked(&entry);
        entry.insert("hide".into(), i64::from(!visible).into());
        entry.insert("locked".into(), i64::from(!unlocked).into());
        entry.entry("level").or_insert_with(|| 1.into());
        if visible && unlocked && (selected == Some(info.id.as_str()) || (current.is_none() && info.free_unlock())) {
            current = Some(info.id.clone());
        }
        equips.insert(info.id.clone(), Value::Object(entry));
    }
    (equips, current)
}

pub fn lookup<'a>(package: &'a Package, id: &str) -> Option<(EquipInfo<'a>, Record<'a>)> {
    let row = package.record(TABLE, EQUIPS, id)?;
    let info = EquipInfo::from_record(id.to_owned(), row.str("CharId")?, row)?;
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
            Some((EquipInfo::from_record(id.to_owned(), owner, row)?, row))
        })
}
