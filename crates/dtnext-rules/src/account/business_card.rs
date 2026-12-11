//! 名片编辑：按原生 EditNameCardFlag 位掩码隔离字段，全部校验后一次写入。
//!
//! 组件顺序只包含可移除模块；固定模块由皮肤配置决定。皮肤必须已拥有；
//! 模板写入 skin.tmpl[skinId]，不会在没有 SKIN_ID 标志时更换当前皮肤。
//! 客户端在未选中的模式字段显式传 null，这些字段不参与校验或写入。

use std::collections::HashSet;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};

use crate::RuleError;

pub const DISPLAY_META_TABLE: &str = "display_meta_table";
pub const DISPLAY_META_CLASS: &str = "clz_Torappu_DisplayMetaData";

const COMPONENT_ORDER: i64 = 1;
const SKIN_ID: i64 = 2;
const MISC: i64 = 4;
const SKIN_TMPL: i64 = 8;
const ALL_FLAGS: i64 = 15;

/// 名片 id 类别（皮肤 / 组件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameCardKind {
    Skin,
    Component,
}

fn card_data(package: &Package) -> Result<Record<'_>, RuleError> {
    package
        .root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS)
        .and_then(|root| root.table("NameCardV2Data"))
        .ok_or_else(|| RuleError::internal("内容包缺少名片配置"))
}

fn card_entry<'a>(data: Record<'a>, kind: NameCardKind, id: &str) -> Option<Record<'a>> {
    let field = match kind {
        NameCardKind::Skin => "SkinData",
        NameCardKind::Component => "RemovableModuleData",
    };
    let entries = data.list(field)?;
    (0..entries.len()).find_map(|index| {
        let entry = entries.table(index)?;
        (entry.str("Key") == Some(id))
            .then(|| entry.table("Value"))
            .flatten()
    })
}

/// Seed only the authored built-in theme for a fresh role. An existing partition,
/// including an explicit null, belongs to the save and must not be replaced.
pub(crate) fn initialize_default(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if state.contains(&["nameCardStyle"]) {
        return Ok(());
    }
    let Ok(data) = card_data(package) else {
        return Ok(());
    };
    let Some(id) = data
        .table("Consts")
        .and_then(|row| row.str("DefaultNameCardSkinId"))
        .filter(|id| !id.is_empty())
    else {
        return Ok(());
    };
    let Some(skin) = card_entry(data, NameCardKind::Skin, id) else {
        return Ok(());
    };
    let Some(show_detail) = skin.bool("DefaultShowDetail") else {
        return Ok(());
    };
    // The bundled FBO omits zero/false scalars. Require the authored empty
    // condition and schedule lists as well as the scalar checks.
    if skin.str("Id") != Some(id)
        || skin.i64("UnlockConditionCnt").unwrap_or_default() != 0
        || skin.bool("IsTimeLimit").unwrap_or_default()
        || !skin.string_list("UnlockDescList").is_some_and(|list| list.is_empty())
        || !skin.list("TimeLimitInfoList").is_some_and(|list| list.is_empty())
        || !skin.i64("SkinTmplCnt").is_some_and(|count| count > 0)
        || skin.i64("SkinStartTime").is_some_and(|since| since > now)
    {
        return Ok(());
    }

    state.set_value(
        &["nameCardStyle"],
        json!({
            "componentOrder": [],
            "skin": { "selected": id, "state": { (id): { "unlock": true, "progress": null } }, "tmpl": {} },
            "misc": { "showDetail": show_detail, "showBirthday": false }
        }),
    )?;
    Ok(())
}

fn boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(value) => Some(*value),
        Value::Number(_) if value.as_i64() == Some(0) => Some(false),
        Value::Number(_) if value.as_i64() == Some(1) => Some(true),
        _ => None,
    }
}

fn owned_skin<'a>(style: &Value, data: Record<'a>, id: &str) -> Result<Record<'a>, RuleError> {
    let skin = card_entry(data, NameCardKind::Skin, id)
        .ok_or_else(|| RuleError::bad_request(format!("未知名片皮肤：{id}")))?;
    if style
        .get("skin")
        .and_then(|value| value.get("state"))
        .and_then(|value| value.get(id))
        .and_then(|value| value.get("unlock"))
        .and_then(boolean)
        != Some(true)
    {
        return Err(RuleError::bad_request(format!("名片皮肤未解锁：{id}")));
    }
    Ok(skin)
}

