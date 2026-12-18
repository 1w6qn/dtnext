use std::collections::{BTreeMap, BTreeSet};

use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{catalog, field, stage_unlocked, Action, FAMILY, ID};
use crate::RuleError;
use dtnext_rules_core::squad;

const SQUAD_COUNT: usize = 6;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Squad {
    pub name: String,
    pub squad: Vec<SquadItem>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SquadItem {
    pub inst_id: i32,
    pub char_id: String,
    pub level: i32,
    pub phase: i32,
    pub favor_point: i32,
    pub potential_rank: i32,
    pub skill_index: i32,
    pub spec_skill_level: i32,
    pub skill_level: i32,
    pub skin_id: String,
    pub tmpl_id: String,
}

fn empty_squads() -> Vec<Value> {
    (0..SQUAD_COUNT)
        .map(|index| json!({"squadId":index, "name":format!("编队{}", index + 1), "slots":[]}))
        .collect()
}

pub(super) fn edit(
    state: &mut PlayerState,
    action: Action,
    args: &Value,
) -> Result<Value, RuleError> {
    let group = field(args, "stageGroupId")?;
    if !catalog().stages.iter().any(|stage| stage.group_id == group) {
        return Err(RuleError::bad_request("未知多维合作测试区域"));
    }
    let path = ["activity", FAMILY, ID, "troop", group];
    let mut troop = state.get(&path).unwrap_or_default();
    let mut squads = troop
        .get("squads")
        .and_then(Value::as_array)
        .filter(|squads| squads.len() <= SQUAD_COUNT)
        .cloned()
        .unwrap_or_default();
    let defaults = empty_squads();
    squads.extend_from_slice(&defaults[squads.len()..]);
    if action == Action::CopySquad {
        if troop["init"].as_i64().unwrap_or(0) != 0 {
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
            .filter(|index| *index < SQUAD_COUNT)
            .ok_or_else(|| RuleError::bad_request("多维合作编队编号无效"))?;
        if !squads[index].is_object() {
            squads[index] = defaults[index].clone();
        }
        match action {
            Action::SquadFormation => {
                let mut submitted = args["slots"].clone();
                if let Some(slots) = submitted.as_array_mut() {
                    for slot in slots {
                        let template = slot["currentTmpl"]
                            .as_str()
                            .filter(|template| !template.is_empty())
                            .map(str::to_owned);
                        if let Some(template) = template {
                            let skill_index = slot.get("skillIndex").cloned().unwrap_or(json!(0));
                            slot["tmpl"] = json!({template: {"skillIndex":skill_index}});
                        }
                    }
                }
                let slots = squad::parse_slots(&submitted)?;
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
) -> Result<Value, RuleError> {
    let mut seen = BTreeSet::new();
    let mut result = Vec::with_capacity(slots.len());
    for slot in slots {
        let Some(slot) = slot else {
            result.push(Value::Null);
            continue;
        };
        if !seen.insert(slot.char_inst_id) || item(state, slot).is_none() {
            if strict {
                return Err(RuleError::bad_request(
                    "多维合作编队包含无效、重复或未拥有的干员",
                ));
            }
            result.push(Value::Null);
            continue;
        }
        result.push(squad::slot_json(slot));
    }
    Ok(Value::Array(result))
}

fn int(value: &Value) -> i32 {
    value
        .as_i64()
        .and_then(|number| i32::try_from(number).ok())
        .unwrap_or(0)
}

fn item(state: &mut PlayerState, slot: &squad::SquadSlot) -> Option<SquadItem> {
    let inst_id = i32::try_from(slot.char_inst_id).ok().filter(|id| *id > 0)?;
    let operator = state.get(&["troop", "chars", &inst_id.to_string()])?;
    let char_id = operator["charId"].as_str()?;
    let template = slot
        .current_tmpl
        .as_deref()
        .or(operator["currentTmpl"].as_str());
    let build = if let Some(template) = template.filter(|id| !id.is_empty()) {
        operator["tmpl"].get(template)?
    } else {
        &operator
    };
    let mut skill_index = i32::try_from(slot.skill_index).ok()?;
    if let Some(config) = template.and_then(|template| slot.tmpl.as_ref()?.get(template)) {
        skill_index = int(&config["skillIndex"]);
    }
    let mut specialize = 0;
    if skill_index >= 0 {
        if let Some(skills) = build
            .get("skills")
            .and_then(Value::as_array)
            .filter(|skills| !skills.is_empty())
        {
            let skill = skills.get(skill_index as usize)?;
            if skill["unlock"].as_i64() == Some(0) {
                return None;
            }
            specialize = int(&skill["specializeLevel"]);
        } else if skill_index != 0 {
            return None;
        }
    } else if skill_index != -1 {
        return None;
    }
    Some(SquadItem {
        inst_id,
        char_id: char_id.to_owned(),
        level: int(&operator["level"]),
        phase: int(&operator["evolvePhase"]),
        favor_point: int(&operator["favorPoint"]),
        potential_rank: int(&operator["potentialRank"]),
        skill_index,
        spec_skill_level: specialize,
        skill_level: int(&operator["mainSkillLvl"]),
        skin_id: build["skin"]
            .as_str()
            .or(operator["skin"].as_str())
            .unwrap_or_default()
            .to_owned(),
        tmpl_id: template.unwrap_or_default().to_owned(),
    })
}

pub(super) fn admission(state: &mut PlayerState, uid: &str) -> Value {
    let groups = catalog()
        .stages
        .iter()
        .map(|stage| stage.group_id.as_str())
        .collect::<BTreeSet<_>>();
    let mut squads = BTreeMap::new();
    for group in groups {
        let saved = state
            .get(&["activity", FAMILY, ID, "troop", group, "squads"])
            .unwrap_or_default();
        let entries = saved
            .as_array()
            .into_iter()
            .flatten()
            .take(SQUAD_COUNT)
            .map(|entry| {
                let slots = squad::parse_slots(&entry["slots"]).ok()?;
                let squad: Vec<_> = slots
                    .iter()
                    .flatten()
                    .filter_map(|slot| item(state, slot))
                    .collect();
                (!squad.is_empty()).then(|| Squad {
                    name: entry["name"].as_str().unwrap_or_default().to_owned(),
                    squad,
                })
            })
            .collect::<Vec<_>>();
        squads.insert(group, entries);
    }
    let profile = state.get(&["status"]).unwrap_or_default();
    let eligible = catalog()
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
        "uid":uid, "nickName":profile["nickName"].as_str().unwrap_or(uid),
        "nickNumber":profile["nickNumber"].as_str().unwrap_or_default(), "level":int(&profile["level"]),
        "avatar":profile["avatar"], "serverName":"", "lastOnlineTs":profile["lastOnlineTs"].as_i64().unwrap_or(0),
        "squads":squads,
    }})
}
