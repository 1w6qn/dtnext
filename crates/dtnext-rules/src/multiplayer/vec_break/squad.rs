use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::{ProfileRef, ProfileRow};
use dtnext_rules_core::squad;
use dtnext_state::ObjectRow;

fn text<'a>(value: &'a impl JsonFields, field: &str) -> Option<&'a str> {
    value.field_str(field).filter(|id| !id.is_empty())
}

fn base_identity(char_id: &str) -> &str {
    match char_id {
        "char_1001_amiya2" | "char_1037_amiya3" => "char_002_amiya",
        _ => char_id,
    }
}

fn owned_char(state: &mut PlayerState, inst: i64) -> Option<ObjectRow<'_>> {
    if inst <= 0 || i32::try_from(inst).is_err() {
        return None;
    }
    state.object_row(&["troop", "chars", &inst.to_string()])
}

pub(super) fn char_identity(state: &mut PlayerState, inst: i64) -> Option<String> {
    let id = owned_char(state, inst)?.get_str("charId").filter(|id| !id.is_empty())?;
    Some(base_identity(&id).to_owned())
}

pub(super) fn stationed_slot(state: &mut PlayerState, slot: &Value) -> RuleResult<(String, Value)> {
    let inst = slot.field_i64("charInstId").or_bad_request("驻防槽位缺少干员实例")?;
    let operator = owned_char(state, inst).or_bad_request("驻防干员不属于玩家")?;
    let char_id = operator.get_str("charId").filter(|id| !id.is_empty()).or_bad_request("驻防干员无效")?;
    let template = match slot.get("currentTmpl") {
        None | Some(Value::Null) => None,
        Some(Value::String(id)) => (!id.is_empty()).then_some(id.as_str()),
        _ => return Err(RuleError::bad_request("驻防干员职业格式无效")),
    };
    ProfileRow::for_selection(operator, template.unwrap_or(&char_id)).or_bad_request("驻防干员职业未拥有")?;
    Ok((
        base_identity(&char_id).to_owned(),
        json!({ "charInstId": inst, "currentTmpl": template }),
    ))
}

/// 编队位置只用于客户端选人。驻防状态和战绩保存实际出战的干员顺序。
pub(super) fn player_squad(
    state: &mut PlayerState,
    squad: &Value,
    excluded: &BTreeSet<String>,
    limit: usize,
) -> RuleResult<(Vec<Value>, Vec<Value>)> {
    let model = squad.as_object().or_bad_request("矢量突破编队格式无效")?;
    for field in ["squadId", "name"] {
        RuleError::reject_if(
            model.get(field).is_some_and(|value| !value.is_null() && !value.is_string()),
            "矢量突破编队格式无效",
        )?;
    }
    let raw_slots = model.get("slots").or_bad_request("矢量突破编队缺少槽位")?;
    let slots = squad::parse_slots(raw_slots)?;
    RuleError::reject_if(slots.iter().flatten().count() > limit, "矢量突破编队人数超过上限")?;

    let mut identities = BTreeSet::new();
    let mut defend_slots = Vec::new();
    let mut record_chars = Vec::new();
    for slot in slots.iter().flatten() {
        let inst = slot.char_inst_id;
        let operator = owned_char(state, inst).or_bad_request("编队包含不属于玩家的干员")?;
        let char_id = operator.get_str("charId").filter(|id| !id.is_empty()).or_bad_request("编队干员无效")?;
        let identity = base_identity(&char_id);
        RuleError::reject_if(excluded.contains(identity) || !identities.insert(identity.to_owned()), "编队包含重复或已驻防的干员")?;
        let template = slot.current_tmpl.as_deref();
        let profile = ProfileRow::for_selection(operator, template.unwrap_or(&char_id)).or_bad_request("编队干员职业未拥有")?;
        let options = slot.selected_options();
        let skill = skill_record(profile.skills().as_deref(), options.skill_index())?;
        let equip_id = options.current_equip.as_deref();
        let equip = equip_id.and_then(|id| {
            profile.data.member("equip").or_else(|| profile.data.member("equips"))?.get_value(id)
        });
        let equip = equip_record(equip_id, equip.as_ref())?;
        let skin = ["skinId", "skin"].into_iter()
            .find_map(|field| profile.data.get_str(field).filter(|id| !id.is_empty()));
        defend_slots.push(json!({ "charInstId": inst, "currentTmpl": template }));
        record_chars.push(char_record(
            &char_id, template, skin.as_deref(), skill, equip, |field| operator.get_i64(field),
        ));
    }
    Ok((defend_slots, record_chars))
}

