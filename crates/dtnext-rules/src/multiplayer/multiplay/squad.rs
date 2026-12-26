use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use super::{Catalog, field, stage_unlocked, Action, FAMILY, ID, Squad, SquadItem};
use dtnext_rules_core::character::char_row;
use dtnext_rules_core::squad;

const SQUAD_COUNT: usize = 6;

fn empty_squads() -> Vec<Value> {
    (0..SQUAD_COUNT)
        .map(|index| json!({"squadId":index, "name":format!("编队{}", index + 1), "slots":[]}))
        .collect()
}

pub(super) fn edit(state: &mut PlayerState, catalog: &Catalog, action: Action, args: &Value) -> RuleResult<Value> {
    let group = field(args, "stageGroupId")?;
    RuleError::reject_if(!catalog.stages.iter().any(|stage| stage.group_id == group), "未知多维合作测试区域")?;
    let path = ["activity", FAMILY, ID, "troop", group];
    let mut troop = state.get(&path).unwrap_or_default();
    let mut squads = troop.field_array("squads")
        .filter(|squads| squads.len() <= SQUAD_COUNT)
        .cloned()
        .unwrap_or_default();
    let defaults = empty_squads();
    squads.extend_from_slice(&defaults[squads.len()..]);
    if action == Action::CopySquad {
        if troop["init"].i64_or_zero() != 0 {
            return Ok(json!({}));
        }
        if let Some(Value::Object(base)) = state.get(&["troop", "squads"]) {
            let mut ordered = base
                .iter()
                .filter_map(|(id, squad)| Some((id.parse::<usize>().ok()?, squad)))
                .collect::<Vec<_>>();
            ordered.sort_by_key(|(id, _)| *id);
            for (index, (_, source)) in ordered.into_iter().take(SQUAD_COUNT).enumerate() {
                if let Some(name) = source["name"].as_str().filter(|name| !name.is_empty()) {
                    squads[index]["name"] = json!(name);
                }
                if let Ok(slots) = squad::parse_slots(&source["slots"]) {
                    squads[index]["slots"] = normalized_slots(state, &slots, false)?;
                }
            }
        }
    } else {
        let index = args["index"]
            .as_u64()
            .and_then(|value| usize::try_from(value).ok())
            .filter(|index| *index < SQUAD_COUNT).or_bad_request("多维合作编队编号无效")?;
        if !squads[index].is_object() {
            squads[index] = defaults[index].clone();
        }
        match action {
            Action::SquadFormation => {
                let slots = squad::parse_shared_skill_slots(&args["slots"])?;
                squads[index]["slots"] = normalized_slots(state, &slots, true)?;
            }
            Action::SetSquadName => {
                let name = field(args, "name")?;
                if name.trim().is_empty()
                    || name.chars().count() > 24
                    || name.chars().any(char::is_control)
                {
                    return Ok(json!({"result":1}));
                }
                squads[index]["name"] = json!(name);
            }
            _ => unreachable!("validated squad action"),
        }
    }
    if !troop.is_object() {
        troop = json!({});
    }
    troop["init"] = json!(1);
    troop["squads"] = json!(squads);
    state.set_value(&path, troop)?;
    Ok(match action {
        Action::SetSquadName => json!({"result":0}),
        _ => json!({}),
    })
}

fn normalized_slots(
    state: &mut PlayerState,
    slots: &[Option<squad::SquadSlot>],
    strict: bool,
) -> RuleResult<Value> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::with_capacity(slots.len());
    for slot in slots {
        let Some(slot) = slot else {
            result.push(Value::Null);
            continue;
        };
        if !seen.insert(slot.char_inst_id) || item(state, slot).is_none() {
            RuleError::reject_if(strict, "多维合作编队包含无效、重复或未拥有的干员")?;
            result.push(Value::Null);
            continue;
        }
        result.push(squad::slot_json(slot));
    }
    Ok(Value::Array(result))
}

