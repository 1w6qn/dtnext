use super::*;

pub(super) struct TrainingTarget {
    profession: Option<String>,
    branch: Option<String>,
    specialization_level: Option<i64>,
}

pub(super) fn training_target(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    members: &[i64],
) -> Option<TrainingTarget> {
    let trainee = state.get_i64(&seat_path(slot, "trainee", "charInstId"))
        .filter(|inst| members.contains(inst))?;
    let target = state.get_i64(&seat_path(slot, "trainee", "targetSkill"))
        .and_then(|index| usize::try_from(index).ok());
    let profile = ProfileRow::active(char_row(state, trainee)?)?;
    let record = package
        .character_patch(profile.id())
        .or_else(|| package.character(profile.id()));
    let profession = record
        .and_then(|row| dtnext_rules_core::character::record_profession(package, &row))
        .map(str::to_owned);
    let branch = record
        .and_then(|record| record.str("SubProfessionId"))
        .and_then(|id| sub_profession_name(package, id));
    let specialization_level = target
        .and_then(|index| profile.skills()?.get(index)?.field_i64("specializeLevel"))
        .filter(|level| (0..3).contains(level))
        .map(|level| level + 1);
    Some(TrainingTarget {
        profession,
        branch,
        specialization_level,
    })
}

pub(super) fn training_assistant(state: &mut PlayerState, slot: &str, members: &[i64]) -> Option<i64> {
    let trainer = state.get_i64(&seat_path(slot, "trainer", "charInstId")).filter(|inst| *inst > 0)?;
    let trainee = state.get_i64(&seat_path(slot, "trainee", "charInstId"));
    (members.contains(&trainer) && trainee != Some(trainer)).then_some(trainer)
}

pub(crate) fn training_mood_cost(
    state: &mut PlayerState,
    package: &Package,
    slot: &str,
    members: &[i64],
    inst: i64,
    buffs: &[ActiveBuff],
) -> f64 {
    if training_assistant(state, slot, members) != Some(inst)
        || state.get_i64(&seat_path(slot, "trainee", "state")) != Some(1)
    {
        return 0.0;
    }
    let target = some_or!(training_target(state, package, slot, members), return 1.0);
    1.0 + buffs
        .iter()
        .filter_map(|buff| {
            let desc = &buff.description;
            if !buff.targets.is_empty()
                && !target
                    .profession
                    .as_ref()
                    .is_some_and(|profession| buff.targets.contains(profession))
            {
                return None;
            }
            if buff.buff_id.starts_with("train_cost&profession")
                && number_after(desc, "专精技能至") != target.specialization_level
            {
                return None;
            }
            crate::mood::parse_mood_cost_points(desc)
        })
        .sum::<f64>()
}

fn sub_profession_name(package: &Package, sub_profession_id: &str) -> Option<String> {
    package
        .record(UNIEQUIP_TABLE, "SubProfDict", sub_profession_id)?
        .str("SubProfessionName")
        .map(str::to_string)
}

fn training_base_roster_value(description: &str, context: &RoomMemberContext<'_>) -> Option<f64> {
    let term = description_term_id(description)?;
    let names = term_member_names(context.package, term);
    if names.is_empty() {
        return None;
    }
    let per_member = training_percent(description, "专精技能训练速度")?;
    let cap = number_after(description, "最多生效")?;
    // 副手任命不算进驻；同一干员也在有效设施里排班时，只按该工位计一次。
    let mut seen = HashSet::new();
    let mut count = 0;
    for RoomSlot { room_type: room, level, members, .. } in context.slots {
        if *level <= 0 || room == "PRIVATE" || room.is_empty() || room == "NONE" {
            continue;
        }
        for inst in members.iter().filter(|&&inst| seen.insert(inst)) {
            let char_id = context.stationed.get(inst)?;
            let name = character_name(context.package, char_id)?;
            count += i64::from(names.iter().any(|member| member == name));
        }
    }
    Some(per_member * count.min(cap) as f64)
}

fn training_percent(text: &str, anchor: &str) -> Option<f64> {
    let (value, _) = vup_value(text.split_once(anchor)?.1)?;
    positive_percent(value)
}

pub(super) fn training_speed_value(
    buff: &ActiveBuff,
    context: &RoomMemberContext<'_>,
    pool: &HashMap<String, i64>,
) -> Option<f64> {
    let target = context.training_target.as_ref()?;
    if !buff.targets.is_empty() {
        let profession = target.profession.as_deref()?;
        if !buff.targets.iter().any(|candidate| candidate == profession) {
            return Some(0.0);
        }
    }
    let description = buff.description.as_str();
    if description.contains("随机") || description.contains("概率") {
        return None;
    }
    let group = buff_group_key(&buff.buff_id);
    match group {
        "train_spd_tag" | "train_spd_power" | "train_spd_power_down" => {
            return training_base_roster_value(description, context);
        }
        "train_spd_bd" => {
            return resource_scaled_bonus(
                &description[description.find("每<@cc.vup>")?..],
                pool,
                false,
            )
        }
        "train_spd"
        | "train_spd&profession"
        | "train_spd&profession1"
        | "train_spd&profession2"
        | "train_spd&profession3"
        | "train_spd_doubleProf"
        | "train_spd_doubleProf2"
        | "train_spd_doubleProf3"
        | "train_spd_branches"
        | "train_spd&level" => {}
        // 暖机减时／武道即时完成不是速度；未知族不猜百分比。
        _ => return None,
    }

    let (base, condition) = description.split_once("如果").unwrap_or((description, ""));
    let mut value = if matches!(group, "train_spd_branches" | "train_spd&level") {
        0.0
    } else {
        training_percent(base, "专精技能训练速度")?
    };
    if let Some(clause) = condition.strip_prefix("本次训练专精技能至") {
        let (required, rest) = vup_value(clause)?;
        let effect = rest.strip_prefix("级，")?;
        if target.specialization_level == Some(required.parse().ok()?) {
            let effect = effect.strip_prefix("则").unwrap_or(effect);
            let anchor = if group == "train_spd&level" {
                "专精技能训练速度"
            } else {
                "训练速度额外"
            };
            value += training_percent(effect, anchor)?;
        }
    } else if let Some(clause) = condition.strip_prefix("训练位干员分支为") {
        let (branches, effect) = clause.split_once("，则")?;
        if target
            .branch
            .as_deref()
            .is_some_and(|branch| keyword_texts(branches).any(|name| name == branch))
        {
            value += training_percent(effect, "训练速度额外")?;
        }
    } else if !condition.is_empty() {
        return None;
    }
    Some(value)
}