/// `assist` 来自提供者分片的 SharedCharData，借用方只能选择已发布的助战槽位。
pub(super) fn assist_snapshot(
    assist: &Value,
    squad: &[Value],
    excluded: &BTreeSet<String>,
) -> RuleResult<Value> {
    if assist.is_null() {
        return Ok(Value::Null);
    }
    let char_id = text(assist, "charId").or_bad_request("助战干员无效")?;
    let identity = base_identity(char_id);
    if excluded.contains(identity)
        || squad
            .iter()
            .any(|char| text(char, "charId").map(base_identity) == Some(identity))
    {
        return Err(RuleError::bad_request("助战干员与编队或驻防干员重复"));
    }
    let template = text(assist, "currentTmpl");
    let selected = assist.as_object()
        .and_then(|operator| ProfileRef::for_selection(operator, template.unwrap_or(char_id)))
        .or_bad_request("助战干员职业无效")?;
    let profile = selected.data;
    let skill_index = profile.field_i64("overrideSkillIndex")
        .filter(|index| *index >= 0)
        .or_else(|| profile.field_i64("skillIndex"))
        .or_else(|| profile.field_i64("defaultSkillIndex"))
        .or_else(|| assist.field_i64("skillIndex"))
        .unwrap_or(0);
    let equip_id = ["overrideEquipId", "selectEquip", "currentEquip"]
        .into_iter()
        .find_map(|field| text(profile, field));
    let skill = skill_record(selected.skills(), skill_index)?;
    let equip = equip_id.and_then(|id| profile.get("equip").or_else(|| profile.get("equips"))?.get(id));
    let equip = equip_record(equip_id, equip)?;
    let skin = text(profile, "skinId").or_else(|| text(profile, "skin"));
    Ok(char_record(
        char_id, template, skin, skill, equip, |field| assist.field_i64(field),
    ))
}

fn skill_record(skills: Option<&[Value]>, index: i64) -> RuleResult<Value> {
    if index == -1 || (index == 0 && skills.is_none_or(<[Value]>::is_empty)) {
        return Ok(json!({ "skillIndex": -1, "specializeLevel": 0 }));
    }
    let skill = usize::try_from(index)
        .ok()
        .and_then(|index| skills?.get(index))
        .filter(|skill| skill.is_object())
        .filter(|skill| {
            !matches!(skill.get("unlock"), Some(flag) if flag.as_i64() == Some(0) || flag.as_bool() == Some(false))
        }).or_bad_request("矢量突破所选技能未解锁")?;
    Ok(json!({
        "skillIndex": index,
        "specializeLevel": skill.get("specializeLevel").and_then(Value::as_i64).unwrap_or(0),
    }))
}

fn equip_record(id: Option<&str>, data: Option<&Value>) -> RuleResult<Value> {
    let id = some_or!(id, return Ok(Value::Null));
    let data = data
        .filter(|entry| entry.is_object())
        .filter(|entry| {
            !matches!(entry.get("locked"), Some(flag) if flag.as_i64().is_some_and(|n| n != 0) || flag.as_bool() == Some(true))
        }).or_bad_request("矢量突破所选模组未解锁")?;
    Ok(json!({ "id": id, "level": data.get("level").and_then(Value::as_i64).unwrap_or(1) }))
}

fn char_record(
    char_id: &str,
    template: Option<&str>,
    skin: Option<&str>,
    skill: Value,
    equip: Value,
    field: impl Fn(&str) -> Option<i64>,
) -> Value {
    let number = |key, default| field(key).unwrap_or(default);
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