fn int(value: Option<i64>) -> i32 {
    value.and_then(|n| i32::try_from(n).ok()).unwrap_or(0)
}

fn item(state: &mut PlayerState, slot: &squad::SquadSlot) -> Option<SquadItem> {
    let inst_id = i32::try_from(slot.char_inst_id).ok().filter(|id| *id > 0)?;
    let operator = char_row(state, slot.char_inst_id)?;
    let char_id = operator.get_str("charId")?.into_owned();
    let template = slot.current_tmpl.as_deref().map(std::borrow::Cow::Borrowed)
        .or_else(|| operator.get_str("currentTmpl"));
    let build = match template.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => operator.member("tmpl")?.member(id)?,
        None => operator,
    };
    let mut skill_index = i32::try_from(slot.options.skill_index()).ok()?;
    if let Some(config) = template.as_deref().and_then(|id| slot.template_options(id)) {
        skill_index = int(config.requested_skill);
    }
    let mut specialize = 0;
    if skill_index >= 0 {
        match build.get_value("skills") {
            Some(Value::Array(skills)) if !skills.is_empty() => {
                let skill = skills.get(skill_index as usize)?;
                if skill["unlock"].as_i64() == Some(0) {
                    return None;
                }
                specialize = int(skill["specializeLevel"].as_i64());
            }
            _ if skill_index != 0 => return None,
            _ => {}
        }
    } else if skill_index != -1 {
        return None;
    }
    let number = |key| int(operator.get_i64(key));
    Some(SquadItem {
        inst_id,
        char_id,
        level: number("level"),
        phase: number("evolvePhase"),
        favor_point: number("favorPoint"),
        potential_rank: number("potentialRank"),
        skill_index,
        spec_skill_level: specialize,
        skill_level: number("mainSkillLvl"),
        skin_id: build.get_str("skin").or_else(|| operator.get_str("skin")).unwrap_or_default().into_owned(),
        tmpl_id: template.unwrap_or_default().into_owned(),
    })
}

pub(super) fn admission(state: &mut PlayerState, catalog: &Catalog, uid: &str) -> Value {
    let groups = catalog
        .stages
        .iter()
        .map(|stage| stage.group_id.as_str())
        .collect::<BTreeSet<_>>();
    let mut squads = BTreeMap::new();
    for group in groups {
        let saved = state
            .get(&["activity", FAMILY, ID, "troop", group, "squads"])
            .unwrap_or_default();
        let entries = saved.array_items()
            .take(SQUAD_COUNT)
            .map(|entry| {
                let slots = squad::parse_slots(&entry["slots"]).ok()?;
                let squad: Vec<_> = slots
                    .iter()
                    .flatten()
                    .filter_map(|slot| item(state, slot))
                    .collect();
                (!squad.is_empty()).then(|| Squad {
                    name: entry["name"].str_or_empty().to_owned(),
                    squad,
                })
            })
            .collect::<Vec<_>>();
        squads.insert(group, entries);
    }
    let profile = state.get(&["status"]).unwrap_or_default();
    let eligible = catalog
        .stages
        .iter()
        .map(|stage| {
            let has_squad = squads[stage.group_id.as_str()].iter().any(Option::is_some);
            (
                stage.id.as_str(),
                json!({"group":stage.group_id, "difficulty":stage.difficulty,
            "unlocked":stage_unlocked(state, stage), "hasSquad":has_squad}),
            )
        })
        .collect::<BTreeMap<_, _>>();
    json!({"result":0, "eligible":eligible, "profile":{
        "activityPlayWindow":[catalog.battle_start,catalog.end],
        "uid":uid, "nickName":profile["nickName"].as_str().unwrap_or(uid),
        "nickNumber":profile["nickNumber"].as_str().unwrap_or_default(), "level":int(profile["level"].as_i64()),
        "avatar":profile["avatar"], "serverName":"", "lastOnlineTs":profile["lastOnlineTs"].as_i64().unwrap_or(0),
        "squads":squads,
    }})
}
