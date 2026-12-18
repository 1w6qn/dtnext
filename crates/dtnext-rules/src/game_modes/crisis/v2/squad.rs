use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER, CHAR_PATCH_TABLE};
use super::*;
use std::sync::Arc;


#[derive(Debug, Default)]
pub(in crate::game_modes::crisis) struct ProfessionMasks {
    actors: BTreeMap<String, i64>,
    all_positions: Option<i64>,
}

impl ProfessionMasks {
    pub(in crate::game_modes::crisis) fn load(package: &Package) -> Arc<Self> {
        package.cached_projection(|| {
            // 原生 Profession 是位掩码，自定义干员可能是类别序号；统一按职业名映射到指标位。
            let masks: BTreeMap<_, _> = (0..i64::BITS - 1)
                .filter_map(|bit| {
                    let mask = 1i64 << bit;
                    Some((dtnext_rules_core::character::profession_from_mask(package, mask)?, mask))
                })
                .collect();
            let actors = [(CHARACTER_TABLE, CHARS_CONTAINER), (CHAR_PATCH_TABLE, "PatchChars")]
                .into_iter()
                .filter_map(|(table, field)| package.keys(table, field))
                .flatten()
                .filter_map(|id| {
                    let name = dtnext_rules_core::character::char_profession(package, &id)?;
                    Some((id, *masks.get(name.as_str())?))
                })
                .collect();
            let all_positions = (0..=i64::from(u8::MAX))
                .find(|&mask| package.enum_name("enum__Torappu_BuildableType", mask) == Some("ALL"));
            Self { actors, all_positions }
        })
    }
}

pub(super) fn profile_id(operator: &Value) -> Option<&str> {
    operator["currentTmpl"]
        .as_str()
        .filter(|id| !id.is_empty())
        .or_else(|| operator["charId"].as_str())
}

pub(super) fn check_restrictions(
    detail: &Value,
    slots: &[String],
    squad: &[Value],
    assist: &Value,
    professions: &ProfessionMasks,
) -> Result<(), RuleError> {
    let actors = squad.iter().chain((!assist.is_null()).then_some(assist));
    for slot in slots {
        let id = json_str(&detail["nodeDataMap"][slot], "runeId");
        let rune = &detail["runeDataMap"][id]["packedRune"];
        for effect in rune["runes"].as_array().into_iter().flatten() {
            match json_str(effect, "key") {
                "global_squad_num_limit" => {
                    let limit = effect["blackboard"]
                        .as_array()
                        .and_then(|entries| entries.iter().find(|row| row["key"] == "value"))
                        .and_then(|row| row["value"].as_u64())
                        .ok_or_else(|| RuleError::internal("危机合约 V2 编队人数指标缺少上限"))?;
                    if actors.clone().count() as u64 > limit {
                        return Err(RuleError::bad_request("危机合约 V2 编队超出指标人数上限"));
                    }
                }
                "char_exclude" => {
                    let selector = &effect["selector"];
                    let mask = json_i64(selector, "professionMask");
                    // 仅解释全位置的职业禁用，不把带有其他筛选条件的效果扩大到整个职业。
                    if mask <= 0
                        || professions.all_positions.is_none()
                        || selector["buildableMask"].as_i64() != professions.all_positions
                        || selector.as_object().is_some_and(|map| map.iter().any(|(key, value)| {
                            key.ends_with("Filter") && !value.is_null()
                        }))
                    {
                        return Err(RuleError::internal("危机合约 V2 不支持该禁用指标的筛选条件"));
                    }
                    for actor in actors.clone() {
                        let profession = profile_id(actor)
                            .and_then(|id| professions.actors.get(id))
                            .ok_or_else(|| RuleError::bad_request("危机合约 V2 无法确认出战职业"))?;
                        if profession & mask != 0 {
                            return Err(RuleError::bad_request("危机合约 V2 编队包含指标禁用职业"));
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

pub(super) fn capture(
    state: &mut PlayerState,
    squad: &Value,
    assist: &Value,
) -> Result<Vec<Value>, RuleError> {
    let slots = dtnext_rules_core::squad::parse_slots(&squad["slots"])?;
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
