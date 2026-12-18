//! 客户端编队槽位的解析和规范化。各玩法自行校验编队资格。

use crate::RuleError;
use serde_json::{json, Map, Value};

/// 编队槽位（归一化后写回存档的形状，字段对齐客户端 PlayerSquadItem）。
#[derive(Debug, Clone, PartialEq)]
pub struct SquadSlot {
    pub char_inst_id: i64,
    pub skill_index: i64,
    pub current_equip: Option<String>,
    pub current_tmpl: Option<String>,
    pub tmpl: Option<Value>,
}

/// 请求/存档使用 C# int；缺省值仅用于客户端合法省略的字段，不吞掉错误类型。
fn slot_skill_index(item: &Value) -> Result<i64, RuleError> {
    let value = match item.get("skillIndex") {
        None => 0,
        Some(value) => value
            .as_i64()
            .ok_or_else(|| RuleError::bad_request("skillIndex 必须是整数"))?,
    };
    if i32::try_from(value).is_err() {
        return Err(RuleError::bad_request("skillIndex 超出客户端整数范围"));
    }
    Ok(value)
}

fn slot_string(item: &Value, field: &str) -> Result<Option<String>, RuleError> {
    match item.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok((!text.is_empty()).then(|| text.clone())),
        Some(_) => Err(RuleError::bad_request(format!(
            "{field} 必须是字符串或 null"
        ))),
    }
}

/// RequestSquadSlot.Patch / PlayerSquadTmpl 仅含 skillIndex 与 currentEquip。
/// 不把任意 JSON 写进强类型模板字典，否则后续同步会导致客户端反序列化失败。
fn slot_templates(item: &Value) -> Result<Option<Value>, RuleError> {
    let templates = match item.get("tmpl") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(RuleError::bad_request("tmpl 必须是对象或 null")),
    };
    let mut normalized = Map::new();
    for (id, template) in templates {
        if id.is_empty() || !template.is_object() {
            return Err(RuleError::bad_request("tmpl 必须由非空模板 id 映射到对象"));
        }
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

/// 把请求里的 slots 数组解析成槽位（类型不符 → 400），保留有位置语义的 null 空槽。
pub fn parse_slots(slots: &Value) -> Result<Vec<Option<SquadSlot>>, RuleError> {
    let Some(items) = slots.as_array() else {
        return Err(RuleError::bad_request("slots 必须是数组"));
    };
    if items.len() > 12 {
        return Err(RuleError::bad_request("编队最多包含 12 个槽位"));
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
    let Some(char_inst_id) = item.get("charInstId").and_then(Value::as_i64) else {
        return Err(RuleError::bad_request("编队槽位缺少 charInstId"));
    };
    if i32::try_from(char_inst_id).is_err() {
        return Err(RuleError::bad_request("charInstId 超出客户端整数范围"));
    }
    let skill_index = slot_skill_index(item)?;
    let current_equip = slot_string(item, "currentEquip")?;
    let current_tmpl = slot_string(item, "currentTmpl")?;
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
