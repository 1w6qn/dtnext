use dtnext_rules_core::character::{
    char_row, profession_from_mask, ProfileRow, CHARACTER_TABLE, CHARS_CONTAINER,
    CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use dtnext_rules_core::squad::SlotOptions;
use dtnext_state::ObjectRow;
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
            let mut actors = BTreeMap::new();
            for (table, field) in [
                (CHARACTER_TABLE, CHARS_CONTAINER),
                (CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER),
            ] {
                for id in package.keys(table, field).unwrap_or_default() {
                    if let Some(mask) = package
                        .record(table, field, &id)
                        .and_then(|row| row.i64("Profession"))
                        .filter(|&mask| profession_from_mask(package, mask).is_some())
                    {
                        actors.entry(id).or_insert(mask);
                    }
                }
            }
            let all_positions = package.enum_value("enum__Torappu_BuildableType", "ALL");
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
) -> RuleResult {
    let actors = squad.iter().chain((!assist.is_null()).then_some(assist));
    for slot in slots {
        let id = json_str(&detail["nodeDataMap"][slot], "runeId");
        let rune = &detail["runeDataMap"][id]["packedRune"];
        for effect in rune["runes"].array_items() {
            match json_str(effect, "key") {
                "global_squad_num_limit" => {
                    let limit = effect["blackboard"]
                        .as_array()
                        .and_then(|entries| entries.iter().find(|row| row["key"] == "value"))
                        .and_then(|row| row["value"].as_u64())
                        .or_internal("危机合约 V2 编队人数指标缺少上限")?;
                    RuleError::reject_if(actors.clone().count() as u64 > limit, "危机合约 V2 编队超出指标人数上限")?;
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
                            .or_bad_request("危机合约 V2 无法确认出战职业")?;
                        RuleError::reject_if(profession & mask != 0, "危机合约 V2 编队包含指标禁用职业")?;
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
) -> RuleResult<Vec<Value>> {
    let slots = dtnext_rules_core::squad::parse_slots(&squad["slots"])?;
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    for slot in slots.into_iter().flatten() {
        let operator = char_row(state, slot.char_inst_id).or_bad_request("危机合约 V2 编队干员不属于玩家")?;
        let id = operator.get_str("charId").unwrap_or_default();
        if id.is_empty() || id == json_str(assist, "charId") || !seen.insert(id.into_owned()) {
            return Err(RuleError::bad_request("危机合约 V2 编队干员重复或无效"));
        }
        let mut shared = profile(operator, &slot.options, slot.current_tmpl.is_none())?;
        for field in ["charId", "mainSkillLvl", "evolvePhase", "potentialRank", "level"] {
            shared[field] = operator.get_value(field).unwrap_or(Value::Null);
        }
        let favor_point = operator.get_f64("favorPoint").unwrap_or_default()
            .floor().clamp(0.0, f64::from(i32::MAX)) as i32;
        shared["favorPoint"] = favor_point.into();

        if let Some(id) = slot.current_tmpl.as_deref() {
            let form = ProfileRow::template(operator, id).or_bad_request("危机合约 V2 未拥有该干员形态")?;
            shared["tmpl"][id] = profile(form.data, slot.selected_options(), true)?;
            shared["currentTmpl"] = id.into();
        } else if operator.member("tmpl").and_then(|forms| forms.field_count()).is_some_and(|n| n > 0) {
            return Err(RuleError::bad_request("危机合约 V2 缺少出战干员形态"));
        }
        result.push(shared);
    }
    RuleError::reject_if(result.is_empty(), "危机合约 V2 编队不能为空")?;
    Ok(result)
}

fn profile(row: ObjectRow<'_>, options: &SlotOptions, validate: bool) -> RuleResult<Value> {
    let skill = options.skill_index();
    let skills = match row.get_value("skills") {
        Some(Value::Array(skills)) => skills,
        _ => Vec::new(),
    };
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
    let equip = row.get_value("equip").unwrap_or_else(|| json!({}));
    if validate {
        if let Some(id) = options.current_equip.as_deref() {
            let entry = &equip[id];
            if !entry.is_object()
                || entry["locked"].as_bool() == Some(true)
                || entry["locked"].as_i64().is_some_and(|locked| locked != 0)
            {
                return Err(RuleError::bad_request("危机合约 V2 所选模组未解锁"));
            }
        }
    }
    let mut shared = json!({
        "skinId": row.get_value("skin"), "skillIndex": skill, "currentEquip": options.current_equip,
    });
    shared["skills"] = Value::Array(skills);
    shared["equip"] = equip;
    Ok(shared)
}
