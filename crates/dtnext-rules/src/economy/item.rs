//! 单项与批量使用物品。
//!
//! 直接使用仅允许理智补给与礼包；改名卡、凭证等由专用规则入口消费。
//! - 余额来源按 ItemType 三选一：status 字段 / inventory[itemId] / consumable[itemId][instId].count；
//! - 礼包按 ItemPackInfos.Content 发放，缺失/不支持的配置拒绝使用并保留本体；
//! - AP_SUPPLY 按 ApSupplies.Ap 折算理智，先计自然恢复，再校验 ApBuyThreshold；
//! - 公开入口成功后才提交隔离状态，失败不留下扣物品或部分发奖。

use dtnext_data::Package;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::item::{item_meta, pack_content, Resource};
use dtnext_rules_core::tables::ITEM_TABLE;
use dtnext_state::PlayerState;

use crate::RuleError;

use dtnext_rules_core::item::current_ap;
pub use dtnext_rules_core::item::{grant_ap, item_type_name, pack_rewards};
pub use dtnext_rules_core::reward::{GrantedItem, ITEM_TYPE_ENUM};

/// 使用物品请求（客户端 POST body）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseItemRequest {
    pub item_id: String,
    pub inst_id: Option<String>,
    pub count: i64,
}

impl UseItemRequest {
    pub fn new(item_id: impl Into<String>, inst_id: Option<String>, count: i64) -> Self {
        Self {
            item_id: item_id.into(),
            inst_id,
            count,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct UseItemOutcome {
    pub items: Vec<GrantedItem>,
}

/// 使用物品：在隔离状态中校验、扣减与发奖，成功后一次提交。
pub fn use_item(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    req: &UseItemRequest,
) -> Result<UseItemOutcome, RuleError> {
    use_items(pkg, state, now, std::slice::from_ref(req))
}

/// 同一批中后续物品可以使用前项的产出；全部成功后才提交状态。
pub fn use_items(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    requests: &[UseItemRequest],
) -> Result<UseItemOutcome, RuleError> {
    let mut next = state.fork();
    let mut outcome = UseItemOutcome::default();
    for req in requests {
        apply_use_item(pkg, &mut next, now, req, &mut outcome)?;
    }
    *state = next;
    Ok(outcome)
}

fn apply_use_item(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    req: &UseItemRequest,
    outcome: &mut UseItemOutcome,
) -> Result<(), RuleError> {
    let (item_type, item_name, pack, ap_grant) = use_item_plan(pkg, req)?;
    check_consumable_expiry(state, &req.item_id, req.inst_id.as_deref(), now)?;
    if ap_grant > 0 {
        let threshold = pkg
            .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
            .and_then(|record| record.i64("ApBuyThreshold"))
            .filter(|threshold| *threshold > 0)
            .ok_or_else(|| RuleError::bad_request("该物品无法使用（缺少理智上限配置）"))?;
        let next = current_ap(state, now)
            .checked_add(ap_grant)
            .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
        if next > threshold {
            return Err(RuleError::bad_request("使用后理智将超过上限"));
        }
    }

    Resource::of(&item_type, &req.item_id, req.inst_id.as_deref())
        .debit(state, Some((pkg, now)), &item_name, req.count)?;

    for bundle in pack {
        grant(state, now, &bundle.id, &bundle.ty, bundle.count)?;
        outcome.items.push(bundle);
    }
    if ap_grant > 0 {
        // 理智只写 status.ap，避免回执中出现空 ID 的物品。
        grant(state, now, "", "AP_GAMEPLAY", ap_grant)?;
    }
    Ok(())
}

/// 只读校验单条命令的类型、配置、数量与余额。
///
/// 无业务时间参数，不校验过期或自然恢复后的理智；完整校验由 [`use_item`] 执行。
/// 批量命令必须在同一个隔离状态上顺序执行，不能用逐条余额预检替代累计校验。
pub fn check_use_item(
    pkg: &Package,
    state: &mut PlayerState,
    req: &UseItemRequest,
) -> Result<(), RuleError> {
    let (item_type, item_name, _, _) = use_item_plan(pkg, req)?;
    Resource::of(&item_type, &req.item_id, req.inst_id.as_deref())
        .check(state, &item_name, req.count).map(|_| ())
}

fn use_item_plan(
    pkg: &Package,
    req: &UseItemRequest,
) -> Result<(String, String, Vec<GrantedItem>, i64), RuleError> {
    if req.count <= 0 {
        return Err(RuleError::bad_request("数量必须为正整数"));
    }
    let (item_type, item_name) = item_meta(pkg, &req.item_id)?;
    let (pack, ap_grant) = match item_type.as_str() {
        "ITEM_PACK" => (pack_content(pkg, &req.item_id, req.count)?, 0),
        "AP_SUPPLY" => {
            let ap = ap_supply_value(pkg, &req.item_id)
                .filter(|ap| *ap > 0)
                .ok_or_else(|| {
                    RuleError::bad_request(format!(
                        "该物品无法使用（缺少理智配置）：{}",
                        req.item_id
                    ))
                })?;
            let ap = ap
                .checked_mul(req.count)
                .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
            (Vec::new(), ap)
        }
        _ => return Err(RuleError::bad_request("该物品不能直接使用")),
    };
    Ok((item_type, item_name, pack, ap_grant))
}

/// 正的 ts 是消耗品实例的有效期；缺失/非正值保留永久条目语义，边界 ts==now 仍有效。
pub(crate) fn check_consumable_expiry(
    state: &mut PlayerState,
    item_id: &str,
    inst_id: Option<&str>,
    now: i64,
) -> Result<(), RuleError> {
    let expiry = state
        .get_i64(&["consumable", item_id, inst_id.unwrap_or(""), "ts"])
        .unwrap_or(0);
    if expiry > 0 && expiry < now {
        return Err(RuleError::bad_request("物品已过期"));
    }
    Ok(())
}

/// 客户端仓库说明：有期限的药剂到期后自动使用，兑换理智不超过上限。
pub(crate) fn auto_use_expired_ap(state: &mut PlayerState, package: &Package, now: i64) -> Result<bool, RuleError> {
    let Some(limit) = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|row| row.i64("ApBuyThreshold")).filter(|&limit| limit > 0) else { return Ok(false) };
    let mut used = false;
    let mut amount = 0i64;
    for id in state.object_keys(&["consumable"]).unwrap_or_default() {
        let Some(ap) = package.record(ITEM_TABLE, "ApSupplies", &id)
            .filter(|row| row.bool("HasTs") == Some(true))
            .and_then(|row| row.i64("Ap")).filter(|&ap| ap > 0) else { continue };
        for inst in state.object_keys(&["consumable", &id]).unwrap_or_default() {
            let path = ["consumable", &id, &inst];
            let expires = state.get_i64(&[path[0], path[1], path[2], "ts"]).unwrap_or(0);
            let count = state.get_i64(&[path[0], path[1], path[2], "count"]).unwrap_or(0);
            if count > 0 && expires > 0 && expires < now {
                state.remove_value_with_delta(&path)?;
                amount = amount.saturating_add(ap.saturating_mul(count));
                used = true;
            }
        }
    }
    let room = limit.saturating_sub(current_ap(state, now)).max(0);
    let gain = amount.min(room);
    if gain > 0 { grant_ap(state, now, gain)?; }
    Ok(used)
}

/// 发放物品：按类型落到 status / consumable / inventory；AP_GAMEPLAY 累加理智。
pub(crate) fn grant(
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    item_type: &str,
    qty: i64,
) -> Result<(), RuleError> {
    match item_type {
        "AP_GAMEPLAY" => {
            grant_ap(state, now, qty)?;
            Ok(())
        }
        "PLAYER_AVATAR" => {
            state.set_value(
                &["avatar", "avatar_icon", item_id],
                serde_json::json!({ "ts": now, "src": "other" }),
            )?;
            Ok(())
        }
        _ => Resource::of(item_type, item_id, None).credit(state, qty).map(|_| ()),
    }
}

/// AP_SUPPLY 对应理智数额（item_table.ApSupplies[itemId].ap）。
fn ap_supply_value(pkg: &Package, item_id: &str) -> Option<i64> {
    pkg.record(ITEM_TABLE, "ApSupplies", item_id)?.i64("Ap")
}
