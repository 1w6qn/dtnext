//! 名片编辑（/businessCard/editNameCard）：按 flag 写 nameCardStyle 对应字段。
//!
//! 语义对齐参考实现 social-manager.ts editNameCard + _assertNameCardIds：
//! - flag 1 组件 → nameCardStyle.componentOrder（逐项校验 removable/fixed 组件表）；
//! - flag 2 皮肤 → nameCardStyle.skin.selected（校验 skinData）；
//! - flag 4 杂项 → nameCardStyle.misc（整对象写入，客户端形状自由）。
//! 非对应模式客户端会显式传 null：形状不符时**不写**（不做 422，避免误伤合法请求）。
//!
//! 权威表：display_meta_table 根记录 → NameCardV2Data → SkinData / RemovableModuleData /
//! FixedModuleData（都是 vec<dict<string, ...>>，按字典条目 Key 取值）。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::RuleError;

pub const DISPLAY_META_TABLE: &str = "display_meta_table";
pub const DISPLAY_META_CLASS: &str = "clz_Torappu_DisplayMetaData";

/// 名片 id 类别（皮肤 / 组件）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameCardKind {
    Skin,
    Component,
}

fn dict_keys(package: &Package, field: &str) -> Vec<String> {
    let Some(root) = package.root_record(DISPLAY_META_TABLE, DISPLAY_META_CLASS) else {
        return Vec::new();
    };
    let Some(card) = root.table("NameCardV2Data") else {
        return Vec::new();
    };
    let Some(list) = card.list(field) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        if let Some(entry) = list.table(index) {
            if let Some(key) = entry.str("Key") {
                out.push(key.to_string());
            }
        }
    }
    out
}

fn known(kind: NameCardKind, package: &Package, id: &str) -> bool {
    match kind {
        NameCardKind::Skin => dict_keys(package, "SkinData").iter().any(|key| key == id),
        NameCardKind::Component => {
            dict_keys(package, "RemovableModuleData").iter().any(|key| key == id)
                || dict_keys(package, "FixedModuleData").iter().any(|key| key == id)
        }
    }
}

fn validate(package: Option<&Package>, kind: NameCardKind, id: &str) -> Result<(), RuleError> {
    let Some(package) = package else {
        return Err(RuleError::internal("内容包未加载，无法校验名片 id"));
    };
    if known(kind, package, id) {
        return Ok(());
    }
    Err(RuleError::bad_request(match kind {
        NameCardKind::Skin => format!("未知名片皮肤：{id}"),
        NameCardKind::Component => format!("未知名片组件：{id}"),
    }))
}

/// 编辑名片；返回是否写入（形状不符 / 未知 flag → false，不报错）。
pub fn edit_name_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    flag: i64,
    content: &Value,
) -> Result<bool, RuleError> {
    let Some(content) = content.as_object() else {
        return Ok(false);
    };
    match flag {
        1 => {
            let Some(Value::Array(components)) = content.get("component") else {
                return Ok(false);
            };
            let mut ids: Vec<String> = Vec::with_capacity(components.len());
            for component in components {
                let Some(id) = component.as_str() else {
                    return Ok(false);
                };
                validate(package, NameCardKind::Component, id)?;
                ids.push(id.to_string());
            }
            let changed = state.set_value(
                &["nameCardStyle", "componentOrder"],
                Value::Array(ids.into_iter().map(Value::String).collect()),
            )?;
            // 任务事件：编辑名片（EditBusinessCard）。
            if changed {
                if let Some(package) = package {
                    crate::mission::on_edit_business_card(state, package)?;
                }
            }
            Ok(changed)
        }
        2 => {
            let Some(skin) = content.get("skinId").and_then(Value::as_str) else {
                return Ok(false);
            };
            if skin.is_empty() {
                return Ok(false);
            }
            validate(package, NameCardKind::Skin, skin)?;
            let changed =
                state.set_value(&["nameCardStyle", "skin", "selected"], Value::String(skin.to_string()))?;
            // 任务事件：编辑名片（EditBusinessCard）。
            if changed {
                if let Some(package) = package {
                    crate::mission::on_edit_business_card(state, package)?;
                }
            }
            Ok(changed)
        }
        4 => match content.get("misc") {
            Some(misc) if misc.is_object() => {
                let changed = state.set_value(&["nameCardStyle", "misc"], misc.clone())?;
                // 任务事件：编辑名片（EditBusinessCard）。
                if changed {
                    if let Some(package) = package {
                        crate::mission::on_edit_business_card(state, package)?;
                    }
                }
                Ok(changed)
            }
            _ => Ok(false),
        },
        _ => Ok(false),
    }
}
