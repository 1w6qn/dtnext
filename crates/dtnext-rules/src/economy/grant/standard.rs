//! 普通物品入账与收藏包内容解析。

use dtnext_data::Package;
use dtnext_rules_core::reward::{RewardBundle, ITEM_TYPE_ENUM};
use dtnext_rules_core::tables::ITEM_TABLE;
use dtnext_state::PlayerState;

use crate::RuleError;

/// 收藏包份数已乘包数。缺少配置返回 `None`，由发奖入口决定是否拒绝整包。
pub(super) fn uni_collection_contents(
    package: &Package,
    item_id: &str,
    pack_count: i64,
) -> Option<Vec<RewardBundle>> {
    let content = package
        .record(ITEM_TABLE, "UniCollectionInfo", item_id)?
        .list("UniqueItem")?;
    let mut out: Vec<RewardBundle> = Vec::with_capacity(content.len());
    for index in 0..content.len() {
        let Some(bundle) = content.table(index) else {
            continue;
        };
        let Some(content_id) = bundle.str("Id") else {
            continue;
        };
        let count = bundle
            .i64("Count")
            .unwrap_or(1)
            .max(0)
            .saturating_mul(pack_count)
            .min(9999);
        if content_id.is_empty() || count <= 0 {
            continue;
        }
        let content_type = bundle
            .i64("Type")
            .and_then(|value| package.enum_name(ITEM_TYPE_ENUM, value))
            .map(str::to_string)
            .or_else(|| bundle.str("Type").map(str::to_string));
        let Some(content_type) = content_type else {
            tracing::warn!(
                item = item_id,
                content = content_id,
                "reward granting: UNI_COLLECTION content type unknown; entry skipped"
            );
            continue;
        };
        out.push(RewardBundle::new(content_id, count, content_type));
    }
    Some(out)
}

pub(super) fn grant_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let id = reward.id.as_str();
    let ty = reward.item_type.as_str();
    match ty {
        "EMOTICON_SET" => {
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
            Ok(true)
        }
        "FURN" => {
            let count_path = ["building", "furniture", id, "count"];
            let in_use_path = ["building", "furniture", id, "inUse"];
            let cur = state.get_i64(&count_path).unwrap_or(0);
            state.set_i64(&count_path, cur.saturating_add(reward.count))?;
            if !state.contains(&in_use_path) {
                state.set_i64(&in_use_path, 0)?;
            }
            state.set_i64(&["building", "solution", "furnitureTs", id], now)?;
            Ok(true)
        }
        "CHAR_SKIN" => {
            state.set_i64(&["skin", "characterSkins", id], 1)?;
            state.set_i64(&["skin", "skinTs", id], now)?;
            Ok(true)
        }
        "HOME_BACKGROUND" => {
            state.set_value(
                &["background", "bgs", id],
                serde_json::json!({ "unlock": now }),
            )?;
            Ok(true)
        }
        "HOME_THEME" => {
            if !state.contains(&["homeTheme", "themes", id]) {
                state.set_value(&["homeTheme", "themes", id], serde_json::json!({"unlock": now}))?;
            }
            Ok(true)
        }
        _ => {
            dtnext_rules_core::item::grant(state, package, now, id, ty, reward.count)?;
            Ok(true)
        }
    }
}
