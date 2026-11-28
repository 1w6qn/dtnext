use super::*;

pub(super) fn capture(
    state: &mut PlayerState,
    squad: &Value,
    assist: &Value,
) -> Result<Vec<Value>, RuleError> {
    let slots = crate::quest::parse_slots(&squad["slots"])?;
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for slot in slots.into_iter().flatten() {
        let char = state
            .get(&["troop", "chars", &slot.char_inst_id.to_string()])
            .filter(Value::is_object)
            .ok_or_else(|| RuleError::bad_request("危机合约 V2 编队干员不属于玩家"))?;
        let id = json_str(&char, "charId");
        if id.is_empty() || id == json_str(assist, "charId") || !seen.insert(id.to_owned()) {
            return Err(RuleError::bad_request("危机合约 V2 编队干员重复或无效"));
        }
        let active = slot.current_tmpl.as_deref();
        let mut shared = profile(
            &char,
            slot.skill_index,
            slot.current_equip.as_deref(),
            active.is_none(),
        )?;
        let favor_point = char["favorPoint"]
            .as_f64()
            .unwrap_or_default()
            .floor()
            .clamp(0.0, f64::from(i32::MAX)) as i32;
        for field in [
            "charId",
            "mainSkillLvl",
            "evolvePhase",
            "potentialRank",
            "level",
        ] {
            shared[field] = char[field].clone();
        }
        shared["favorPoint"] = json!(favor_point);

        if let Some(id) = active {
            let template = child(&char["tmpl"], id)
                .ok_or_else(|| RuleError::bad_request("危机合约 V2 未拥有该干员形态"))?;
            let chosen = slot
                .tmpl
                .as_ref()
                .and_then(|templates| templates.get(id))
                .ok_or_else(|| RuleError::bad_request("危机合约 V2 缺少干员形态配置"))?;
            shared["tmpl"] = json!({
                id: profile(template, json_i64(chosen, "skillIndex"), chosen["currentEquip"].as_str(), true)?
            });
            shared["currentTmpl"] = json!(id);
        } else if char["tmpl"]
            .as_object()
            .is_some_and(|templates| !templates.is_empty())
        {
            return Err(RuleError::bad_request("危机合约 V2 缺少出战干员形态"));
        }
        result.push(shared);
    }
    if result.is_empty() {
        return Err(RuleError::bad_request("危机合约 V2 编队不能为空"));
    }
    Ok(result)
}

fn profile(
    char: &Value,
    skill: i64,
    equip: Option<&str>,
    validate: bool,
) -> Result<Value, RuleError> {
    let skills = char["skills"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if validate && !(skills.is_empty() && matches!(skill, -1 | 0)) {
        let chosen = usize::try_from(skill)
            .ok()
            .and_then(|index| skills.get(index));
        if !chosen.is_some_and(|row| {
            row.is_object()
                && row["unlock"].as_i64() != Some(0)
                && row["unlock"].as_bool() != Some(false)
        }) {
            return Err(RuleError::bad_request("危机合约 V2 所选技能未解锁"));
        }
    }
    if validate {
        if let Some(id) = equip {
            if !char["equip"][id].is_object()
                || char["equip"][id]["locked"].as_bool() == Some(true)
                || char["equip"][id]["locked"]
                    .as_i64()
                    .is_some_and(|locked| locked != 0)
            {
                return Err(RuleError::bad_request("危机合约 V2 所选模组未解锁"));
            }
        }
    }
    Ok(json!({
        "skinId": char["skin"], "skillIndex": skill, "currentEquip": equip,
        "skills": skills, "equip": char.get("equip").cloned().unwrap_or_else(|| json!({})),
    }))
}
