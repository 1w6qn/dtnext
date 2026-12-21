use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::character::template_unlocked;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub(super) fn slots(squad: &Value) -> impl Iterator<Item = &Value> {
    ["prefer", "backup"]
        .into_iter()
        .flat_map(|group| squad[group].as_array().into_iter().flatten())
}

pub(super) fn selected_count(squad: &Value, characters: &Value) -> Option<usize> {
    let mut slots = slots(squad).peekable();
    slots.peek()?;
    let roster: BTreeSet<_> = slots
        .filter_map(|slot| slot["charInstId"].as_i64())
        .filter_map(|instance| characters[instance.to_string()]["charId"].as_str())
        .collect();
    Some(roster.len())
}

pub(super) struct SelectedSlot {
    pub instance: i64,
    pub char_id: String,
    pub value: Value,
}

pub(super) fn select(
    state: &mut PlayerState,
    package: &Package,
    slot: &Value,
) -> Result<SelectedSlot, RuleError> {
    let instance = slot["charInstId"]
        .as_i64()
        .filter(|&id| id > 0)
        .ok_or_else(|| RuleError::bad_request("无效的促融共竞编队干员"))?;
    let character = state
        .get(&["troop", "chars", &instance.to_string()])
        .ok_or_else(|| RuleError::bad_request("促融共竞编队包含未拥有的干员"))?;
    let char_id = character["charId"]
        .as_str()
        .ok_or_else(|| RuleError::internal("促融共竞编队干员缺少编号"))?;
    let template = slot["currentTmpl"].as_str().unwrap_or_default();
    let form = if template.is_empty() {
        &character
    } else {
        &character["tmpl"][template]
    };
    let locked = || RuleError::bad_request("编队所选的干员形态、技能或模组未解锁");
    if (!template.is_empty() && (!form.is_object() || !template_unlocked(state, package, template)))
        || !valid_slot_choice(slot, form)
    {
        return Err(locked());
    }
    if !slot["tmpl"].is_null() {
        let patches = slot["tmpl"]
            .as_object()
            .ok_or_else(|| RuleError::bad_request("无效的干员形态配置"))?;
        for (id, choice) in patches {
            let owned = &character["tmpl"][id];
            if !choice.is_object()
                || !owned.is_object()
                || !template_unlocked(state, package, id)
                || !valid_slot_choice(choice, owned)
            {
                return Err(locked());
            }
        }
    }
    Ok(SelectedSlot {
        instance,
        char_id: char_id.to_owned(),
        value: json!({
            "charInstId":instance, "currentTmpl":template,
            "skillIndex":slot["skillIndex"].as_i64().or_else(|| form["defaultSkillIndex"].as_i64()).unwrap_or(-1),
            "currentEquip":slot["currentEquip"].as_str().or_else(|| form["currentEquip"].as_str()).unwrap_or_default(),
        }),
    })
}

fn valid_slot_choice(choice: &Value, owned: &Value) -> bool {
    let valid_skill = choice
        .get("skillIndex")
        .and_then(Value::as_i64)
        .is_none_or(|index| {
            index == -1
                || usize::try_from(index)
                    .ok()
                    .and_then(|index| owned["skills"].get(index))
                    .is_some_and(|skill| {
                        matches!(skill["unlock"], Value::Bool(true)) || skill["unlock"] == 1
                    })
        });
    let valid_equip = choice
        .get("currentEquip")
        .and_then(Value::as_str)
        .is_none_or(|id| {
            id.is_empty()
                || owned["equip"][id]["locked"] == 0
                || owned["equip"][id]["locked"] == false
        });
    valid_skill && valid_equip
}
