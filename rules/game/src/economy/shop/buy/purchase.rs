use super::{
    buy_cash_good, buy_furni_good, buy_furni_group, buy_gacha_skin_good, buy_gp_good,
    buy_skin_good, buy_store_good, prepare_store_purchase, BuyOutcome, PackPayment,
};
use crate::{GachaTables, PlayerEdit, ShopListKind, ShopTables};
use dtnext_rules_core::prelude::*;

#[derive(Debug, Clone)]
pub enum ShopPurchase {
    Store {
        kind: ShopListKind,
        good_id: String,
        count: i64,
    },
    FurniGood {
        good_id: String,
        buy_count: i64,
        cost_type: Option<String>,
    },
    FurniGroup {
        group_id: Option<String>,
        goods: Value,
        cost_type: Option<String>,
    },
    Skin {
        good_id: String,
    },
    GachaSkin {
        good_id: String,
    },
    Cash {
        good_id: String,
    },
    Gp {
        good_id: String,
    },
    GpWithTicket {
        good_id: String,
        ticket_id: String,
    },
}

impl ShopPurchase {
    pub fn check_goods<E>(
        &self,
        mut check: impl FnMut(&str) -> Result<(), E>,
    ) -> Result<(), E> {
        match self {
            Self::FurniGroup { goods, .. } => {
                for row in goods.array_items() {
                    if let Some(id) = row["id"].as_str() {
                        check(id)?;
                    }
                }
                Ok(())
            }
            Self::Store { good_id, .. }
            | Self::FurniGood { good_id, .. }
            | Self::Skin { good_id }
            | Self::GachaSkin { good_id }
            | Self::Cash { good_id }
            | Self::Gp { good_id }
            | Self::GpWithTicket { good_id, .. } => check(good_id),
        }
    }
}

pub struct ShopInputs<'a> {
    pub package: Option<&'a Package>,
    pub shop: &'a ShopTables,
    pub gacha: Option<&'a GachaTables>,
    pub voucher: Option<&'a crate::VoucherTable>,
    pub free_cash: bool,
    pub gacha_skin_seed: Option<u64>,
}

pub fn purchase_shop_good(
    player: PlayerEdit<'_>,
    inputs: ShopInputs<'_>,
    now: i64,
    purchase: &ShopPurchase,
) -> RuleResult<BuyOutcome> {
    let state = player.state;
    // Day/contract settlement is a wallet transition, not payment for this order.
    if let ShopPurchase::Store { kind, count, .. } = purchase {
        prepare_store_purchase(state, &inputs, now, *kind, *count)?;
    }
    let before = (!matches!(
        purchase,
        ShopPurchase::Cash { .. } | ShopPurchase::Gp { .. } | ShopPurchase::GpWithTicket { .. }
    ))
    .then(|| state.fork());
    let ShopInputs {
        package,
        shop,
        free_cash,
        gacha_skin_seed,
        ..
    } = inputs;
    let outcome = match purchase {
        ShopPurchase::Store {
            kind,
            good_id,
            count,
        } => buy_store_good(state, &inputs, now, *kind, good_id, *count),
        ShopPurchase::FurniGood {
            good_id,
            buy_count,
            cost_type,
        } => buy_furni_good(
            state,
            package,
            now,
            shop,
            good_id,
            *buy_count,
            cost_type.as_deref(),
        ),
        ShopPurchase::FurniGroup {
            group_id,
            goods,
            cost_type,
        } => buy_furni_group(
            state,
            package,
            now,
            shop,
            group_id.as_deref(),
            goods,
            cost_type.as_deref(),
        ),
        ShopPurchase::Skin { good_id } => buy_skin_good(state, package, now, shop, good_id),
        ShopPurchase::GachaSkin { good_id } => {
            let seed = gacha_skin_seed.or_internal("缺少盲盒抽取种子")?;
            buy_gacha_skin_good(state, package, shop, now, good_id, seed)
        }
        ShopPurchase::Cash { good_id } => {
            buy_cash_good(state, package, now, shop, good_id, free_cash)
        }
        ShopPurchase::Gp { good_id } => buy_gp_good(
            state,
            package,
            now,
            shop,
            good_id,
            PackPayment::Direct { free_cash },
        ),
        ShopPurchase::GpWithTicket { good_id, ticket_id } => buy_gp_good(
            state,
            package,
            now,
            shop,
            good_id,
            PackPayment::Ticket(ticket_id),
        ),
    }?;
    let outcome = outcome.require_accepted()?;
    if let Some(before) = before {
        super::transaction::record_exchange(before, state, now, purchase, &outcome)?;
    }
    Ok(outcome)
}
