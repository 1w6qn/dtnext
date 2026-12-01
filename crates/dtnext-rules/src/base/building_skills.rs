//! Active skill selection shared by facility-specific evaluators.

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::RuleError;
use dtnext_data::Package;
use dtnext_state::PlayerState;

pub(crate) const BUILDING_TABLE: &str = "building_data";
const CHARS_CONTAINER: &str = "Chars";
pub(crate) const BUFFS_CONTAINER: &str = "Buffs";
const ACTIVITY_ROOM_EXCLUSION: &[&str] = &["building", "activityRoomExclusionAt"];

const SKILL_DATA_FIXES: &[&str] = &["building", "skillDataFixesSince"];

pub fn skill_data_fixes_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, SKILL_DATA_FIXES).is_some()
}

pub fn enable_skill_data_fixes(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    ext_set_i64(state, SKILL_DATA_FIXES, now)?;
    Ok(())
}

pub fn activity_room_exclusion_enabled(state: &mut PlayerState) -> bool {
    ext_get_i64(state, ACTIVITY_ROOM_EXCLUSION).is_some()
}

pub fn enable_activity_room_exclusion(
    state: &mut PlayerState,
    now: i64,
) -> Result<(), RuleError> {
    ext_set_i64(state, ACTIVITY_ROOM_EXCLUSION, now)?;
    Ok(())
}

/// Normalized family name shared by all level rows of one skill.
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

/// A content-package skill row after operator level and room eligibility are resolved.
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

/// Return all unlocked skill rows matching the operator's current facility.
pub fn active_buffs(
    package: &Package,
    char_id: &str,
    level: i64,
    evolve_phase: i64,
    room_type: &str,
    dispersed: bool,
) -> Vec<ActiveBuff> {
    active_buffs_with_slot_selection(
        package,
        char_id,
        level,
        evolve_phase,
        room_type,
        dispersed,
        false,
    )
}

/// Select the highest unlocked row in each skill slot when the elapsed clock is active.
pub(crate) fn active_buffs_with_slot_selection(
    package: &Package,
    char_id: &str,
    level: i64,
    evolve_phase: i64,
    room_type: &str,
    dispersed: bool,
    highest_per_slot: bool,
) -> Vec<ActiveBuff> {
    let mut out = Vec::new();
    if dispersed {
        return out;
    }
    let Some(operator) = package.record(BUILDING_TABLE, CHARS_CONTAINER, char_id) else {
        return out;
    };
    let Some(slots) = operator.list("BuffChar") else {
        return out;
    };
    let load_buff = |(buff_id, (cond_phase, cond_level)): (&str, (i64, i64))| {
        let buff = package.record(BUILDING_TABLE, BUFFS_CONTAINER, buff_id)?;
        let buff_room = buff_room_type(&buff);
        if buff_room.is_some_and(|flags| !room_type_matches(flags, room_type)) {
            return None;
        }
        let mut targets = Vec::new();
        if let Some(list) = buff.list("Targets") {
            for index in 0..list.len() {
                if let Some(target) = list.str(index) {
                    targets.push(target.to_owned());
                }
            }
        }
        Some(ActiveBuff {
            buff_id: buff_id.to_owned(),
            description: buff.str("Description").unwrap_or_default().to_owned(),
            room_type: buff_room,
            cond_level,
            cond_phase,
            targets,
        })
    };

    for index in 0..slots.len() {
        let Some(slot) = slots.table(index) else {
            continue;
        };
        let Some(data) = slot.list("BuffData") else {
            continue;
        };
        let rows = (0..data.len()).filter_map(|index| {
            let item = data.table(index)?;
            let buff_id = item.str("BuffId")?;
            let (cond_level, cond_phase) = item.table("Cond").map_or((0, 0), |condition| {
                (
                    condition.i64("Level").unwrap_or(0),
                    condition.i64("Phase").unwrap_or(0),
                )
            });
            Some((buff_id, (cond_phase, cond_level)))
        });
        if highest_per_slot {
            let selected = rows
                .filter(|&(_, condition)| condition <= (evolve_phase, level))
                .max_by_key(|&(_, condition)| condition);
            out.extend(selected.and_then(&load_buff));
        } else {
            out.extend(
                rows.filter(|&(_, (cond_phase, cond_level))| {
                    evolve_phase >= cond_phase && level >= cond_level
                })
                .filter_map(&load_buff),
            );
        }
    }
    out
}

fn buff_room_type(record: &dtnext_data::Record<'_>) -> Option<i64> {
    record
        .i64("RoomType")
        .or_else(|| record.str("RoomType").and_then(room_flag_of))
}

fn room_type_matches(flags: i64, room_type: &str) -> bool {
    if flags <= 0 {
        return true;
    }
    let Some(flag) = room_flag_of(room_type) else {
        return false;
    };
    flags == flag || flags & flag != 0
}

pub fn room_flag_of(room_type: &str) -> Option<i64> {
    const ROOM_TYPES: &[(i64, &str)] = &[
        (1, "CONTROL"),
        (2, "POWER"),
        (4, "MANUFACTURE"),
        (8, "SHOP"),
        (16, "DORMITORY"),
        (32, "MEETING"),
        (64, "HIRE"),
        (128, "ELEVATOR"),
        (256, "CORRIDOR"),
        (512, "TRADING"),
        (1024, "WORKSHOP"),
        (2048, "TRAINING"),
        (4096, "PRIVATE"),
        (8192, "RECYCLE"),
    ];
    ROOM_TYPES
        .iter()
        .find(|(_, name)| *name == room_type)
        .map(|(flag, _)| *flag)
}

pub fn normalize_room_type(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(flag) = trimmed.parse::<i64>() {
        return room_type_of_flag(flag).unwrap_or_default().to_owned();
    }
    trimmed.to_ascii_uppercase()
}

fn room_type_of_flag(flag: i64) -> Option<&'static str> {
    const ROOM_TYPES: &[(i64, &str)] = &[
        (1, "CONTROL"),
        (2, "POWER"),
        (4, "MANUFACTURE"),
        (8, "SHOP"),
        (16, "DORMITORY"),
        (32, "MEETING"),
        (64, "HIRE"),
        (128, "ELEVATOR"),
        (256, "CORRIDOR"),
        (512, "TRADING"),
        (1024, "WORKSHOP"),
        (2048, "TRAINING"),
        (4096, "PRIVATE"),
        (8192, "RECYCLE"),
    ];
    ROOM_TYPES
        .iter()
        .find(|(value, _)| *value == flag)
        .map(|(_, name)| *name)
}

/// Compatibility helper for existing facility evaluators.
pub fn buff_group_key(buff_id: &str) -> &str {
    SkillFamily::of(buff_id).as_str()
}
