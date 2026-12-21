use dtnext_data::Package;
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::item::{consumable, current_ap, grant, item_meta, pack_content, Resource};
use dtnext_rules_core::tables::ITEM_TABLE;
use dtnext_state::PlayerState;

use crate::RuleError;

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
    enum Effect {
        Pack(Vec<GrantedItem>),
        Ap(i64),
    }

    if req.count <= 0 {
        return Err(RuleError::bad_request("数量必须为正整数"));
    }
    let id = req.item_id.as_str();
    let inst = req.inst_id.as_deref();
    let (item_type, name) = item_meta(pkg, id)?;
    let effect = match item_type.as_str() {
        "ITEM_PACK" => Effect::Pack(pack_content(pkg, id, req.count)?),
        "AP_SUPPLY" => {
            let ap = pkg
                .record(ITEM_TABLE, "ApSupplies", id)
                .and_then(|row| row.i64("Ap"))
                .filter(|&ap| ap > 0)
                .ok_or_else(|| RuleError::bad_request(format!("该物品无法使用（缺少理智配置）：{id}")))?
                .checked_mul(req.count)
                .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
            Effect::Ap(ap)
        }
        _ => return Err(RuleError::bad_request("该物品不能直接使用")),
    };
    consumable::check_expiry(state, id, inst, now)?;
    if let Effect::Ap(ap) = effect {
        let limit = ap_buy_threshold(pkg)
            .ok_or_else(|| RuleError::bad_request("该物品无法使用（缺少理智上限配置）"))?;
        let next = current_ap(state, Some(pkg), now)
            .checked_add(ap)
            .ok_or_else(|| RuleError::bad_request("理智数量溢出"))?;
        if next > limit {
            return Err(RuleError::bad_request("使用后理智将超过上限"));
        }
    }
    Resource::of(&item_type, id, inst).debit(state, Some((pkg, now)), &name, req.count)?;
    match effect {
        Effect::Pack(pack) => {
            for bundle in pack {
                grant(state, Some(pkg), now, &bundle.id, &bundle.ty, bundle.count)?;
                outcome.items.push(bundle);
            }
        }
        Effect::Ap(ap) => {
            grant_ap(state, Some(pkg), now, ap)?;
        }
    }
    Ok(())
}

fn ap_buy_threshold(package: &Package) -> Option<i64> {
    package
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)?
        .i64("ApBuyThreshold")
        .filter(|&limit| limit > 0)
}

/// 客户端仓库说明：有期限的药剂到期后自动使用，兑换理智不超过上限。
pub(crate) fn auto_use_expired_ap(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(limit) = ap_buy_threshold(package) else { return Ok(false) };
    let mut amount = 0i64;
    for id in state.object_keys(&["consumable"]).unwrap_or_default() {
        let Some(ap) = package
            .record(ITEM_TABLE, "ApSupplies", &id)
            .filter(|row| row.bool("HasTs") == Some(true))
            .and_then(|row| row.i64("Ap"))
            .filter(|&ap| ap > 0)
        else {
            continue;
        };
        for inst in state.object_keys(&["consumable", &id]).unwrap_or_default() {
            let expires = state.get_i64(&["consumable", &id, &inst, "ts"]).unwrap_or(0);
            let count = state.get_i64(&["consumable", &id, &inst, "count"]).unwrap_or(0);
            if count > 0 && expires > 0 && expires < now {
                state.remove_value_with_delta(&["consumable", &id, &inst])?;
                amount = amount.saturating_add(ap.saturating_mul(count));
            }
        }
    }
    if amount == 0 {
        return Ok(false);
    }
    let room = limit.saturating_sub(current_ap(state, Some(package), now));
    if room > 0 {
        grant_ap(state, Some(package), now, amount.min(room))?;
    }
    Ok(true)
}
