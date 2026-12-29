use super::*;

/// 干员稀有度索引（character_table.Rarity 枚举：TIER_1 = 0 … TIER_6 = 5）。
fn char_rarity_index(package: &Package, char_id: &str) -> RuleResult<i64> {
    package
        .character(char_id)
        .and_then(|record| record.enum_value("Rarity"))
        .or_internal("会客室干员稀有度无效")
}

fn comfort_clue_bonus(total_comfort: i64) -> f64 {
    if total_comfort >= 4_000 {
        0.15
    } else if total_comfort >= 3_000 {
        0.10
    } else if total_comfort >= 2_000 {
        0.05
    } else {
        0.0
    }
}

fn char_clue_bonus(rarity_index: i64, evolve_phase: i64) -> f64 {
    let mut bonus = if rarity_index >= 5 {
        0.05
    } else if rarity_index == 4 {
        0.04
    } else if rarity_index == 3 {
        0.02
    } else {
        0.0
    };
    if evolve_phase >= 2 {
        bonus += 0.16;
    } else if evolve_phase == 1 {
        bonus += 0.08;
    }
    bonus
}

fn percent_values(text: &str) -> Vec<f64> {
    let mut out = Vec::new();
    let mut buffer = String::new();
    for ch in text.chars() {
        if ch.is_ascii_digit() || (ch == '.' && !buffer.is_empty()) {
            buffer.push(ch);
        } else if ch == '%' {
            if let Ok(value) = buffer.parse::<f64>() {
                out.push(value / 100.0);
            }
            buffer.clear();
        } else {
            buffer.clear();
        }
    }
    out
}

fn clue_speed_percent(description: &str, per_slot: bool) -> Option<f64> {
    let (before, after) = description.split_once("线索搜集速度")?;
    if per_slot {
        // 「每个招募位 … +5% 线索搜集速度」的数值在锚点之前。
        if let Some(value) = percent_values(before).last() {
            return Some(*value);
        }
    }
    percent_values(after).into_iter().next()
}

fn named_roommate_speed(description: &str) -> Option<(&str, &str, f64)> {
    let (base, tail) = description.split_once("当与")?;
    let (partner, effect) = tail.split_once("一起工作时")?;
    let partner = partner.trim();
    let name = partner.strip_suffix("进驻会客室").unwrap_or(partner).trim();
    let name = name.strip_suffix("干员").unwrap_or(name).trim();
    let name = if let Some(tagged) = name.strip_prefix("<@cc.kw>") {
        tagged.strip_suffix("</>")?.trim()
    } else {
        name
    };
    if name.is_empty() || name.contains(['<', '>', '，', ',', '；', ';', '。']) {
        return None;
    }
    // 旧描述也可用纯文本名字，并沿用上文的速度主语而只写「额外提升」。
    let effect = effect.trim_start_matches(|ch: char| ch.is_whitespace() || "，,：:".contains(ch));
    let extra = effect
        .strip_prefix("线索搜集速度额外提升")
        .or_else(|| effect.strip_prefix("额外提升"))?
        .split(['，', ',', '；', ';', '。'])
        .next()?;
    Some((base, name, percent_values(extra).into_iter().next()?))
}

fn named_control_room_condition(description: &str) -> Option<&str> {
    let tagged = description.split_once("若")?.1.strip_prefix("<@cc.kw>")?;
    let (name, suffix) = tagged.split_once("</>")?;
    suffix
        .trim_start()
        .starts_with("进驻控制中枢")
        .then_some(name)
}

fn room_char_ids(state: &mut PlayerState, room_type: &str) -> Vec<String> {
    let mut char_ids = Vec::new();
    for slot in crate::room::slot_ids(state, room_type) {
        char_ids.extend(room_members(state, &slot)
            .filter_map(|inst| state.get_str(&["troop", "chars", &inst.to_string(), "charId"])));
    }
    char_ids.sort_unstable();
    char_ids.dedup();
    char_ids
}