fn object_field<'a>(
    object: &'a mut Map<String, Value>,
    field: &str,
) -> Result<&'a mut Map<String, Value>, RuleError> {
    if !object.contains_key(field) {
        object.insert(field.to_string(), Value::Object(Map::new()));
    }
    object
        .get_mut(field)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::internal(format!("名片 {field} 必须是对象")))
}

/// 原生 EditNameCardFlag 是可组合的位掩码。未选中字段忽略；选中字段形状不符时
/// 保持兼容空操作，业务校验失败则报错。所有修改先落在克隆值，避免组合请求部分生效。
pub fn edit_name_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    flag: i64,
    content: &Value,
) -> Result<bool, RuleError> {
    if flag <= 0 || flag & !ALL_FLAGS != 0 {
        return Ok(false);
    }
    let Some(content) = content.as_object() else {
        return Ok(false);
    };
    let package = package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验名片"))?;
    let data = card_data(package)?;
    let mut style = state.get(&["nameCardStyle"]).unwrap_or_else(|| json!({}));
    if !style.is_object() {
        return Err(RuleError::internal("nameCardStyle 存档必须是对象"));
    }

    if flag & COMPONENT_ORDER != 0 {
        let Some(Value::Array(components)) = content.get("component") else {
            return Ok(false);
        };
        let limit = data
            .table("Consts")
            .and_then(|constants| constants.i64("RemovableModuleMaxCount"))
            .and_then(|limit| usize::try_from(limit).ok())
            .ok_or_else(|| RuleError::internal("名片组件数量上限无效"))?;
        if components.len() > limit {
            return Err(RuleError::bad_request("名片组件数量超过上限"));
        }
        let mut seen = HashSet::with_capacity(components.len());
        for component in components {
            let Some(id) = component.as_str() else {
                return Ok(false);
            };
            if card_entry(data, NameCardKind::Component, id).is_none() {
                return Err(RuleError::bad_request(format!("未知可移除名片组件：{id}")));
            }
            if !seen.insert(id) {
                return Err(RuleError::bad_request(format!("名片组件重复：{id}")));
            }
        }
        style["componentOrder"] = Value::Array(components.clone());
    }

    if flag & (SKIN_ID | SKIN_TMPL) != 0 {
        let Some(id) = content.get("skinId").and_then(Value::as_str) else {
            return Ok(false);
        };
        if id.is_empty() {
            return Ok(false);
        }
        let skin_data = owned_skin(&style, data, id)?;
        if flag & SKIN_ID != 0 {
            let skin = object_field(style.as_object_mut().expect("style object checked"), "skin")?;
            skin.insert("selected".to_string(), Value::String(id.to_string()));
        }
        if flag & SKIN_TMPL != 0 {
            let Some(template) = content.get("skinTmpl").and_then(Value::as_i64) else {
                return Ok(false);
            };
            let count = skin_data
                .i64("SkinTmplCnt")
                .filter(|count| *count > 0)
                .ok_or_else(|| RuleError::internal("名片皮肤模板数量无效"))?;
            if template < 0 || template >= count {
                return Err(RuleError::bad_request("名片皮肤模板编号超出范围"));
            }
            let skin = object_field(style.as_object_mut().expect("style object checked"), "skin")?;
            let templates = object_field(skin, "tmpl")?;
            templates.insert(id.to_string(), json!(template));
        }
    }

    if flag & MISC != 0 {
        let Some(misc) = content.get("misc").and_then(Value::as_object) else {
            return Ok(false);
        };
        // PlayerNameCardMisc 只定义这两个布尔字段。兼容已有存档及请求中的 0/1；
        // 不同表现但语义相同的值保留原表示，避免无变化请求推进任务。
        let mut updates = Vec::new();
        for field in ["showDetail", "showBirthday"] {
            if let Some(value) = misc.get(field) {
                let Some(value) = boolean(value) else {
                    return Ok(false);
                };
                updates.push((field, value));
            }
        }
        if !updates.is_empty() {
            let stored =
                object_field(style.as_object_mut().expect("style object checked"), "misc")?;
            for (field, value) in updates {
                if stored.get(field).and_then(boolean) != Some(value) {
                    stored.insert(field.to_string(), Value::Bool(value));
                }
            }
        }
    }

    let changed = state.set_value(&["nameCardStyle"], style)?;
    if changed {
        crate::mission::on_edit_business_card(state, package)?;
    }
    Ok(changed)
}
