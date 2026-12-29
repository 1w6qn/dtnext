pub mod points;
pub mod text;

use crate::timeline::ActivationFlag;
use dtnext_rules_core::prelude::*;

pub(crate) use dtnext_rules_core::tables::BUILDING_TABLE;
const BUILDING_CHARS_CONTAINER: &str = "Chars";
pub(crate) const BUFFS_CONTAINER: &str = "Buffs";
pub const ACTIVITY_ROOM_EXCLUSION: ActivationFlag =
    ActivationFlag(&["building", "activityRoomExclusionAt"]);

pub const SKILL_DATA_FIXES: ActivationFlag = ActivationFlag(&["building", "skillDataFixesSince"]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SkillFamily<'a>(&'a str);

impl<'a> SkillFamily<'a> {
    pub fn of(buff_id: &'a str) -> Self {
        Self(buff_id.split_once('[').map_or(buff_id, |(family, _)| family))
    }

    pub fn as_str(self) -> &'a str {
        self.0
    }

    pub fn is(self, family: &str) -> bool {
        self.0 == family
    }
}

#[derive(Debug, Clone)]
pub struct ActiveBuff {
    pub buff_id: String,
    pub description: String,
    pub room_type: Option<i64>,
    pub cond_level: i64,
    pub cond_phase: i64,
    pub targets: Vec<String>,
}

impl ActiveBuff {
    pub fn family(&self) -> SkillFamily<'_> {
        SkillFamily::of(&self.buff_id)
    }
}

pub(crate) struct Operator {
    pub id: String,
    pub level: i64,
    pub phase: i64,
}

impl Operator {
    pub fn read(state: &mut PlayerState, key: &str) -> Option<Self> {
        let row = state.object_row(&["troop", "chars", key])?;
        Some(Self {
            id: row.get_str("charId")?.into_owned(),
            level: row.get_i64("level").unwrap_or(1),
            phase: row.get_i64("evolvePhase").unwrap_or_default(),
        })
    }

    pub fn buffs(&self, package: &Package, room: &str, dispersed: bool) -> Vec<ActiveBuff> {
        active_buffs(package, &self.id, self.level, self.phase, room, dispersed)
    }
}

pub fn active_buffs(
    package: &Package,
    char_id: &str,
    level: i64,
    evolve_phase: i64,
    room_type: &str,
    dispersed: bool,
) -> Vec<ActiveBuff> {
    let mut out = Vec::new();
    if dispersed {
        return out;
    }
    let room_flag = some_or!(crate::construction::room_type_flag(room_type), return out);
    let operator = some_or!(package.record(BUILDING_TABLE, BUILDING_CHARS_CONTAINER, char_id), return out);
    let slots = some_or!(operator.list("BuffChar"), return out);
    let load_buff = |(buff_id, (cond_phase, cond_level)): (&str, (i64, i64))| {
        let buff = package.record(BUILDING_TABLE, BUFFS_CONTAINER, buff_id)?;
        let buff_room = buff.enum_value("RoomType")?;
        if buff_room & room_flag == 0 {
            return None;
        }
        Some(ActiveBuff {
            buff_id: buff_id.to_owned(),
            description: buff.str("Description")?.to_owned(),
            room_type: Some(buff_room),
            cond_level,
            cond_phase,
            targets: dtnext_rules_core::str_list(&buff, "Targets"),
        })
    };

    for index in 0..slots.len() {
        let slot = some_or!(slots.table(index), continue);
        let data = some_or!(slot.list("BuffData"), continue);
        let rows = (0..data.len()).map(|index| {
            let item = data.table(index)?;
            let buff_id = item.str("BuffId")?;
            let condition = item.table("Cond")?;
            let cond_level = condition.i64("Level")?;
            let cond_phase = condition.enum_value("Phase")?;
            Some((buff_id, (cond_phase, cond_level)))
        }).collect::<Option<Vec<_>>>();
        let Some(rows) = rows else { continue };
        let selected = rows.into_iter()
            .filter(|&(_, condition)| condition <= (evolve_phase, level))
            .max_by_key(|&(_, condition)| condition);
        out.extend(selected.and_then(&load_buff));
    }
    out
}

pub fn buff_group_key(buff_id: &str) -> &str {
    SkillFamily::of(buff_id).as_str()
}
