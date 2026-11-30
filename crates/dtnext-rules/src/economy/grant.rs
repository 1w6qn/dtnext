//! 奖励发放（gain item 管道的最小实现）。
//!
//! 与 `item.rs` 的消耗侧互补：任务/邮件/兑换等奖励按 `ItemBundle { id, count, type }`
//! 入账。类型分派对齐参考实现 `D:/develop/DoctorateTs/app/game/kernel/inventory.ts`：
//!
//! - status 型（GOLD/DIAMOND/DIAMOND_SHD/HGG_SHD/LGG_SHD/SOCIAL_PT/TKT_* 等）→ `status` 字段；
//! - `AP_GAMEPLAY` → 先补自然恢复再叠加（与 `item::grant_ap` 同口径）；
//! - `FURN` → `building.furniture[id].count` 累加 + `building.solution.furnitureTs[id] = now`；
//! - `CHAR_SKIN` → `skin.characterSkins[id] = 1` + `skin.skinTs[id] = now`；
//! - consumable 型（AP_SUPPLY/RENAMING_CARD/...）→ `consumable[id][""].count`；
//! - 其它（MATERIAL/CARD_EXP/PLOT_ITEM/SO_CHAR_EXP/...）→ `inventory[id]`。
//!
//! - `CHAR` → 走 `char_grant::grant_char` 入队/重复结算（新干员发凭证、重复发潜能道具），
//!   需要内容包；缺包时 fail-closed 跳过并记 warn。
//! - `PLAYER_AVATAR` → `avatar.avatar_icon[id] = { ts: now, src: "other" }`；
//! - `UNI_COLLECTION`（家具收藏包）→ 读 `item_table.UniCollectionInfo[id].UniqueItem`（实测 55 条、
//!   内容物全为 `FURN`），按 `type = ItemTypeName(唯一物品 type)` 逐条递归发放，份数乘收藏包数量；
//!   缺配置时 fail-closed（不发并记 warn），不臆造内容物。

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;

use crate::item::{grant_ap, is_consumable_type, status_field};
use crate::{GrantedItem, RuleError};

/// 内容包物品类型枚举；未知值沿用奖励定义的 MATERIAL 缺省。
pub(crate) fn item_type_name(package: &Package, value: i64) -> String {
    package
        .enum_name(crate::item::ITEM_TYPE_ENUM, value)
        .unwrap_or("MATERIAL")
        .to_string()
}

/// 一条奖励定义（`MissionTable` 的 `MissionDisplayRewards` / `ItemBundle` 同形）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct RewardBundle {
    pub id: String,
    pub count: i64,
    #[serde(rename = "type")]
    pub item_type: String,
}

impl RewardBundle {
    pub fn new(id: impl Into<String>, count: i64, item_type: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            count,
            item_type: item_type.into(),
        }
    }

    /// 解码官方 ItemBundle；缺字段保留原有缺省，不在转换时过滤奖励。
    pub(crate) fn from_record(package: &Package, bundle: Record<'_>) -> Self {
        Self {
            id: bundle.str("Id").unwrap_or("").to_string(),
            count: bundle.i64("Count").unwrap_or(0),
            item_type: item_type_name(package, bundle.i64("Type").unwrap_or(0)),
        }
    }

    /// 按内容包顺序解码 ItemBundle 列表，跳过非表项。
    pub(crate) fn from_list(package: &Package, list: List<'_>) -> Vec<Self> {
        let mut out = Vec::with_capacity(list.len());
        for index in 0..list.len() {
            if let Some(bundle) = list.table(index) {
                out.push(Self::from_record(package, bundle));
            }
        }
        out
    }
}

/// 一次实际发货的汇总，以及保留逐次干员获取结果的 ItemGet/RewardItemModel 明细。
#[derive(Debug, Clone, Default)]
pub struct GrantOutcome {
    pub items: Vec<GrantedItem>,
    pub reward_items: Vec<serde_json::Value>,
}

