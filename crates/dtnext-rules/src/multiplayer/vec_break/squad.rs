use std::collections::BTreeSet;

use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;
use dtnext_rules_core::squad;

fn text<'a>(value: &'a Value, field: &str) -> Option<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

fn base_identity(char_id: &str) -> &str {
    match char_id {
        "char_1001_amiya2" | "char_1037_amiya3" => "char_002_amiya",
        _ => char_id,
    }
}

fn owned_char(state: &mut PlayerState, inst: i64) -> Option<Value> {
    if inst <= 0 || i32::try_from(inst).is_err() {
        return None;
    }
    state.get(&["troop", "chars", &inst.to_string()])
}

pub(super) fn char_identity(state: &mut PlayerState, inst: i64) -> Option<String> {
    let char = owned_char(state, inst)?;
    Some(base_identity(text(&char, "charId")?).to_owned())
}

fn char_profile<'a>(char: &'a Value, id: &str, template: Option<&str>) -> Option<&'a Value> {
    let selected = template.unwrap_or(id);
    char.get("tmpl")
        .and_then(|templates| templates.get(selected))
        .filter(|profile| profile.is_object())
        .or_else(|| (selected == id).then_some(char))
}

pub(super) fn stationed_slot(
    state: &mut PlayerState,
    slot: &Value,
) -> Result<(String, Value), RuleError> {
    let inst = slot
        .get("charInstId")
        .and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request("驻防槽位缺少干员实例"))?;
    let char =
        owned_char(state, inst).ok_or_else(|| RuleError::bad_request("驻防干员不属于玩家"))?;
    let char_id = text(&char, "charId").ok_or_else(|| RuleError::bad_request("驻防干员无效"))?;
    let template = match slot.get("currentTmpl") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => (!id.is_empty()).then_some(id.as_str()),
        _ => return Err(RuleError::bad_request("驻防干员职业格式无效")),
    };
    if char_profile(&char, char_id, template).is_none() {
        return Err(RuleError::bad_request("驻防干员职业未拥有"));
    }
    Ok((
        base_identity(char_id).to_owned(),
        json!({ "charInstId": inst, "currentTmpl": template }),
    ))
}

/// 编队位置只用于客户端选人。驻防状态和战绩保存实际出战的干员顺序。
pub(super) fn player_squad(
    state: &mut PlayerState,
    squad: &Value,
    excluded: &BTreeSet<String>,
    limit: usize,
) -> Result<(Vec<Value>, Vec<Value>), RuleError> {
    let model = squad
        .as_object()
        .ok_or_else(|| RuleError::bad_request("矢量突破编队格式无效"))?;
    for field in ["squadId", "name"] {
        if model
            .get(field)
            .is_some_and(|value| !value.is_null() && !value.is_string())
        {
            return Err(RuleError::bad_request("矢量突破编队格式无效"));
        }
    }
    let Some(raw_slots) = model.get("slots") else {
        return Err(RuleError::bad_request("矢量突破编队缺少槽位"));
    };
    let slots = squad::parse_slots(raw_slots)?;
    if slots.iter().flatten().count() > limit {
        return Err(RuleError::bad_request("矢量突破编队人数超过上限"));
    }

    let mut identities = BTreeSet::new();
    let mut defend_slots = Vec::new();
    let mut record_chars = Vec::new();
    for slot in slots.iter().flatten() {
        let inst = slot.char_inst_id;
        let char = owned_char(state, inst)
            .ok_or_else(|| RuleError::bad_request("编队包含不属于玩家的干员"))?;
        let char_id =
            text(&char, "charId").ok_or_else(|| RuleError::bad_request("编队干员无效"))?;
        let identity = base_identity(char_id);
        if excluded.contains(identity) || !identities.insert(identity.to_owned()) {
            return Err(RuleError::bad_request("编队包含重复或已驻防的干员"));
        }
        let template = slot.current_tmpl.as_deref();
        let profile = char_profile(&char, char_id, template)
            .ok_or_else(|| RuleError::bad_request("编队干员职业未拥有"))?;
        let options = template.and_then(|id| slot.tmpl.as_ref()?.get(id));
        let skill_index = options
            .and_then(|option| option.get("skillIndex").and_then(Value::as_i64))
            .unwrap_or(slot.skill_index);
        let equip_id = match options {
            Some(option) => text(option, "currentEquip"),
            None => slot.current_equip.as_deref(),
        };
        let skill = skill_record(profile, skill_index)?;
        let equip = equip_record(profile, equip_id)?;
        defend_slots.push(json!({ "charInstId": inst, "currentTmpl": template }));
        record_chars.push(char_record(&char, profile, char_id, template, skill, equip));
    }
    Ok((defend_slots, record_chars))
}

