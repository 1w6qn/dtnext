// 只比较玩家物品总量，避免暴露订单标识或把限时物品实例变化算成收支。
use super::{BuyOutcome, ShopPurchase};
use crate::journey_receipts::{record, Receipt};
use dtnext_rules_core::prelude::*;
use dtnext_state::WalletCurrency;

fn label(currency: WalletCurrency) -> &'static str {
    use WalletCurrency::*;
    match currency {
        Gold => "龙门币",
        AndroidDiamond => "安卓源石",
        IosDiamond => "iOS 源石",
        DiamondShard => "合成玉",
        HggShard => "高级凭证",
        LggShard => "资质凭证",
        ClassicShard => "通用凭证",
        SocialPoint => "信用",
        PracticeTicket => "演习券",
        RecruitLicense => "招聘许可",
        InstantFinishTicket => "加急许可",
        GachaTicket => "寻访券",
        TenGachaTicket => "十连券",
        ClassicGachaTicket => "中坚寻访券",
        ClassicTenGachaTicket => "中坚十连券",
        Ap => "理智",
    }
}

fn total(state: &mut PlayerState, id: &str) -> Option<i64> {
    state
        .object_keys(&["consumable", id])
        .unwrap_or_default()
        .into_iter()
        .try_fold(0_i64, |sum, inst| {
            let count = state.get_i64(&["consumable", id, &inst, "count"])?;
            sum.checked_add(count.max(0))
        })
}

// 只记录扣款，收入沿用发货结果。第九项用于标记前八项展示不全。
pub fn net_debits(
    mut before: PlayerState,
    after: &mut PlayerState,
    pool: Option<&str>,
) -> Vec<(String, i64, i64)> {
    let mut amounts = Vec::new();
    for currency in WalletCurrency::ALL {
        let a = before.wallet_balance(currency);
        let b = after.wallet_balance(currency);
        if b < a {
            amounts.push((label(currency).to_owned(), a, b));
        }
    }
    if let Some(pool) = pool {
        let path = ["gacha", "limit", pool, "leastFree"];
        let a = before.get_i64(&path).unwrap_or_default();
        let b = after.get_i64(&path).unwrap_or_default();
        if b < a {
            amounts.push(("本池免费次数".to_owned(), a, b));
        }
    }
    for key in ["consumable", "inventory"] {
        if before.shares_partition(after, key) {
            continue;
        }
        for id in before.object_keys(&[key]).unwrap_or_default() {
            if amounts.len() > 8 {
                return amounts;
            }
            if id.len() > 96
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            {
                continue;
            }
            let (a, b) = if key == "inventory" {
                (before.inventory_count(&id), after.inventory_count(&id))
            } else {
                let (Some(a), Some(b)) = (total(&mut before, &id), total(after, &id)) else {
                    continue;
                };
                (a, b)
            };
            if b < a {
                amounts.push((id, a, b));
            }
        }
    }
    amounts
}

pub(super) fn record_exchange(
    before: PlayerState,
    state: &mut PlayerState,
    now: i64,
    request: &ShopPurchase,
    result: &BuyOutcome,
) -> RuleResult {
    let (subject, action) = match request {
        ShopPurchase::Store { good_id, count, .. } => {
            (good_id.clone(), format!("商店兑换 {count} 份"))
        }
        ShopPurchase::FurniGood {
            good_id, buy_count, ..
        } => (good_id.clone(), format!("购买家具 {buy_count} 份")),
        ShopPurchase::FurniGroup { goods, .. } => (
            "家具组合".to_owned(),
            format!("组合兑换 · {} 项", goods.as_array().map_or(0, Vec::len)),
        ),
        ShopPurchase::Skin { good_id } => (good_id.clone(), "兑换时装".to_owned()),
        ShopPurchase::GachaSkin { good_id } => (good_id.clone(), "时装抽取".to_owned()),
        ShopPurchase::Cash { .. }
        | ShopPurchase::Gp { .. }
        | ShopPurchase::GpWithTicket { .. } => return Ok(()),
    };
    let mut gifts = result
        .items
        .iter()
        .map(|r| (r.id.clone(), r.count))
        .collect::<Vec<_>>();
    if let Some(id) = &result.skin_id {
        if !gifts.iter().any(|(key, _)| key == id) {
            gifts.push((id.clone(), 1));
        }
    }
    let amounts = net_debits(before, state, None);
    record(
        state,
        Receipt {
            at: now,
            kind: "store".into(),
            subject,
            action,
            amounts,
            gifts,
            ..Default::default()
        },
    )
}