/// 发货与 charGet 来自同一次干员获取，避免重复入队或合并丢失潜能/凭证明细。
pub fn grant_rewards_with_chars(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<GrantOutcome, RuleError> {
    use serde_json::{json, Value};

    let mut out = GrantOutcome::default();
    for reward in rewards {
        if reward.id.is_empty() || reward.count <= 0 {
            continue;
        }
        if reward.item_type == "CHAR" {
            for _ in 0..reward.count.clamp(0, 8) {
                let received =
                    crate::char_grant::grant_char(state, package, now, &reward.id, "NORMAL")?;
                let item_get: Vec<Value> = received
                    .items
                    .iter()
                    .map(|item| {
                        json!({
                            "type": item.ty, "id": item.id, "count": item.count,
                        })
                    })
                    .collect();
                let potent = received.potent.map(|potent| {
                    json!({
                        "delta": potent.delta, "now": potent.now,
                    })
                });
                out.reward_items.push(json!({
                    "type": reward.item_type, "id": reward.id, "count": 1,
                    "charGet": {
                        "charInstId": received.char_inst_id,
                        "charId": received.char_id,
                        "isNew": received.is_new,
                        "itemGet": item_get,
                        "potent": potent,
                    },
                }));
                merge_item(
                    &mut out.items,
                    GrantedItem {
                        id: reward.id.clone(),
                        count: 1,
                        ty: reward.item_type.clone(),
                    },
                );
            }
        } else {
            let granted = grant_rewards(state, Some(package), now, std::slice::from_ref(reward))?;
            for item in &granted {
                out.reward_items.push(json!({
                    "type": item.ty, "id": item.id, "count": item.count, "charGet": Value::Null,
                }));
            }
            merge_items(&mut out.items, granted);
        }
    }
    Ok(out)
}

/// 活动文件夹首次授予干员，之后在领取时直接提升该干员的潜能。
pub(crate) fn grant_activity_potential(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    reward: &RewardBundle,
) -> Result<serde_json::Value, RuleError> {
    use serde_json::{json, Value};

    let mapping = package
        .record("item_table", "ActivityPotentialCharacters", &reward.id)
        .ok_or_else(|| RuleError::internal("活动文件夹缺少干员映射"))?;
    let char_id = mapping
        .str("CharId")
        .ok_or_else(|| RuleError::internal("活动文件夹缺少干员"))?;
    let owned_inst = state
        .object_keys(&["troop", "chars"])
        .unwrap_or_default()
        .iter()
        .find_map(|key| {
            if state.get_str(&["troop", "chars", key, "charId"]).as_deref() == Some(char_id) {
                key.parse::<i64>().ok().filter(|inst| *inst > 0)
            } else {
                None
            }
        });
    let (inst, mut char_get, copies) = if let Some(inst) = owned_inst {
        let get = json!({
            "charInstId": inst, "charId": char_id, "isNew": false, "itemGet": [], "potent": null,
        });
        (inst, get, reward.count)
    } else {
        let received = grant_rewards_with_chars(
            state,
            package,
            now,
            &[RewardBundle::new(char_id, 1, "CHAR")],
        )?;
        let get = received
            .reward_items
            .first()
            .and_then(|item| item.get("charGet"))
            .cloned()
            .unwrap_or(Value::Null);
        let inst = get["charInstId"]
            .as_i64()
            .ok_or_else(|| RuleError::internal("活动文件夹发放后缺少干员实例"))?;
        (inst, get, reward.count - 1)
    };
    if copies > 0 {
        let max = package
            .record(crate::char_ops::CHARACTER_TABLE, crate::char_ops::CHARS_CONTAINER, char_id)
            .and_then(|record| record.i64("MaxPotentialLevel"))
            .unwrap_or(5);
        let current = state
            .get_i64(&["troop", "chars", &inst.to_string(), "potentialRank"])
            .unwrap_or(0);
        let next = current.saturating_add(copies).min(max);
        if next > current {
            crate::char_ops::set_char_value(state, inst, "potentialRank", json!(next))?;
            crate::mission::on_boost_potential(state, package, next)?;
            char_get["potent"] = json!({"delta": next - current, "now": next});
        }
    }
    Ok(json!({
        "id": reward.id, "count": reward.count, "type": reward.item_type, "charGet": char_get,
    }))
}

/// 家具收藏包内容物（`item_table.UniCollectionInfo[id].UniqueItem`，份数已乘收藏包数量）。
///
/// 打包后的 `Type` 是 `enum__Torappu_ItemType` 序号（实测 55 条收藏包、内容物全为 `FURN`）；
/// 缺配置返回 `None` 由调用方 fail-closed。参考实现 `inventory.ts:652-676`。
fn uni_collection_contents(
    package: &Package,
    item_id: &str,
    pack_count: i64,
) -> Option<Vec<RewardBundle>> {
    let content = package
        .record("item_table", "UniCollectionInfo", item_id)?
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
            .and_then(|value| package.enum_name(crate::item::ITEM_TYPE_ENUM, value))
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

/// 发放单个奖励；返回是否真的入账（缺少内容包的 CHAR 返回 false）。
pub fn grant_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id.is_empty() || reward.count <= 0 {
        return Ok(false);
    }
    let id = reward.id.as_str();
    let ty = reward.item_type.as_str();
    if matches!(ty, "ACTIVITY_ITEM" | "ACT1VHALFIDLE_ITEM") && id.starts_with("act1vhalfidle_") {
        let Some(package) = package else {
            return Ok(false);
        };
        return crate::halfidle::grant_activity_item(state, package, now, reward);
    }
    if ty == "ITEM_PACK" && id == HALFIDLE_ELITE_PACK {
        let Some(package) = package else {
            return Ok(false);
        };
        for item in halfidle_pack_contents(package, reward)? {
            if !crate::halfidle::grant_activity_item(state, package, now, &item)? {
                return Err(RuleError::internal("次生预案精英进阶信物内容无法发放"));
            }
        }
        return Ok(true);
    }
    if matches!(ty, "FLOAT_PARADE" | "ACTIVITY_ITEM") {
        if let Some(pkg) = package {
            if ty == "ACTIVITY_ITEM" {
                if let Some(granted) = crate::multiplay_verify2::grant_points(state, pkg, now, reward)? {
                    return Ok(!granted.is_empty());
                }
                if let Some(granted) = crate::multiplay_v3::grant_points(state, pkg, now, reward)? {
                    return Ok(!granted.is_empty());
                }
            }
            if let Some(granted) = crate::mission::collection::grant_points(state, pkg, now, reward)? {
                return Ok(granted);
            }
        }
    }
    if let Some(field) = status_field(ty) {
        let cur = state.get_i64(&["status", field]).unwrap_or(0);
        state.set_i64(&["status", field], cur.saturating_add(reward.count))?;
        return Ok(true);
    }
    match ty {
        "EMOTICON_SET" => {
            let path = ["emoticon", "unlockTheme"];
            let mut themes = state.get(&path).and_then(|value| value.as_array().cloned()).unwrap_or_default();
            if themes.iter().any(|theme| theme == id) {
                return Ok(false);
            }
            themes.push(serde_json::json!(id));
            state.set_value(&path, serde_json::Value::Array(themes))?;
            Ok(true)
        }
        "ACTIVITY_ITEM" | "ACTIVITY_COIN" | "ET_STAGE"
            if crate::act3d0::grant_activity_item(state, package, now, reward)? => Ok(true),
        "ACTIVITY_COIN" | "ACTIVITY_ITEM" if crate::act11d0::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM"
            if crate::story_collection::grant_currency(state, package, reward)?
                || crate::story_collection::legacy::grant_currency(state, reward)? => Ok(true),
        "CHARM" => crate::act12side::grant_charm(state, package, now, reward),
        "ACTIVITY_ITEM" if crate::act12side::grant_activity_item(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act13d5::grant_securities(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act24side::grant_activity_item(state, package, now, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act27side::event::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act45side::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if grant_act46_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act13side::grant_activity_item(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act17side::grant_compass(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act19side::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_COIN" | "ACTIVITY_ITEM" | "ACT_CART_COMPONENT"
            if crate::act20side::grant_item(state, package, now, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act21side::economy::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::template_shop::act25side::grant_currency(state, reward)? => {
            Ok(true)
        }
        "ACTIVITY_ITEM" if crate::act29side::grant_activity_item(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act32side::grant_currency(state, package, now, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act36side::grant_recipe(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act42side::economy::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act38side::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act44side::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::arkodc::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act54side::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::act55side::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::interlock::grant_points(state, package, now, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::activity_checkin::year5::grant_currency(state, reward)? => Ok(true),
        "ACTIVITY_ITEM" if crate::mainss::grant_currency(state, package, reward)? => Ok(true),
        "ACTIVITY_COIN"
            if match package {
                Some(package) => crate::default_activity::grant_currency(state, package, now, reward)?,
                None => false,
            } =>
        {
            Ok(true)
        }
        "ACTIVITY_ITEM" | "ACTIVITY_COIN"
            if match package {
                Some(package) => crate::act9d0::grant_currency(state, package, now, reward)?,
                None => false,
            } =>
        {
            Ok(true)
        }
        "AP_GAMEPLAY" => {
            grant_ap(state, now, reward.count)?;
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
            // 参考实现 background:get：整条背景记录（`{unlock}`）写入 background.bgs[id]。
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
        "PLAYER_AVATAR" => {
            // 参考实现 inventory.ts:646-651：头像按 id 写 { ts: now, src: "other" }。
            state.set_value(
                &["avatar", "avatar_icon", id],
                serde_json::json!({ "ts": now, "src": "other" }),
            )?;
            Ok(true)
        }
        "UNI_COLLECTION" => {
            // 参考实现 inventory.ts:652-676：家具收藏包查 item_table.uniCollectionInfo 的内容物逐条转发。
            let Some(package) = package else {
                tracing::warn!(
                    item = id,
                    "reward granting: UNI_COLLECTION needs the content package; reward skipped"
                );
                return Ok(false);
            };
            let Some(contents) = uni_collection_contents(package, id, reward.count) else {
                tracing::warn!(
                    item = id,
                    "reward granting: UNI_COLLECTION has no UniCollectionInfo.UniqueItem config; reward skipped"
                );
                return Ok(false);
            };
            let mut granted = false;
            for nested in &contents {
                if grant_reward(state, Some(package), now, nested)? {
                    granted = true;
                }
            }
            Ok(granted)
        }
        "CHAR" => {
            let Some(package) = package else {
                tracing::warn!(
                    item = id,
                    "reward granting: CHAR needs the content package; reward skipped"
                );
                return Ok(false);
            };
            // 数量通常是 1；上限截断避免畸形奖励数据把循环放大。
            for _ in 0..reward.count.clamp(1, 8) {
                let outcome = crate::char_grant::grant_char(state, package, now, id, "NORMAL")?;
                tracing::info!(
                    char = id,
                    char_inst_id = outcome.char_inst_id,
                    is_new = outcome.is_new,
                    "reward granting: char"
                );
            }
            Ok(true)
        }
        _ if is_consumable_type(ty) => {
            let path = ["consumable", id, "", "count"];
            let cur = state.get_i64(&path).unwrap_or(0);
            state.set_i64(&path, cur.saturating_add(reward.count))?;
            Ok(true)
        }
        _ => {
            state.inventory_add(id, reward.count)?;
            Ok(true)
        }
    }
}

pub(crate) const HALFIDLE_ELITE_PACK: &str = "act1vhalfidle_itempack_asc";

pub(crate) fn halfidle_pack_contents(
    package: &Package,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    let invalid = || RuleError::internal("次生预案精英进阶信物的内容包定义无效");
    if reward.id != HALFIDLE_ELITE_PACK || reward.item_type != "ITEM_PACK" {
        return Err(invalid());
    }
    let contents = package
        .record("item_table", "ItemPackInfos", HALFIDLE_ELITE_PACK)
        .filter(|row| row.str("PackId") == Some(HALFIDLE_ELITE_PACK))
        .and_then(|row| row.list("Content"))
        .filter(|rows| !rows.is_empty())
        .ok_or_else(invalid)?;
    (0..contents.len())
        .map(|index| {
            let row = contents.table(index).ok_or_else(invalid)?;
            let mut item = RewardBundle::from_record(package, row);
            if !item.id.starts_with("act1vhalfidle_") || item.item_type != "ACTIVITY_ITEM" {
                return Err(invalid());
            }
            item.count = item.count.checked_mul(reward.count)
                .filter(|count| *count > 0)
                .ok_or_else(invalid)?;
            Ok(item)
        })
        .collect()
}

/// 批量发放并聚合成响应 items（同 type+id 合并，保留首次出现顺序）。
pub fn grant_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut out: Vec<GrantedItem> = Vec::new();
    for reward in rewards {
        if let Some(package) = package.filter(|_| reward.item_type == "ACTIVITY_ITEM" && reward.count > 0) {
            if let Some(granted) = crate::autochess_verify1::progression::grant_points(state, package, now, reward)? {
                merge_items(&mut out, granted);
                continue;
            }
            if let Some(granted) = crate::multiplay_verify2::grant_points(state, package, now, reward)? {
                merge_items(&mut out, granted);
                continue;
            }
            if let Some(granted) = crate::multiplay_v3::grant_points(state, package, now, reward)? {
                merge_items(&mut out, granted);
                continue;
            }
        }
        // 收藏包在响应里也按内容物展开（参考实现 `items:get` 收到的是 uniqueItem 列表）。
        if reward.item_type == "UNI_COLLECTION" {
            let contents = package
                .and_then(|package| uni_collection_contents(package, &reward.id, reward.count));
            let Some(contents) = contents else {
                grant_reward(state, package, now, reward)?;
                continue;
            };
            for nested in &contents {
                if grant_reward(state, package, now, nested)? {
                    merge_item(
                        &mut out,
                        GrantedItem {
                            id: nested.id.clone(),
                            count: nested.count,
                            ty: nested.item_type.clone(),
                        },
                    );
                }
            }
            continue;
        }
        if !grant_reward(state, package, now, reward)? {
            continue;
        }
        merge_item(
            &mut out,
            GrantedItem {
                id: reward.id.clone(),
                count: reward.count,
                ty: reward.item_type.clone(),
            },
        );
    }
    Ok(out)
}

/// 确认一项奖励完整发放后才发布候选状态；坏收藏包不能部分发放。
pub(crate) fn grant_confirmed_bundle(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<Option<Vec<GrantedItem>>, RuleError> {
    if reward.id.trim().is_empty() || reward.count <= 0 || reward.item_type == "NONE" {
        return Ok(None);
    }
    let expanded;
    let rewards: &[RewardBundle] = if reward.item_type == "UNI_COLLECTION" {
        let Some(package) = package else { return Ok(None) };
        let expected = package
            .record("item_table", "UniCollectionInfo", &reward.id)
            .and_then(|row| row.list("UniqueItem"))
            .map(|rows| rows.len());
        let Some(contents) = uni_collection_contents(package, &reward.id, reward.count)
            .filter(|rows| !rows.is_empty() && Some(rows.len()) == expected)
        else {
            return Ok(None);
        };
        if contents.iter().any(|entry| matches!(entry.item_type.as_str(), "NONE" | "UNI_COLLECTION")) {
            return Ok(None);
        }
        expanded = contents;
        &expanded
    } else {
        std::slice::from_ref(reward)
    };
    let mut draft = state.fork();
    let mut items = Vec::new();
    for reward in rewards {
        let granted = grant_rewards(&mut draft, package, now, std::slice::from_ref(reward))?;
        if granted.is_empty() {
            return Ok(None);
        }
        merge_items(&mut items, granted);
    }
    *state = draft;
    Ok(Some(items))
}

/// 按 `type|id` 合并响应条目（参考实现 `mergeItemBundles` 同口径）。
pub fn merge_item(dst: &mut Vec<GrantedItem>, item: GrantedItem) {
    if let Some(existing) = dst.iter_mut().find(|d| d.id == item.id && d.ty == item.ty) {
        existing.count = existing.count.saturating_add(item.count);
    } else {
        dst.push(item);
    }
}

/// 合并两组响应条目。
pub fn merge_items(dst: &mut Vec<GrantedItem>, src: Vec<GrantedItem>) {
    for item in src {
        merge_item(dst, item);
    }
}

/// 同物品同到期复用最小数字实例，否则分配大于全消耗品最大 Int32 编号的新实例。
pub(crate) fn grant_consumable_instance(
    state: &mut PlayerState,
    reward: &RewardBundle,
    expiry: i64,
    cursor: &[&str],
) -> Result<(), RuleError> {
    if reward.count <= 0 || reward.count > i64::from(i32::MAX) {
        return Err(RuleError::internal("消耗品奖励数量无效"));
    }
    let item = reward.id.as_str();
    let mut existing: Option<(i32, String)> = None;
    let mut seen = std::collections::BTreeSet::new();
    let keys = state.object_keys(&["consumable", item]);
    if keys.is_none() && state.contains(&["consumable", item]) {
        return Err(RuleError::internal("消耗品实例表无效"));
    }
    for key in keys.unwrap_or_default() {
        // 旧发奖产生的空键等历史记录没有可靠期限，不修复、不复用，也不把它当作编号。
        let Ok(id) = key.parse::<i32>() else {
            continue;
        };
        if !seen.insert(id) {
            return Err(RuleError::internal("消耗品实例编号重复"));
        }
        if state.get_i64(&["consumable", item, &key, "ts"]) == Some(expiry)
            && existing
                .as_ref()
                .map(|(previous, _)| id < *previous)
                .unwrap_or(true)
        {
            existing = Some((id, key));
        }
    }
    let key = if let Some((_, key)) = existing {
        key
    } else {
        let mut maximum = match crate::ext::ext_get(state, cursor) {
            None => 0,
            Some(value) => value
                .as_i64()
                .filter(|id| *id >= 0 && *id <= i64::from(i32::MAX))
                .ok_or_else(|| RuleError::internal("消耗品实例游标无效"))?,
        };
        let items = state.object_keys(&["consumable"]);
        if items.is_none() && state.contains(&["consumable"]) {
            return Err(RuleError::internal("消耗品分区无效"));
        }
        for other in items.unwrap_or_default() {
            for key in state
                .object_keys(&["consumable", &other])
                .unwrap_or_default()
            {
                if let Ok(id) = key.parse::<i32>() {
                    maximum = maximum.max(i64::from(id));
                }
            }
        }
        let id = maximum
            .checked_add(1)
            .filter(|id| *id <= i64::from(i32::MAX))
            .ok_or_else(|| RuleError::internal("消耗品 Int32 实例编号已用尽"))?;
        crate::ext::ext_set_i64(state, cursor, id)?;
        let key = id.to_string();
        state.set_value(
            &["consumable", item, &key],
            serde_json::json!({ "ts": expiry, "count": 0 }),
        )?;
        key
    };
    let count = state
        .get_i64(&["consumable", item, &key, "count"])
        .ok_or_else(|| RuleError::internal("消耗品实例数量缺失或无效"))?;
    let next = count
        .checked_add(reward.count)
        .filter(|next| count >= 0 && *next <= i64::from(i32::MAX))
        .ok_or_else(|| RuleError::internal("消耗品实例数量溢出或无效"))?;
    state.set_i64(&["consumable", item, &key, "count"], next)?;
    Ok(())
}

pub(crate) fn grant_activity_rewards(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    rewards: &[RewardBundle],
    expiries: Option<&serde_json::Value>,
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut items = Vec::new();
    for reward in rewards {
        if !crate::item::is_consumable_type(&reward.item_type) {
            let granted = grant_rewards(state, Some(package), now, std::slice::from_ref(reward))?;
            if granted.is_empty() {
                return Err(RuleError::internal(format!(
                    "活动 {activity_id} 奖励未发放：{}",
                    reward.id
                )));
            }
            merge_items(&mut items, granted);
            continue;
        }

        let expiry = expiries
            .and_then(|rows| rows.get(&reward.id))
            .and_then(serde_json::Value::as_i64)
            .or_else(|| match reward.item_type.as_str() {
                "LIMITED_TKT_GACHA_10" => package
                    .record("gacha_table", "LimitTenGachaItem", &reward.id)?
                    .i64("EndTime"),
                "LINKAGE_TKT_GACHA_10" => package
                    .record("gacha_table", "LinkageGachaItem", &reward.id)?
                    .i64("EndTime"),
                "AP_SUPPLY" => package
                    .record("item_table", "ApSupplies", &reward.id)
                    .filter(|row| !row.bool("HasTs").unwrap_or(false))
                    .map(|_| -1),
                _ => Some(-1),
            })
            .ok_or_else(|| {
                RuleError::internal(format!("活动 {activity_id} 奖励缺少有效期：{}", reward.id))
            })?;
        if expiry > 0 && now > expiry {
            return Err(RuleError::bad_request("活动奖励中的限时道具已过期"));
        }
        grant_consumable_instance(
            state,
            reward,
            expiry,
            &["consumable", "instanceCursor"],
        )?;
        merge_item(
            &mut items,
            GrantedItem {
                id: reward.id.clone(),
                count: reward.count,
                ty: reward.item_type.clone(),
            },
        );
    }
    if items.is_empty() && !rewards.is_empty() {
        return Err(RuleError::internal("活动奖励未实际发放"));
    }
    Ok(items)
}

fn grant_act46_currency(state: &mut PlayerState, reward: &RewardBundle) -> Result<bool, RuleError> {
    let Some((edition, shop, item)) = crate::template_shop::act46side::CURRENCIES
        .into_iter()
        .find(|(_, _, item)| *item == reward.id.as_str())
    else {
        return Ok(false);
    };
    credit_act46_currency(state, edition, shop, item, reward.count)?;
    Ok(true)
}

pub(crate) fn sync_act46_currency(state: &mut PlayerState, edition: &str) -> Result<(), RuleError> {
    if let Some((edition, shop, item)) = crate::template_shop::act46side::CURRENCIES
        .into_iter()
        .find(|(activity, _, _)| *activity == edition)
    {
        credit_act46_currency(state, edition, shop, item, 0)?;
    }
    Ok(())
}

fn credit_act46_currency(
    state: &mut PlayerState,
    edition: &str,
    shop: &str,
    item: &str,
    gain: i64,
) -> Result<(), RuleError> {
    let shop_path = ["tshop", shop];
    let shop_coin = ["tshop", shop, "coin"];
    let activity_coin = ["activity", "TYPE_ACT46SIDE", edition, "coin"];
    let inventory = ["inventory", item];
    let saved = state
        .get_i64(&shop_coin)
        .or_else(|| state.get_i64(&activity_coin).filter(|count| *count != 0))
        .or_else(|| state.get_i64(&inventory))
        .unwrap_or(0);
    let balance = saved
        .checked_add(gain)
        .filter(|_| saved >= 0)
        .ok_or_else(|| RuleError::internal("观测站后勤处余额无效"))?;
    if !state.contains(&shop_path) {
        state.set_value(
            &shop_path,
            serde_json::json!({"coin": balance, "info": [], "progressInfo": {}}),
        )?;
    } else {
        state.set_i64(&shop_coin, balance)?;
    }
    state.set_i64(&activity_coin, balance)?;
    // 旧通用发奖曾将探测器写入背包，结转后只保留活动和商店余额。
    if state.contains(&inventory) {
        state.remove_value_with_delta(&inventory)?;
    }
    Ok(())
}

pub(crate) fn has_furniture_conversion(package: &Package, activity_id: &str, item_id: &str) -> bool {
    furniture_conversion(package, activity_id, item_id).is_some()
}

fn furniture_conversion<'a>(
    package: &'a Package,
    activity_id: &str,
    item_id: &str,
) -> Option<(dtnext_data::Record<'a>, dtnext_data::Record<'a>)> {
    let entries = package
        .record("replicate_table", "Replications", activity_id)?
        .list("ReplicateList")?;
    (0..entries.len())
        .filter_map(|index| {
            let entry = entries.table(index)?;
            Some((entry, entry.table("Item")?))
        })
        .find(|(_, item)| item.str("Id") == Some(item_id))
}

pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    let (entry, item) = furniture_conversion(package, activity_id, &reward.id)
        .ok_or_else(|| RuleError::internal("缺少复刻家具转换定义"))?;
    let valid = 1..=i64::from(i32::MAX);
    let limit = item
        .i64("Count")
        .filter(|count| valid.contains(count))
        .ok_or_else(|| RuleError::internal("复刻家具数量上限无效"))?;
    let owned = state
        .get_i64(&["building", "furniture", &reward.id, "count"])
        .unwrap_or(0)
        .max(0);
    // 先补足活动限定家具，重复取得的部分逐件换为情报凭证。
    let furniture = reward.count.min((limit - owned).max(0));
    let duplicates = reward.count - furniture;
    let mut rewards = Vec::with_capacity(2);
    if furniture > 0 {
        rewards.push(RewardBundle::new(reward.id.clone(), furniture, "FURN"));
    }
    if duplicates > 0 {
        let vouchers = entry
            .table("ReplicateTokenItem")
            .filter(|token| {
                token.str("Id") == Some("REP_COIN")
                    && token
                        .i64("Type")
                        .and_then(|value| package.enum_name(crate::item::ITEM_TYPE_ENUM, value))
                        == Some("REP_COIN")
            })
            .and_then(|token| token.i64("Count"))
            .and_then(|count| count.checked_mul(duplicates))
            .filter(|count| valid.contains(count))
            .ok_or_else(|| RuleError::internal("复刻家具转换数量无效"))?;
        rewards.push(RewardBundle::new("REP_COIN", vouchers, "REP_COIN"));
    }
    Ok(rewards)
}