fn skill_speed_bonus(
    buffs: &[ActiveBuff],
    condition_members: i64,
    in_exchange: bool,
    extra_recruit_slots: i64,
    warmup: Option<i64>,
    control_condition_active: bool,
    mut has_working_roommate: impl FnMut(&str) -> bool,
    mut special_bonus: impl FnMut(&ActiveBuff) -> Option<f64>,
) -> f64 {
    let mut best = BTreeMap::<&str, f64>::new();
    for buff in buffs {
        let description = buff.description.as_str();
        if !description.contains("线索搜集速度") {
            continue;
        }
        let family = buff_group_key(&buff.buff_id);
        if let Some(value) = special_bonus(buff) {
            let best = best.entry(family).or_default();
            *best = best.max(value);
            continue;
        }
        if buff.buff_id.contains("exchange") && !in_exchange {
            continue;
        }
        // 条件只门控明示的速度效果；同一描述里的线索概率不在此处求值。
        if buff.buff_id.starts_with("meet_spd_notOwned_P")
            && warmup.is_some()
            && !control_condition_active
        {
            continue;
        }
        if description.contains("只有自身处于工作状态") && condition_members != 1 {
            continue;
        }
        if description.contains("与其他干员进驻会客室一起工作时") && condition_members < 2
        {
            continue;
        }
        // 未启用时保留原描述的解析方式，包括纯条件档。
        let named = if warmup.is_some() {
            named_roommate_speed(description)
        } else {
            None
        };
        let base = named.map_or(description, |(base, _, _)| base);
        let per_slot = base.contains("每个招募位");
        let ramped = warmup
            .filter(|_| buff.buff_id.starts_with("meet_spd_hast"))
            .and_then(|seconds| crate::room::speed::ramp_speed_value(description, seconds));
        let mut value = match (ramped.or_else(|| clue_speed_percent(base, per_slot)), named) {
            (Some(base), _) => base,
            (None, Some(_)) => 0.0,
            (None, None) => continue,
        };
        if per_slot {
            // 不含初始招募位；办公室等级就是额外招募位数。
            value *= extra_recruit_slots.max(0) as f64;
        }
        if let Some((_, name, extra)) = named {
            if has_working_roommate(name) {
                value += extra;
            }
        }
        let entry = best.entry(family).or_insert(0.0);
        if value > *entry {
            *entry = value;
        }
    }
    best.values().sum()
}

fn working_roommate(
    state: &mut PlayerState, members: &[i64], inst: i64, matches: impl Fn(&str) -> bool,
) -> bool {
    members.iter().copied().filter(|&other| other != inst).any(|other| {
        let key = other.to_string();
        state.get_f64(&["building", "chars", &key, "ap"]).unwrap_or(1.0) > 0.0
            && state.get_str(&["troop", "chars", &key, "charId"]).as_deref().is_some_and(&matches)
    })
}

fn meeting_special_speed(
    state: &mut PlayerState,
    package: &Package,
    inst: i64,
    members: &[i64],
    buff: &ActiveBuff,
    pool: &mut Option<HashMap<String, i64>>,
) -> RuleResult<Option<f64>> {
    let desc = buff.description.as_str();
    match buff_group_key(&buff.buff_id) {
        "meet_spd_bd" => {
            let every = some_or!(desc.find('每'), return Ok(None));
            let base = percent_values(&desc[..every])
                .first()
                .copied()
                .unwrap_or(0.0);
            if pool.is_none() {
                *pool = Some(crate::resource_points::resource_pool_from_state(state, package)?);
            }
            let pool = some_or!(pool.as_ref(), return Ok(None));
            let Some(extra) =
                crate::resource_points::resource_point_scaled_percent(&desc[every..], pool)
            else {
                return Ok(None);
            };
            Ok(Some(base + extra / 100.0))
        }
        "meet_spd&sami" => {
            let percents = percent_values(desc);
            let base = some_or!(percents.first().copied(), return Ok(None));
            let has_partner = working_roommate(state, members, inst, |id| {
                crate::mood::matches_described_faction(package, id, desc)
            });
            Ok(Some(
                base + if has_partner {
                    percents.get(1).copied().unwrap_or(0.0)
                } else {
                    0.0
                },
            ))
        }
        "meet_spd_ext&P" => {
            let Some(name) = desc
                .split_once("如果<@cc.kw>")
                .and_then(|(_, rest)| rest.split_once("</>进驻在宿舍"))
                .map(|(name, _)| name)
            else {
                return Ok(None);
            };
            let matched = super::super::skill_text::room_has_name(
                package, &room_char_ids(state, "DORMITORY"), name,
            );
            let value = some_or!(percent_values(desc).first().copied(), return Ok(None));
            Ok(Some(if matched {
                value
            } else {
                0.0
            }))
        }
        _ => Ok(None),
    }
}

/// hire_spd&clue 的每招募位加成作用于会客室。
fn hire_clue_bonus(state: &mut PlayerState, package: &Package, extra_recruit_slots: i64) -> f64 {
    let mut best = BTreeMap::<String, f64>::new();
    for slot_id in crate::room::slot_ids(state, "HIRE") {
        for inst in room_members(state, &slot_id) {
            let key = inst.to_string();
            let Some(operator) = Operator::read(state, &key) else { continue };
            let ap = read_building_ap(state, &key).unwrap_or(1.0);
            for buff in operator.buffs(package, "HIRE", ap <= 0.0) {
                let description = buff.description.as_str();
                if !description.contains("每个招募位") {
                    continue;
                }
                let per = some_or!(clue_speed_percent(description, true), continue);
                let value = per * extra_recruit_slots.max(0) as f64;
                let group = buff_group_key(&buff.buff_id).to_string();
                let entry = best.entry(group).or_insert(0.0);
                if value > *entry {
                    *entry = value;
                }
            }
        }
    }
    best.values().sum()
}

fn control_meeting_speed_up(state: &mut PlayerState) -> f64 {
    let slots = some_or!(state.object_keys(&["building", "rooms", "CONTROL"]), return 0.0);
    let slot_id = some_or!(slots.first(), return 0.0);
    ["speedUp", "sSpeed"]
        .into_iter()
        .filter_map(|field| {
            state.get_f64(&["building", "rooms", "CONTROL", slot_id, "buff", "meeting", field])
        })
        .sum()
}

