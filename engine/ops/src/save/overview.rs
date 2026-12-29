use crate::squad::{member_id, readable_slots, SQUAD_SLOTS};
use dtnext_json::integer;
use serde_json::{json, Map, Value};

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| !id.is_empty())
}

fn instance(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok()).filter(|id| *id > 0)
}

fn skill(skill: &Value) -> Option<Value> {
    let id = nonempty(&skill["skillId"])?;
    let unlock = skill["unlock"].as_bool().or_else(|| integer(&skill["unlock"]).map(|n| n == 1));
    Some(json!({"id":id, "unlock":unlock, "specializeLevel":integer(&skill["specializeLevel"])}))
}

// 基础职业也可能保存于 tmpl[charId]，表单回写和概览必须选择同一份技能与模组。
pub fn active_profile(row: &Value) -> Option<(Option<&str>, &Value)> {
    let base = nonempty(&row["charId"])?;
    let current = nonempty(&row["currentTmpl"]).unwrap_or(base);
    match row["tmpl"].get(current) {
        Some(profile) => profile.is_object().then_some((Some(current), profile)),
        None if current == base => Some((None, row)),
        None => None,
    }
}

fn operator(key: &str, row: &Value) -> Option<Value> {
    let id = nonempty(&row["charId"])?;
    let instance_id = key.parse::<u64>().ok().filter(|id| *id > 0).or_else(|| instance(&row["instId"]));
    let (template, profile) = active_profile(row).unwrap_or((None, &Value::Null));
    let skin = if template.is_some() { &profile["skinId"] } else { &profile["skin"] };
    let equip_id = nonempty(&profile["currentEquip"]);
    let equip = equip_id.and_then(|id| profile["equip"].get(id));
    let equip_flag = |field: &str| {
        let flag = &equip?[field];
        flag.as_bool().or_else(|| integer(flag).map(|n| n != 0))
    };
    let skills: Vec<_> = profile["skills"].as_array().into_iter().flatten().filter_map(skill).collect();
    Some(json!({
        "id": id, "instanceId": instance_id,
        "level": integer(&row["level"]), "phase": integer(&row["evolvePhase"]),
        "gainTime": integer(&row["gainTime"]),
        "favorPoint": row["favorPoint"].as_f64()
            .or_else(|| row["favorPoint"].as_str()?.parse::<f64>().ok())
            .filter(|value| value.is_finite()),
        "potential": integer(&row["potentialRank"]), "skillLevel": integer(&row["mainSkillLvl"]),
        "exp": integer(&row["exp"]), "currentTmpl": nonempty(&row["currentTmpl"]),
        "skills": skills, "defaultSkillIndex": integer(&profile["defaultSkillIndex"]),
        "currentEquip": equip_id, "equipLevel": equip.and_then(|v| integer(&v["level"])),
        "equipLocked": equip_flag("locked"), "equipHidden": equip_flag("hide"), "skin": nonempty(skin),
    }))
}

pub fn project(status: &Value, troop: &Value, inventory: &Value) -> Value {
    let roster = troop["chars"].as_object();
    let operators: Vec<_> =
        roster.into_iter().flatten().take(600).filter_map(|(key, row)| operator(key, row)).collect();
    let items = inventory.as_object().map(|items| {
        items
            .iter()
            .filter_map(|(id, value)| {
                let count = value.as_i64().filter(|&n| n > 0)?;
                Some(json!({"id":id, "count":count}))
            })
            .take(4096)
            .collect::<Vec<_>>()
    });
    json!({
        "found": true, "name": status["nickName"].as_str(), "level": integer(&status["level"]),
        "gold": integer(&status["gold"]), "orundum": integer(&status["diamondShard"]),
        "ap": integer(&status["ap"]), "stage": status["mainStageProgress"].as_str(),
        "operatorCount": roster.map(|chars| chars.len()), "operators": operators,
        "exp": integer(&status["exp"]), "maxAp": integer(&status["maxAp"]),
        "socialPoint": integer(&status["socialPoint"]), "recruitLicense": integer(&status["recruitLicense"]),
        "items": items,
    })
}

#[derive(Clone, Copy)]
pub enum SquadAccess {
    ReadOnly,
    Editable,
}

pub fn squads(rows: Option<&Map<String, Value>>, roster: &Value, access: SquadAccess) -> Vec<Value> {
    rows.into_iter()
        .flatten()
        .take(32)
        .map(|(id, squad)| {
            let slots = &squad["slots"];
            let instances: Vec<_> = slots
                .as_array()
                .into_iter()
                .flatten()
                .take(SQUAD_SLOTS)
                .map(|slot| match access {
                    SquadAccess::ReadOnly => instance(&slot["charInstId"]),
                    SquadAccess::Editable => member_id(slot),
                })
                .collect();
            let members: Vec<_> = instances
                .iter()
                .map(|id| roster.get(id.as_ref()?.to_string())?.get("charId")?.as_str())
                .collect();
            // 在线编队将 memberInstances 用作写入前提，不能把异常成员当空位回写。
            let readable = matches!(access, SquadAccess::ReadOnly) || readable_slots(slots);
            json!({
                "id":id, "name":squad["name"].as_str(), "members":members,
                "memberInstances":readable.then_some(instances),
            })
        })
        .collect()
}
