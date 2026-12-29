use dtnext_rules_core::prelude::*;

#[track_caller]
pub(crate) fn unlock_name_card_skin(state: &mut PlayerState, id: &str) -> RuleResult {
    let unlocked = state.set_value(&["nameCardStyle", "skin", "state", id, "unlock"], json!(true))?;
    // progress 是可空的解锁任务进度，已存在时保留原记录。
    let progress = ["nameCardStyle", "skin", "state", id, "progress"];
    if !state.contains(&progress) {
        state.set_value(&progress, Value::Null)?;
    }
    if unlocked {
        state.record_grant(id, "NAME_CARD_SKIN", 1);
    }
    Ok(())
}

#[track_caller]
pub(super) fn grant_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    let id = reward.id.as_str();
    let ty = reward.item_type.as_str();
    let version = state.version();
    match ty {
        "LIMITED_BUFF" => {
            let pkg = package.or_internal("后勤许可证需要内容包")?;
            if !crate::battle::permit::grant(state, pkg, now, reward)? {
                return Ok(false);
            }
        }
        "MAGAZINE_LEAF" | "STICKER" => {
            super::gallery::grant_gallery_item(state, package, now, reward)?;
        }
        "AUTOCHESS_SKIN" => {
            let pkg = package.or_internal("卫戍终端主题奖励需要内容包")?;
            let skin = dtnext_rules_core::gallery::item_definition(pkg, ty, id)
                .or_internal("卫戍终端主题定义缺失")?;
            RuleError::internal_if(reward.count != 1 || skin.str("Id") != Some(id), "卫戍终端主题奖励配置无效")?;
            RuleError::reject_if(skin.i64("SkinStartTime").is_some_and(|start| start > now), "卫戍终端主题尚未开放")?;
            let path = ["autochessPerm", "skins", id];
            if let Some(owned) = state.get(&path) {
                RuleError::internal_if(!owned.is_object(), "卫戍终端主题存档无效")?;
            } else {
                state.set_value(&path, json!({"unlockTs": now, "voiceLan": 0}))?;
                crate::system_push::enqueue(state, "unlockAutoChessSkin", json!({"skinId":id}))?;
            }
        }
        "EMOTICON_SET" => {
            let pkg = package.or_internal("表情套组奖励需要内容包")?;
            RuleError::internal_if(reward.count != 1
                || dtnext_rules_core::item::item_type_name(pkg, id).as_deref() != Some(ty), "表情套组奖励配置无效")?;
            let path = ["emoticon", "unlockTheme"];
            let mut themes = state
                .get(&path)
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default();
            if themes.iter().any(|theme| theme == id) {
                return Ok(false);
            }
            themes.push(serde_json::json!(id));
            state.set_value(&path, serde_json::Value::Array(themes))?;
        }
        "FURN" => {
            let count_path = ["building", "furniture", id, "count"];
            let in_use_path = ["building", "furniture", id, "inUse"];
            let cur = state.get_i64_or_zero(&count_path);
            state.set_i64(&count_path, cur.saturating_add(reward.count))?;
            if !state.contains(&in_use_path) {
                state.set_i64(&in_use_path, 0)?;
            }
            state.set_i64(&["building", "solution", "furnitureTs", id], now)?;
        }
        "CHAR_SKIN" => {
            if !state.owns_skin(id) {
                state.set_i64(&["skin", "characterSkins", id], 1)?;
                state.set_i64(&["skin", "skinTs", id], now)?;
            }
        }
        "NAME_CARD_SKIN" => {
            let package = package.or_internal("名片皮肤奖励需要内容包")?;
            RuleError::internal_if(
                reward.count != 1
                    || dtnext_rules_core::gallery::item_definition(package, ty, id).is_none(),
                "名片皮肤奖励定义无效",
            )?;
            unlock_name_card_skin(state, id)?;
            return Ok(true);
        }
        "HOME_BACKGROUND" | "HOME_THEME" => {
            let path = if ty == "HOME_THEME" {
                ["homeTheme", "themes", id]
            } else {
                ["background", "bgs", id]
            };
            crate::home::unlock_appearance(state, path, now)?;
        }
        _ => {
            dtnext_rules_core::item::grant(state, package, now, id, ty, reward.count)?;
            return Ok(true);
        }
    }
    if state.version() != version {
        state.record_grant(id, ty, reward.count);
    }
    Ok(true)
}