/// `assist` 来自提供者分片的 SharedCharData，借用方只能选择已发布的助战槽位。
pub(super) fn assist_snapshot(
    assist: &Value,
    squad: &[Value],
    excluded: &BTreeSet<String>,
) -> Result<Value, RuleError> {
    if assist.is_null() {
        return Ok(Value::Null);
    }
    let char_id = text(assist, "charId").ok_or_else(|| RuleError::bad_request("助战干员无效"))?;
    let identity = base_identity(char_id);
    if excluded.contains(identity)
        || squad
            .iter()
            .any(|char| text(char, "charId").map(base_identity) == Some(identity))
    {
        return Err(RuleError::bad_request("助战干员与编队或驻防干员重复"));
    }
    let template = text(assist, "currentTmpl");
    let profile = char_profile(assist, char_id, template)
        .ok_or_else(|| RuleError::bad_request("助战干员职业无效"))?;
    let skill_index = profile
        .get("overrideSkillIndex")
        .and_then(Value::as_i64)
        .filter(|index| *index >= 0)
        .or_else(|| profile.get("skillIndex").and_then(Value::as_i64))
        .or_else(|| profile.get("defaultSkillIndex").and_then(Value::as_i64))
        .or_else(|| assist.get("skillIndex").and_then(Value::as_i64))
        .unwrap_or(0);
    let equip_id = ["overrideEquipId", "selectEquip", "currentEquip"]
        .into_iter()
        .find_map(|field| text(profile, field));
    let skill = skill_record(profile, skill_index)?;
    let equip = equip_record(profile, equip_id)?;
    Ok(char_record(
        assist, profile, char_id, template, skill, equip,
    ))
}

fn skill_record(profile: &Value, index: i64) -> Result<Value, RuleError> {
    let skills = profile.get("skills").and_then(Value::as_array);
    if index == -1 || (index == 0 && skills.map_or(true, Vec::is_empty)) {
        return Ok(json!({ "skillIndex": -1, "specializeLevel": 0 }));
    }
    let skill = usize::try_from(index)
        .ok()
        .and_then(|index| skills?.get(index))
        .filter(|skill| skill.is_object())
        .filter(|skill| {
            !matches!(skill.get("unlock"), Some(flag) if flag.as_i64() == Some(0) || flag.as_bool() == Some(false))
        })
        .ok_or_else(|| RuleError::bad_request("矢量突破所选技能未解锁"))?;
    Ok(json!({
        "skillIndex": index,
        "specializeLevel": skill.get("specializeLevel").and_then(Value::as_i64).unwrap_or(0),
    }))
}

fn equip_record(profile: &Value, id: Option<&str>) -> Result<Value, RuleError> {
    let Some(id) = id else {
        return Ok(Value::Null);
    };
    let data = profile
        .get("equip")
        .or_else(|| profile.get("equips"))
        .and_then(|items| items.get(id))
        .filter(|entry| entry.is_object())
        .filter(|entry| {
            !matches!(entry.get("locked"), Some(flag) if flag.as_i64().is_some_and(|n| n != 0) || flag.as_bool() == Some(true))
        })
        .ok_or_else(|| RuleError::bad_request("矢量突破所选模组未解锁"))?;
    Ok(json!({ "id": id, "level": data.get("level").and_then(Value::as_i64).unwrap_or(1) }))
}

fn char_record(
    char: &Value,
    profile: &Value,
    char_id: &str,
    template: Option<&str>,
    skill: Value,
    equip: Value,
) -> Value {
    let number = |field, default| char.get(field).and_then(Value::as_i64).unwrap_or(default);
    let skin = text(profile, "skinId").or_else(|| text(profile, "skin"));
    json!({
        "charId": char_id,
        "currentTmpl": template,
        "potentialRank": number("potentialRank", 0),
        "level": number("level", 1),
        "mainSkillLvl": number("mainSkillLvl", 1),
        "evolvePhase": number("evolvePhase", 0),
        "skin": skin,
        "skill": skill,
        "equip": equip,
    })
}
