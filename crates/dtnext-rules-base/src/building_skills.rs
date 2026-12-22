use crate::building_timeline::ActivationFlag;
use dtnext_rules_core::prelude::*;

pub(crate) use dtnext_rules_core::tables::BUILDING_TABLE;
const CHARS_CONTAINER: &str = "Chars";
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

    pub fn buffs(&self, package: &Package, room: &str, dispersed: bool, highest: bool) -> Vec<ActiveBuff> {
        active_buffs_with_slot_selection(package, &self.id, self.level, self.phase, room, dispersed, highest)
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

pub fn active_buffs_with_slot_selection(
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
    let operator = some_or!(package.record(BUILDING_TABLE, CHARS_CONTAINER, char_id), return out);
    let slots = some_or!(operator.list("BuffChar"), return out);
    let load_buff = |(buff_id, (cond_phase, cond_level)): (&str, (i64, i64))| {
        let buff = package.record(BUILDING_TABLE, BUFFS_CONTAINER, buff_id)?;
        let buff_room = buff_room_type(&buff);
        if buff_room.is_some_and(|flags| !room_type_matches(flags, room_type)) {
            return None;
        }
        Some(ActiveBuff {
            buff_id: buff_id.to_owned(),
            description: buff.str("Description").unwrap_or_default().to_owned(),
            room_type: buff_room,
            cond_level,
            cond_phase,
            targets: dtnext_rules_core::str_list(&buff, "Targets"),
        })
    };

    for index in 0..slots.len() {
        let slot = some_or!(slots.table(index), continue);
        let data = some_or!(slot.list("BuffData"), continue);
        let rows = (0..data.len()).filter_map(|index| {
            let item = data.table(index)?;
            let buff_id = item.str("BuffId")?;
            let (cond_level, cond_phase) = item.table("Cond").map_or((0, 0), |condition| {
                (
                    condition.i64_or_zero("Level"),
                    condition.i64_or_zero("Phase"),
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
        .or_else(|| record.str("RoomType").and_then(crate::construction::room_type_flag))
}

fn room_type_matches(flags: i64, room_type: &str) -> bool {
    if flags <= 0 {
        return true;
    }
    let flag = some_or!(crate::construction::room_type_flag(room_type), return false);
    flags == flag || flags & flag != 0
}

pub fn buff_group_key(buff_id: &str) -> &str {
    SkillFamily::of(buff_id).as_str()
}

pub mod skill_text {
    use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, GAME_DATA_TABLE};
    use dtnext_data::Package;

    pub(crate) struct SkillValue<'a> {
        pub kind: &'a str,
        pub raw: &'a str,
        pub end: usize,
    }

    pub(crate) fn skill_values(text: &str, from: usize) -> impl Iterator<Item = SkillValue<'_>> {
        text[from..].match_indices("<@cc.").filter_map(move |(pos, marker)| {
            let (kind, tail) = text[from + pos + marker.len()..].split_once('>')?;
            let (raw, _) = tail.split_once('<')?;
            Some(SkillValue { kind, raw: raw.trim(), end: text.len() - tail.len() + raw.len() })
        })
    }

    pub(crate) fn stat_values(text: &str, from: usize) -> impl Iterator<Item = SkillValue<'_>> {
        skill_values(text, from).filter(|value| matches!(value.kind, "vup" | "vdown"))
    }

    pub(crate) fn percentages(text: &str) -> impl Iterator<Item = f64> + '_ {
        stat_values(text, 0)
            .filter_map(|tag| tag.raw.strip_suffix('%')?.trim().parse::<f64>().ok())
            .map(|value| value / 100.0)
    }

    pub(crate) fn cc_terms(mut text: &str) -> impl Iterator<Item = &str> {
        std::iter::from_fn(move || {
            let (_, tail) = text.split_once("<$cc.")?;
            let (term, rest) = tail.split_once('>')?;
            text = rest;
            Some(term)
        })
    }

    pub fn number_after(text: &str, anchor: &str) -> Option<i64> {
        let (_, rest) = text.split_once(anchor)?;
        let digits = rest.trim_start_matches(|ch: char| !ch.is_ascii_digit());
        let end = digits
            .find(|ch: char| !ch.is_ascii_digit())
            .unwrap_or(digits.len());
        digits[..end].parse().ok()
    }

    pub fn first_signed_number(text: &str) -> Option<i64> {
        let numeric = |ch: char| ch == '+' || ch == '-' || ch.is_ascii_digit();
        let tail = &text[text.find(numeric)?..];
        let end = tail.find(|ch| !numeric(ch)).unwrap_or(tail.len());
        tail[..end].parse().ok()
    }

    /// 名字前可能再包一层 `<$cc.*>` 标签。
    pub fn keyword_texts(mut description: &str) -> impl Iterator<Item = &str> {
        std::iter::from_fn(move || {
            let (_, tail) = description.split_once("<@cc.kw>")?;
            let (raw, rest) = tail.split_once("</>")?;
            description = rest;
            raw.rsplit('>').next()
        })
    }

    pub fn keyword_after<'a>(description: &'a str, anchor: &str) -> Option<&'a str> {
        let (_, rest) = description.split_once(anchor)?;
        keyword_texts(rest).next()
    }

    pub fn character_name<'a>(package: &'a Package, char_id: &str) -> Option<&'a str> {
        package
            .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?
            .str("Name")
    }

    pub fn room_has_name(package: &Package, room_chars: &[String], name: &str) -> bool {
        room_chars
            .iter()
            .any(|id| character_name(package, id) == Some(name))
    }

    /// 官方术语（`gamedata_const.TermDescriptionDict`）名单里的干员显示名。
    pub fn term_member_names(package: &Package, term_id: &str) -> Vec<String> {
        let Some(record) = package.record(GAME_DATA_TABLE, "TermDescriptionDict", term_id) else {
            return Vec::new();
        };
        record
            .str("Description")
            .unwrap_or_default()
            .lines()
            .skip(1)
            .flat_map(|line| line.split(['、', '，', ',']))
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect()
    }
}
