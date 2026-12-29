mod catalog;
mod contracts;
mod settlement;

use dtnext_rules_core::prelude::*;

use super::{v1, v2, CrisisTables};
use catalog::{Catalog, Good, Shelf};
pub use contracts::{refresh_contracts, refresh_firework_exchange};
pub(crate) use contracts::{erato_order, shared_contract_order, ERATO_PROGRESS};
use settlement::Ledger;

const CURRENCY_TRANSFER: i64 = 1_720_512_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ShopVersion {
    V1,
    V2,
}

#[derive(Default)]
pub struct GoodList {
    pub permanent: Vec<Value>,
    pub season: Vec<Value>,
    pub progress: Map<String, Value>,
}

pub struct Purchase {
    pub good_id: String,
    pub count: i64,
    pub perm: Option<i64>,
}

pub fn list(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    version: ShopVersion,
) -> RuleResult<GoodList> {
    // 保留两版的错误优先级。V2 必须先通过准入，才能转移旧版赏金。
    match version {
        ShopVersion::V1 => {
            version.refresh(state, package, now)?;
            version.check_entry(state)?;
        }
        ShopVersion::V2 => {
            version.check_entry(state)?;
            version.refresh(state, package, now)?;
        }
    }
    let package = package.or_internal("危机合约商店需要当前内容包")?;
    let catalog = Catalog::load(package)?;
    let mut list = GoodList::default();
    let mut ledgers = None;
    for good in catalog.active(version, tables, now) {
        let elsewhere = if good.limit >= 0 && good.shares_stock(now) {
            let (current, other) = ledgers.get_or_insert_with(|| {
                (
                    Ledger::load(state, version),
                    Ledger::load(state, version.other()),
                )
            });
            current.additional_purchases(other, &good.id)
        } else {
            0
        };
        list.push(good, version, elsewhere);
    }
    Ok(list)
}

pub fn buy(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    version: ShopVersion,
    purchase: Purchase,
) -> RuleResult<Vec<Value>> {
    version.check_entry(state)?;
    let package = package.or_internal("危机合约商店需要当前内容包")?;
    let catalog = Catalog::load(package)?;
    let good = catalog
        .active(version, tables, now)
        .find(|good| {
            good.id == purchase.good_id
                && purchase
                    .perm
                    .is_none_or(|perm| perm == i64::from(good.permanent()))
        })
        .or_bad_request("当前危机合约商店没有此商品")?;
    RuleError::reject_if(
        !(1..=i64::from(i32::MAX)).contains(&purchase.count),
        "购买数量无效",
    )?;

    state.try_update(|draft| {
        version.refresh(draft, Some(package), now)?;
        let exchange = good.quote(draft, version, now, purchase.count)?;
        exchange.settle(draft, package, now)
    })
}

impl ShopVersion {
    fn root(self) -> &'static str {
        match self {
            Self::V1 => "crisis",
            Self::V2 => "crisisV2",
        }
    }

    fn other(self) -> Self {
        match self {
            Self::V1 => Self::V2,
            Self::V2 => Self::V1,
        }
    }

    fn balance_path(self) -> [&'static str; 3] {
        [self.root(), "shop", "coin"]
    }

    fn ledger_path(self) -> [&'static str; 3] {
        [self.root(), "shop", "info"]
    }

    fn progress_path(self, id: &str) -> [&str; 4] {
        [self.root(), "shop", "progressInfo", id]
    }

    fn check_entry(self, state: &mut PlayerState) -> RuleResult {
        match self {
            Self::V1 => v1::check_entry(state),
            Self::V2 => v2::v2_check_entry(state),
        }
    }

    fn refresh(self, state: &mut PlayerState, package: Option<&Package>, now: i64) -> RuleResult {
        if self == Self::V2 && now >= CURRENCY_TRANSFER {
            transfer_bounty(state)?;
        }
        refresh_contracts(state, package)
    }
}

fn transfer_bounty(state: &mut PlayerState) -> RuleResult {
    let marker = &["crisis", "currencyTransfer"];
    if crate::ext::ext_get(state, marker).is_some() {
        return Ok(());
    }
    let from = ShopVersion::V1.balance_path();
    let to = ShopVersion::V2.balance_path();
    let old = state.get_i64_or_zero(&from);
    if old > 0 {
        let balance = state
            .get_i64_or_zero(&to)
            .checked_add(old)
            .filter(|n| *n <= i64::from(i32::MAX))
            .or_internal("危机合约赏金转换溢出")?;
        state.set_i64(&from, 0)?;
        state.set_i64(&to, balance)?;
    }
    crate::ext::ext_set(state, marker, json!(true))?;
    Ok(())
}

impl GoodList {
    fn push(&mut self, good: &Good, version: ShopVersion, elsewhere: i64) {
        let available = if good.limit < 0 {
            -1
        } else {
            (good.limit - elsewhere).max(0)
        };
        let mut row = json!({
            "goodId": good.id,
            "displayName": null,
            "item": &good.item,
            "progressGoodId": null,
            "price": good.price,
            "availCount": available,
            "itemSupplyTime": good.supply,
        });
        match &good.shelf {
            Shelf::Seasonal { rarity, .. } => {
                row["slotId"] = json!(good.slot);
                row["rarity"] = json!(rarity);
                self.season.push(row);
            }
            Shelf::Permanent { contract, .. } => {
                row["isSingle"] = json!(i64::from(good.limit == 1 && contract.is_none()));
                row["slotId1"] = json!(good.slot);
                row["slotId2"] = json!(0);
                row["seasonId"] = json!(good.season);
                row["title"] = json!(if good.season.is_empty() { 2 } else { 0 });
                if let Some(contract) = contract {
                    row["progressGoodId"] = json!(contract.progress_id);
                    self.progress
                        .insert(contract.progress_id.clone(), contract.tiers(version));
                }
                self.permanent.push(row);
            }
        }
    }
}