fn phase_efficiency(level: i64) -> f64 {
    let index = (level.clamp(1, 3) - 1) as usize;
    MEETING_PHASE_EFFICIENCY[index]
}

fn gathering_speed(package: &Package, level: i64) -> Option<i64> {
    crate::construction::facility_phase(package, "MeetingData", level)?
        .i64("GatheringSpeed").filter(|value| *value > 0)
}

/// 有效搜集速度以点/秒计，100% 基准为 100。
pub(super) fn meeting_speed_at(
    state: &mut PlayerState,
    package: &Package,
    slot_id: &str,
    room: &Value,
    fixed_calendar: Option<i64>,
) -> RuleResult<Option<i64>> {
    let Some(level) = crate::construction::completed_room_level(state, slot_id, "MEETING")
        .filter(|level| *level > 0) else { return Ok(None) };
    let members: Vec<_> = room_members(state, slot_id).collect();
    if members.is_empty() {
        return Ok(None);
    }
    let basic = crate::room::speed::basic_speed_buff(package, "MEETING")
        .or_internal("会客室缺少进驻效率加成")?;
    let speed = gathering_speed(package, level).or_internal("缺少当前会客室等级的线索搜集速度")?;
    let clock = crate::accrue::building_clock(state);
    let elapsed_clock_active = clock.is_some();
    let mut names = None;
    let in_exchange = match fixed_calendar.or(clock) {
        Some(cursor) => room["infoShare"]["ts"]
            .as_i64()
            .is_some_and(|deadline| deadline > cursor),
        None => room.field_object("board")
            .is_some_and(|board| !board.is_empty()),
    };
    let mut staff_bonus = 0.0;
    let mut skill_bonus = 0.0;
    let extra_recruit_slots = crate::resource_points::extra_recruit_slots_from_state(state);
    let count = members.len() as i64;
    let working_count = members
        .iter()
        .filter(|inst| {
            state
                .get_f64(&["building", "chars", &inst.to_string(), "ap"])
                .unwrap_or(1.0)
                > 0.0
        })
        .count() as i64;
    // 缺少 elapsed 游标时按槽位人数判定。
    let condition_members = if elapsed_clock_active {
        working_count
    } else {
        count
    };
    let control_char_ids = room_char_ids(state, "CONTROL");
    let mut resource_pool = None;
    for &inst in &members {
        let key = inst.to_string();
        let Some(operator) = Operator::read(state, &key) else { continue };
        let ap = read_building_ap(state, &key).unwrap_or(1.0);
        let dispersed = ap <= 0.0;
        staff_bonus += char_clue_bonus(char_rarity_index(package, &operator.id)?, operator.phase);
        if !dispersed {
            staff_bonus += basic;
        }
        let buffs = operator.buffs(package, "MEETING", dispersed);
        let control_condition_active = buffs
            .iter()
            .filter(|buff| buff.buff_id.starts_with("meet_spd_notOwned_P"))
            .all(|buff| {
                let name = some_or!(named_control_room_condition(&buff.description), return false);
                let Some(char_id) = names
                    .get_or_insert_with(|| load_char_names(package))
                    .id_by_name(name)
                else {
                    return false;
                };
                control_char_ids
                    .iter()
                    .any(|stationed| stationed == char_id)
            });
        // 各条件读同一段进驻和心情快照，先算特殊技能，避免两条回调同时借用状态。
        let mut special = HashMap::new();
        if elapsed_clock_active {
            for buff in &buffs {
                if let Some(value) =
                    meeting_special_speed(state, package, inst, &members, buff, &mut resource_pool)?
                {
                    special.insert(buff.buff_id.as_str(), value);
                }
            }
        }
        skill_bonus += skill_speed_bonus(
            &buffs,
            condition_members,
            in_exchange,
            extra_recruit_slots,
            elapsed_clock_active.then(|| {
                state.get_i64_or_zero(&["building", "chars", &key, "warmupSec"])
            }),
            control_condition_active,
            |name| {
                if count < 2
                    || state
                        .get_f64(&["building", "chars", &key, "ap"])
                        .unwrap_or(1.0)
                        <= 0.0
                {
                    return false;
                }
                let Some(partner_id) = names
                    .get_or_insert_with(|| load_char_names(package))
                    .id_by_name(name)
                else {
                    return false;
                };
                working_roommate(state, &members, inst, |id| id == partner_id)
            },
            |buff| special.get(buff.buff_id.as_str()).copied(),
        );
    }
    skill_bonus += hire_clue_bonus(state, package, extra_recruit_slots);
    let total_comfort = crate::diy::dorm_comforts(state, package)?.into_values().sum();
    let multiplier = phase_efficiency(level)
        + comfort_clue_bonus(total_comfort)
        + staff_bonus
        + skill_bonus
        + control_meeting_speed_up(state);
    let speed = (speed as f64 * multiplier).round() as i64;
    Ok(Some(speed))
}
