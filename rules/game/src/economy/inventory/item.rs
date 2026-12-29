use dtnext_rules_core::prelude::*;
use dtnext_rules_core::character::GAME_DATA_TABLE;
use dtnext_rules_core::item::{consumable, current_ap, item_meta, pack_content};

pub use dtnext_rules_core::item::{
    grant_ap, item_type_name, wallet_currency, wallet_item_type,
};
pub use dtnext_rules_core::reward::{RewardBundle, ITEM_TYPE_ENUM};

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
    pub items: Vec<RewardBundle>,
}

pub fn use_item(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    req: &UseItemRequest,
) -> RuleResult<UseItemOutcome> {
    use_items(pkg, state, now, std::slice::from_ref(req))
}

/// 同一批中后续物品可以使用前项的产出；全部成功后才提交状态。
pub fn use_items(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    requests: &[UseItemRequest],
) -> RuleResult<UseItemOutcome> {
    state.try_update(|next| {
        let mut outcome = UseItemOutcome::default();
        for req in requests {
            apply_use_item(pkg, next, now, req, &mut outcome)?;
        }
        Ok(outcome)
    })
}

fn apply_use_item(
    pkg: &Package,
    state: &mut PlayerState,
    now: i64,
    req: &UseItemRequest,
    outcome: &mut UseItemOutcome,
) -> RuleResult {
    enum Effect {
        Pack(Vec<RewardBundle>),
        Ap(i64),
    }

    RuleError::reject_if(req.count <= 0, "数量必须为正整数")?;
    let id = req.item_id.as_str();
    let inst = req.inst_id.as_deref();
    let (item_type, name) = item_meta(pkg, id)?;
    let effect = match item_type.as_str() {
        "ITEM_PACK" => Effect::Pack(pack_content(pkg, id, req.count)?),
        "AP_SUPPLY" => {
            let ap = pkg
                .ap_supply(id)
                .and_then(|row| row.i64("Ap"))
                .filter(|&ap| ap > 0)
                .ok_or_else(|| RuleError::bad_request(format!("该物品无法使用（缺少理智配置）：{id}")))?
                .checked_mul(req.count).or_bad_request("理智数量溢出")?;
            Effect::Ap(ap)
        }
        _ => return Err(RuleError::bad_request("该物品不能直接使用")),
    };
    let payment = consumable::selected_payment(state, now, id, inst, req.count)?
        .ok_or_else(|| RuleError::bad_request(format!("物品不足或已过期：{name}")))?;
    if let Effect::Ap(ap) = effect {
        let limit = ap_buy_threshold(pkg).or_bad_request("该物品无法使用（缺少理智上限配置）")?;
        let next = current_ap(state, Some(pkg), now).checked_add(ap).or_bad_request("理智数量溢出")?;
        RuleError::reject_if(next > limit, "使用后理智将超过上限")?;
    }
    payment.apply(state)?;
    match effect {
        Effect::Pack(pack) => {
            for bundle in pack {
                // 礼袋可以保留，内含的联动寻访券仍按原寻访期次到期。
                let expiry = crate::gacha::TicketSource::for_kind(&bundle.item_type)
                    .map(|source| {
                        source.expiry(pkg, &bundle.id).or_internal("礼包寻访券缺少有效期")
                    })
                    .transpose()?;
                if expiry.is_some_and(|ts| !consumable::active(ts, now)) { continue; }
                crate::grant::grant_exact(state, Some(pkg), now, &bundle, expiry)?;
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
        .root(GAME_DATA_TABLE)?
        .i64("ApBuyThreshold")
        .filter(|&limit| limit > 0)
}

pub struct ExpiredConsumables {
    instances: Vec<(&'static [&'static str], String, String)>,
    ap: std::collections::BTreeMap<i64, i64>,
}

impl ExpiredConsumables {
    pub(crate) fn scan(
        state: &mut PlayerState, package: &Package, now: i64,
    ) -> RuleResult<(Option<Self>, i64)> {
        let mut next = i64::MAX;
        let mut expired = Self { instances: Vec::new(), ap: Default::default() };
        for path in consumable::LOCATIONS {
            next = next.min(expired.scan_stock(state, package, now, path)?);
        }
        expired.instances.sort_unstable();
        Ok(((!expired.instances.is_empty()).then_some(expired), next))
    }

    fn scan_stock(
        &mut self, state: &mut PlayerState, package: &Package, now: i64, path: &'static [&'static str],
    ) -> RuleResult<i64> {
        let mut next = i64::MAX;
        let Some(items) = state.object_rows(path) else { return Ok(next) };
        for (id, stock) in items {
            for (inst, row) in stock.entries() {
                let Some(ts) = row.get_i64("ts").filter(|&ts| ts > 0) else { continue };
                if consumable::active(ts, now) {
                    next = next.min(ts);
                    continue;
                }
                let Some(kind) = package.item(id).and_then(|item| item.enum_name("ItemType", ITEM_TYPE_ENUM)) else { continue };
                match kind {
                    "AP_SUPPLY" => {
                        let supply = package.ap_supply(id).or_internal("缺少理智药剂配置")?;
                        if !supply.require_bool("HasTs")? { continue; }
                        // 雪山降临 1101 版本更新后到期的药剂才会自动使用。
                        let start = package.activity_info(dtnext_rules_core::activity::act46side::ORIGINAL)
                            .and_then(|activity| activity.i64("StartTime")).filter(|ts| *ts > 0)
                            .or_internal("理智药剂自动使用的生效时间缺失")?;
                        if ts >= start {
                            let count = row.get_i64("count").filter(|n| *n >= 0).or_internal("过期药剂数量无效")?;
                            let ap = supply.require_i64("Ap")?;
                            RuleError::internal_if(ap <= 0, "理智药剂回复量无效")?;
                            if count > 0 {
                                let total = self.ap.entry(ts).or_default();
                                *total = total.saturating_add(ap.saturating_mul(count));
                            }
                        }
                    }
                    // 寻访数据契约由商店按期次兑换为寻访参数模型。
                    "LMTGS_COIN" => continue,
                    _ if dtnext_rules_core::item::is_consumable_type(kind) => {}
                    _ => continue,
                }
                self.instances.push((path, id.to_string(), inst.to_owned()));
            }
        }
        Ok(next)
    }

    pub fn apply(self, state: &mut PlayerState, package: &Package) -> RuleResult {
        if !self.ap.is_empty() {
            let limit = ap_buy_threshold(package).or_internal("缺少理智药剂回复上限")?;
            // 超过自然恢复上限会停表，不能先恢复到登录时间再一次性加药。
            for (at, amount) in self.ap {
                let room = limit.saturating_sub(current_ap(state, Some(package), at));
                if room > 0 { grant_ap(state, Some(package), at, amount.min(room))?; }
            }
            crate::system_push::enqueue(state, "apSupplyAutoUse", json!({}))?;
        }
        for (path, id, inst) in self.instances {
            state.remove_value_with_delta(&[path, &[id.as_str(), inst.as_str()]].concat())?;
        }
        Ok(())
    }
}
