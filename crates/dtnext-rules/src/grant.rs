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
//! **未实现：CHAR（干员入队/潜能/信物）**。参考实现经 `char:get` 事件进入角色域
//! （charBuild 尚未实现），此处 fail-closed 跳过并记 warn，绝不写入不完整的 troop 结构
//! （写错会让客户端读取干员列表失败）。等 charBuild 切片落地后再接。

use dtnext_state::PlayerState;

use crate::item::{grant_ap, is_consumable_type, status_field};
use crate::{GrantedItem, RuleError};

/// 一条奖励定义（`MissionTable` 的 `MissionDisplayRewards` / `ItemBundle` 同形）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewardBundle {
    pub id: String,
    pub count: i64,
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
}

/// 发放单个奖励；返回是否真的入账（CHAR 等未支持类型返回 false）。
pub fn grant_reward(
    state: &mut PlayerState,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id.is_empty() || reward.count <= 0 {
        return Ok(false);
    }
    let id = reward.id.as_str();
    let ty = reward.item_type.as_str();
    if let Some(field) = status_field(ty) {
        let cur = state.get_i64(&["status", field]).unwrap_or(0);
        state.set_i64(&["status", field], cur.saturating_add(reward.count))?;
        return Ok(true);
    }
    match ty {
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
        "CHAR" => {
            tracing::warn!(
                item = id,
                "reward granting: CHAR is not implemented yet (charBuild slice); reward skipped"
            );
            Ok(false)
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

/// 批量发放并聚合成响应 items（同 type+id 合并，保留首次出现顺序）。
pub fn grant_rewards(
    state: &mut PlayerState,
    now: i64,
    rewards: &[RewardBundle],
) -> Result<Vec<GrantedItem>, RuleError> {
    let mut out: Vec<GrantedItem> = Vec::new();
    for reward in rewards {
        if !grant_reward(state, now, reward)? {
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

/// 按 `type|id` 合并响应条目（参考实现 `mergeItemBundles` 同口径）。
pub fn merge_item(dst: &mut Vec<GrantedItem>, item: GrantedItem) {
    if let Some(existing) = dst
        .iter_mut()
        .find(|d| d.id == item.id && d.ty == item.ty)
    {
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
