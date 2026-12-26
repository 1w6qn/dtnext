use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use dtnext_rules_core::character::{
    char_profession, char_row, profession_from_mask, ProfileRow, CHARACTER_TABLE, CHARS_CONTAINER,
    CHAR_PATCH_TABLE, PATCH_CHARS_CONTAINER,
};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::squad::{parse_slots, SlotOptions, SquadSlot};
use dtnext_state::ObjectRow;

use super::{json_i64, json_str};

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
            Self {
                actors,
                all_positions,
            }
        })
    }

    fn exclusion(&self, selector: &Value) -> RuleResult<i64> {
        let mask = json_i64(selector, "professionMask");
        // 只有全位置、无附加筛选条件时，才能按职业整体禁用。
        let filtered = selector
            .object_entries()
            .any(|(key, value)| key.ends_with("Filter") && !value.is_null());
        if mask <= 0
            || self.all_positions.is_none()
            || selector["buildableMask"].as_i64() != self.all_positions
            || filtered
        {
            return Err(RuleError::internal(
                "危机合约 V2 不支持该禁用指标的筛选条件",
            ));
        }
        Ok(mask)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Squad<'a> {
    pub operators: &'a [Value],
    pub assist: Option<&'a Value>,
}

pub(super) fn capture(
    state: &mut PlayerState,
    squad: &Value,
    assist: &Value,
) -> RuleResult<Vec<Value>> {
    let slots = parse_slots(&squad["slots"])?;
    let assist_id = json_str(assist, "charId");
    let mut seen = BTreeSet::new();
    let mut operators = Vec::new();
    for slot in slots.into_iter().flatten() {
        let operator =
            char_row(state, slot.char_inst_id).or_bad_request("危机合约 V2 编队干员不属于玩家")?;
        let id = operator.get_str("charId").unwrap_or_default();
        RuleError::reject_if(
            id.is_empty() || id == assist_id || !seen.insert(id.into_owned()),
            "危机合约 V2 编队干员重复或无效",
        )?;
        operators.push(capture_operator(operator, &slot)?);
    }
    RuleError::reject_if(operators.is_empty(), "危机合约 V2 编队不能为空")?;
    Ok(operators)
}

impl<'a> Squad<'a> {
    fn actors(&self) -> impl Iterator<Item = &'a Value> {
        self.operators.iter().chain(self.assist)
    }

    pub fn check_restrictions(
        &self,
        runes: &[&Value],
        professions: &ProfessionMasks,
    ) -> RuleResult {
        let effects = runes
            .iter()
            .flat_map(|rune| rune["packedRune"]["runes"].array_items());
        for effect in effects {
            match json_str(effect, "key") {
                "global_squad_num_limit" => {
                    let limit = effect["blackboard"]
                        .array_items()
                        .find(|row| row["key"] == "value")
                        .and_then(|row| row["value"].as_u64())
                        .or_internal("危机合约 V2 编队人数指标缺少上限")?;
                    RuleError::reject_if(
                        self.actors().count() as u64 > limit,
                        "危机合约 V2 编队超出指标人数上限",
                    )?;
                }
                "char_exclude" => {
                    let mask = professions.exclusion(&effect["selector"])?;
                    for actor in self.actors() {
                        let profession = profile_id(actor)
                            .and_then(|id| professions.actors.get(id))
                            .or_bad_request("危机合约 V2 无法确认出战职业")?;
                        RuleError::reject_if(
                            profession & mask != 0,
                            "危机合约 V2 编队包含指标禁用职业",
                        )?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub fn profession_counts(&self, package: &Package) -> BTreeMap<String, i64> {
        let mut counts = BTreeMap::new();
        for profession in self
            .actors()
            .filter_map(profile_id)
            .filter_map(|id| char_profession(package, id))
        {
            *counts.entry(profession).or_default() += 1;
        }
        counts
    }
}

fn profile_id(operator: &Value) -> Option<&str> {
    operator["currentTmpl"]
        .as_str()
        .filter(|id| !id.is_empty())
        .or_else(|| operator["charId"].as_str())
}

fn capture_operator(operator: ObjectRow<'_>, slot: &SquadSlot) -> RuleResult<Value> {
    let mut shared = profile(operator, &slot.options, slot.current_tmpl.is_none())?;
    for field in [
        "charId",
        "mainSkillLvl",
        "evolvePhase",
        "potentialRank",
        "level",
    ] {
        shared[field] = operator.get_value(field).unwrap_or(Value::Null);
    }
    let favor_point = operator
        .get_f64("favorPoint")
        .unwrap_or_default()
        .floor()
        .clamp(0.0, f64::from(i32::MAX)) as i32;
    shared["favorPoint"] = favor_point.into();

    if let Some(id) = slot.current_tmpl.as_deref() {
        let form =
            ProfileRow::template(operator, id).or_bad_request("危机合约 V2 未拥有该干员形态")?;
        shared["tmpl"][id] = profile(form.data, slot.selected_options(), true)?;
        shared["currentTmpl"] = id.into();
    } else if operator
        .member("tmpl")
        .and_then(|forms| forms.field_count())
        .is_some_and(|n| n > 0)
    {
        return Err(RuleError::bad_request("危机合约 V2 缺少出战干员形态"));
    }
    Ok(shared)
}

fn profile(row: ObjectRow<'_>, options: &SlotOptions, validate: bool) -> RuleResult<Value> {
    let skill = options.skill_index();
    let skills = match row.get_value("skills") {
        Some(Value::Array(skills)) => skills,
        _ => Vec::new(),
    };
    if validate {
        check_skill(&skills, skill)?;
    }
    let equip = row.get_value("equip").unwrap_or_else(|| json!({}));
    if validate {
        if let Some(id) = options.current_equip.as_deref() {
            check_equip(&equip[id])?;
        }
    }
    let mut shared = json!({
        "skinId": row.get_value("skin"), "skillIndex": skill, "currentEquip": options.current_equip,
    });
    shared["skills"] = Value::Array(skills);
    shared["equip"] = equip;
    Ok(shared)
}

fn check_skill(skills: &[Value], skill: i64) -> RuleResult {
    if skills.is_empty() && matches!(skill, -1 | 0) {
        return Ok(());
    }
    let unlocked = usize::try_from(skill)
        .ok()
        .and_then(|index| skills.get(index))
        .is_some_and(|row| {
            row.is_object()
                && row["unlock"].as_i64() != Some(0)
                && row["unlock"].as_bool() != Some(false)
        });
    RuleError::reject_if(!unlocked, "危机合约 V2 所选技能未解锁")
}

fn check_equip(entry: &Value) -> RuleResult {
    RuleError::reject_if(
        !entry.is_object()
            || entry["locked"].as_bool() == Some(true)
            || entry["locked"].as_i64().is_some_and(|locked| locked != 0),
        "危机合约 V2 所选模组未解锁",
    )
}
