// 仅理智补给和礼包允许直接使用，改名卡和凭证由各自规则入口消费。

use dtnext_data::Package;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::item::{consumable, grant, item_meta, pack_content, Resource};
use dtnext_rules_core::tables::ITEM_TABLE;
use dtnext_state::PlayerState;

use crate::RuleError;

use dtnext_rules_core::item::current_ap;
pub use dtnext_rules_core::item::{grant_ap, item_type_name, pack_rewards};
pub use dtnext_rules_core::reward::{GrantedItem, ITEM_TYPE_ENUM};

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
    consumable::check_expiry(state, &req.item_id, req.inst_id.as_deref(), now)?;
    if ap_grant > 0 {
        let threshold = pkg
            .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
            .and_then(|record| record.i64("ApBuyThreshold"))
            .filter(|threshold| *threshold > 0)
            .ok_or_else(|| RuleError::bad_request("该物品无法使用（缺少理智上限配置）"))?;
        let next = current_ap(state, Some(pkg), now)
            .checked_add(ap_grant)
            .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
        if next > threshold {
            return Err(RuleError::bad_request("使用后理智将超过上限"));
        }
    }

    Resource::of(&item_type, &req.item_id, req.inst_id.as_deref())
        .debit(state, Some((pkg, now)), &item_name, req.count)?;

    for bundle in pack {
        grant(state, Some(pkg), now, &bundle.id, &bundle.ty, bundle.count)?;
        outcome.items.push(bundle);
    }
    if ap_grant > 0 {
        // 理智只写 status.ap，避免回执中出现空 ID 的物品。
        grant(state, Some(pkg), now, "", "AP_GAMEPLAY", ap_grant)?;
    }
    Ok(())
}

// 预检没有业务时间，无法核对有效期和自然恢复后的理智，也不能代替批量累计校验。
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
    let room = limit.saturating_sub(current_ap(state, Some(package), now)).max(0);
    let gain = amount.min(room);
    if gain > 0 { grant_ap(state, Some(package), now, gain)?; }
    Ok(used)
}

fn ap_supply_value(pkg: &Package, item_id: &str) -> Option<i64> {
    pkg.record(ITEM_TABLE, "ApSupplies", item_id)?.i64("Ap")
}

/// Repair the old count-only consumable grants before a normal full sync.
pub fn repair_legacy_empty_instances(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<usize, RuleError> {
    consumable::repair_legacy_empty_instances(state, |id| {
        let Some(package) = package else { return false };
        let Some(ty) = dtnext_rules_core::item::item_type_name(package, id) else { return false };
        if !package.keys(ITEM_TABLE, "ItemTimeLimit")
            .is_some_and(|items| items.iter().all(|item| item != id))
        {
            return false;
        }
        match ty.as_str() {
            "ITEM_PACK" => dtnext_rules_core::item::pack_content(package, id, 1).is_ok(),
            "AP_SUPPLY" => package.record(ITEM_TABLE, "ApSupplies", id)
                .is_some_and(|item| item.bool("HasTs") == Some(false)),
            _ => crate::economy::shop_items::verified_permanent_type(id) == Some(ty.as_str()),
        }
    })
}
