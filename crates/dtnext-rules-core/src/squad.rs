use std::collections::BTreeSet;

use crate::RuleError;
use dtnext_state::{PlayerState, STANDARD_SQUAD_SLOTS};
use serde_json::{json, Map, Value};

#[derive(Debug, Clone, PartialEq)]
pub struct SquadSlot {
    pub char_inst_id: i64,
    pub skill_index: i64,
    pub current_equip: Option<String>,
    pub current_tmpl: Option<String>,
    pub tmpl: Option<Value>,
}

pub fn slot_skill_index(item: &Map<String, Value>) -> Result<i64, RuleError> {
    // 原生请求省略 skillIndex 时使用第一技能。
    match item.get("skillIndex") {
        None => Ok(0),
        Some(value) => value.as_i64().ok_or_else(|| RuleError::bad_request("skillIndex 必须是整数")),
    }
}

pub fn slot_string<'a>(item: &'a Map<String, Value>, field: &str) -> Result<Option<&'a str>, RuleError> {
    match item.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok((!text.is_empty()).then_some(text.as_str())),
        Some(_) => Err(RuleError::bad_request(format!(
            "{field} 必须是字符串或 null"
        ))),
    }
}

/// RequestSquadSlot.Patch / PlayerSquadTmpl 仅含 skillIndex 与 currentEquip。
/// 不把任意 JSON 写进强类型模板字典，否则后续同步会导致客户端反序列化失败。
fn slot_templates(item: &Map<String, Value>) -> Result<Option<Value>, RuleError> {
    let templates = match item.get("tmpl") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(RuleError::bad_request("tmpl 必须是对象或 null")),
    };
    let mut normalized = Map::new();
    for (id, template) in templates {
        let template = template.as_object()
            .ok_or_else(|| RuleError::bad_request("编队模板必须是对象"))?;
        normalized.insert(
            id.clone(),
            json!({
                "skillIndex": slot_skill_index(template)?,
                "currentEquip": slot_string(template, "currentEquip")?,
            }),
        );
    }
    Ok(Some(Value::Object(normalized)))
}

/// null 空槽有位置语义。
pub fn parse_slots(slots: &Value) -> Result<Vec<Option<SquadSlot>>, RuleError> {
    let Some(items) = slots.as_array() else {
        return Err(RuleError::bad_request("slots 必须是数组"));
    };
    if items.len() > STANDARD_SQUAD_SLOTS {
        return Err(RuleError::bad_request(format!("编队最多包含 {STANDARD_SQUAD_SLOTS} 个槽位")));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if item.is_null() {
            out.push(None);
            continue;
        }
        out.push(Some(parse_squad_slot(item)?));
    }
    Ok(out)
}

pub fn parse_squad_slot(item: &Value) -> Result<SquadSlot, RuleError> {
    let item = item.as_object().ok_or_else(|| RuleError::bad_request("编队槽位必须是对象"))?;
    let char_inst_id = item.get("charInstId").and_then(Value::as_i64)
        .ok_or_else(|| RuleError::bad_request("编队槽位缺少 charInstId"))?;
    let skill_index = slot_skill_index(item)?;
    let current_equip = slot_string(item, "currentEquip")?.map(str::to_owned);
    let current_tmpl = slot_string(item, "currentTmpl")?.map(str::to_owned);
    let tmpl = slot_templates(item)?;
    if let Some(id) = &current_tmpl {
        if tmpl.as_ref().and_then(|templates| templates.get(id)).is_none() {
            return Err(RuleError::bad_request("currentTmpl 缺少对应 tmpl 配置"));
        }
    }
    Ok(SquadSlot {
        char_inst_id,
        skill_index,
        current_equip,
        current_tmpl,
        tmpl,
    })
}

pub fn slot_json(slot: &SquadSlot) -> Value {
    let mut map = Map::new();
    map.insert("charInstId".to_string(), json!(slot.char_inst_id));
    map.insert("skillIndex".to_string(), json!(slot.skill_index));
    map.insert(
        "currentEquip".to_string(),
        match &slot.current_equip {
            Some(id) => Value::String(id.clone()),
            None => Value::Null,
        },
    );
    if let Some(current_tmpl) = &slot.current_tmpl {
        map.insert(
            "currentTmpl".to_string(),
            Value::String(current_tmpl.clone()),
        );
    }
    if let Some(tmpl) = &slot.tmpl {
        map.insert("tmpl".to_string(), tmpl.clone());
    }
    Value::Object(map)
}

/// 旧档可能有重复槽位，同一实例只累计一次信赖。
pub fn squad_inst_ids(squad: &Value) -> Vec<i64> {
    let Some(slots) = squad.get("slots").and_then(Value::as_array) else {
        return Vec::new();
    };
    slots
        .iter()
        .filter_map(|slot| slot.get("charInstId").and_then(Value::as_i64))
        .filter(|id| *id > 0)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub fn squad_char_stats(state: &mut PlayerState, squad: &Value) -> Vec<(String, i64, i64)> {
    let Some(slots) = squad.get("slots").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for slot in slots {
        let Some(inst) = slot.get("charInstId").and_then(Value::as_i64) else {
            continue;
        };
        let key = inst.to_string();
        let Some(entry) = state.get(&["troop", "chars", key.as_str()]) else {
            continue;
        };
        let Some(char_id) = entry.get("charId").and_then(Value::as_str) else {
            continue;
        };
        let phase = entry
            .get("evolvePhase")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let level = entry.get("level").and_then(Value::as_i64).unwrap_or(0);
        out.push((char_id.to_string(), phase, level));
    }
    out
}
