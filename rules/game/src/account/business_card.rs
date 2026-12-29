use std::collections::HashSet;
use dtnext_rules_core::prelude::*;

pub use dtnext_rules_core::tables::DISPLAY_META_TABLE;

const COMPONENT_ORDER: i64 = 1;
const SKIN_ID: i64 = 2;
const MISC: i64 = 4;
const SKIN_TMPL: i64 = 8;
const ALL_FLAGS: i64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameCardKind {
    Skin,
    Component,
}

fn card_data(package: &Package) -> RuleResult<Record<'_>> {
    package
        .root(DISPLAY_META_TABLE)
        .and_then(|root| root.table("NameCardV2Data")).or_internal("内容包缺少名片配置")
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

// 已有分区即使为 null 也属于存档，不能重新发放初始主题。
pub(crate) fn initialize_default(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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
    let skin = some_or!(card_entry(data, NameCardKind::Skin, id), return Ok(()));
    let show_detail = some_or!(skin.bool("DefaultShowDetail"), return Ok(()));
    // FBO 会省略零值和 false，确认内置主题还需检查解锁条件和排期均为空。
    if skin.str("Id") != Some(id)
        || skin.i64("UnlockConditionCnt") != Some(0)
        || skin.bool("IsTimeLimit") != Some(false)
        || !skin.list("UnlockDescList").is_some_and(|list| list.is_empty())
        || !skin.list("TimeLimitInfoList").is_some_and(|list| list.is_empty())
        || !skin.i64("SkinTmplCnt").is_some_and(|count| count > 0)
        || skin.i64("SkinStartTime").is_none_or(|since| since > now)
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

fn owned_skin<'a>(state: &mut PlayerState, data: Record<'a>, id: &str) -> RuleResult<Record<'a>> {
    let skin = card_entry(data, NameCardKind::Skin, id)
        .ok_or_else(|| RuleError::bad_request(format!("未知名片皮肤：{id}")))?;
    if state.get(&["nameCardStyle", "skin", "state", id, "unlock"]).as_ref().and_then(boolean)
        != Some(true)
    {
        return Err(RuleError::bad_request(format!("名片皮肤未解锁：{id}")));
    }
    Ok(skin)
}

#[derive(Default)]
struct CardEdit<'a> {
    order: Option<&'a Value>,
    selected: Option<&'a str>,
    template: Option<(&'a str, i64)>,
    misc: Vec<(&'static str, bool)>,
}

impl CardEdit<'_> {
    fn apply(self, state: &mut PlayerState) -> RuleResult<bool> {
        let root = &["nameCardStyle"];
        let mut changed = false;
        if let Some(order) = self.order {
            changed |= state.set_value_with_delta_root(root, &["componentOrder"], order)?;
        }
        if let Some(id) = self.selected {
            changed |= state.set_value_with_delta_root(root, &["skin", "selected"], json!(id))?;
        }
        if let Some((id, template)) = self.template {
            changed |= state.set_value_with_delta_root(root, &["skin", "tmpl", id], json!(template))?;
        }
        for (key, value) in self.misc {
            changed |= state.set_value_with_delta_root(root, &["misc", key], json!(value))?;
        }
        if !state.contains(root) {
            changed |= state.set_value(root, json!({}))?;
        }
        Ok(changed)
    }
}

// 客户端会给 EditNameCardFlag 未选中的字段传 null。选中字段格式错误时按协议忽略整次编辑，业务校验失败才报错。
pub fn edit_name_card(
    state: &mut PlayerState,
    package: Option<&Package>,
    flag: i64,
    content: &Value,
) -> RuleResult<bool> {
    if flag <= 0 || flag & !ALL_FLAGS != 0 {
        return Ok(false);
    }
    let content = some_or!(content.as_object(), return Ok(false));
    let package = package.or_internal("内容包未加载，无法校验名片")?;
    let data = card_data(package)?;
    RuleError::internal_if(
        state.contains(&["nameCardStyle"]) && state.object_len(&["nameCardStyle"]).is_none(),
        "nameCardStyle 存档必须是对象",
    )?;
    let mut edit = CardEdit::default();

    if flag & COMPONENT_ORDER != 0 {
        let Some(Value::Array(components)) = content.get("component") else {
            return Ok(false);
        };
        let limit = data
            .table("Consts")
            .and_then(|constants| constants.i64("RemovableModuleMaxCount"))
            .and_then(|limit| usize::try_from(limit).ok()).or_internal("名片组件数量上限无效")?;
        RuleError::reject_if(components.len() > limit, "名片组件数量超过上限")?;
        let mut seen = HashSet::with_capacity(components.len());
        for component in components {
            let id = some_or!(component.as_str(), return Ok(false));
            if card_entry(data, NameCardKind::Component, id).is_none() {
                return Err(RuleError::bad_request(format!("未知可移除名片组件：{id}")));
            }
            if !seen.insert(id) {
                return Err(RuleError::bad_request(format!("名片组件重复：{id}")));
            }
        }
        edit.order = content.get("component");
    }

    if flag & (SKIN_ID | SKIN_TMPL) != 0 {
        let id = some_or!(content.field_str("skinId"), return Ok(false));
        if id.is_empty() {
            return Ok(false);
        }
        let skin_data = owned_skin(state, data, id)?;
        if flag & SKIN_ID != 0 {
            edit.selected = Some(id);
        }
        if flag & SKIN_TMPL != 0 {
            let template = some_or!(content.field_i64("skinTmpl"), return Ok(false));
            let count = skin_data
                .i64("SkinTmplCnt").filter(|count| *count > 0).or_internal("名片皮肤模板数量无效")?;
            RuleError::reject_if(template < 0 || template >= count, "名片皮肤模板编号超出范围")?;
            RuleError::internal_if(
                state.object_row(&["nameCardStyle", "skin", "tmpl"]).is_some_and(|row| !row.is_object()),
                "名片 tmpl 必须是对象",
            )?;
            edit.template = Some((id, template));
        }
    }

    if flag & MISC != 0 {
        let misc = some_or!(content.field_object("misc"), return Ok(false));
        // 旧档用 0/1 表示布尔值。语义相同时保留原表示，避免无效编辑推进任务。
        for field in ["showDetail", "showBirthday"] {
            if let Some(value) = misc.get(field) {
                edit.misc.push((field, some_or!(boolean(value), return Ok(false))));
            }
        }
        if !edit.misc.is_empty() {
            if let Some(stored) = state.object_row(&["nameCardStyle", "misc"]) {
                RuleError::internal_if(!stored.is_object(), "名片 misc 必须是对象")?;
                edit.misc.retain(|(key, value)| stored.get_value(key).as_ref().and_then(boolean) != Some(*value));
            }
        }
    }

    let changed = edit.apply(state)?;
    if changed {
        dtnext_rules_core::mission::on_edit_business_card(state, package)?;
    }
    Ok(changed)
}
