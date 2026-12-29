use dtnext_rules_core::prelude::*;

/// 商店扣款后以商店为准，活动余额只用于补全导入档。
pub(crate) struct ShopCoin<'a, const N: usize = 4> {
    coin: [&'a str; 3],
    mirror: [&'a str; N],
}

impl<'a, const N: usize> ShopCoin<'a, N> {
    pub const fn new(shop: &'a str, mirror: [&'a str; N]) -> Self {
        Self {
            coin: ["tshop", shop, "coin"],
            mirror,
        }
    }

    pub fn balance(&self, state: &mut PlayerState) -> i64 {
        state.get_i64(&self.coin).or_else(|| state.get_i64(&self.mirror)).unwrap_or_default()
    }

    /// 仅写余额，避免在首次发币时提前创建商店购买记录。
    pub fn write_mirrors(&self, state: &mut PlayerState, balance: i64) -> RuleResult {
        state.set_i64(&self.coin, balance)?;
        state.set_i64(&self.mirror, balance)?;
        Ok(())
    }

    pub fn credit_mirrors(&self, state: &mut PlayerState, added: i64) -> RuleResult {
        let balance = self.balance(state).saturating_add(added);
        self.write_mirrors(state, balance)
    }
}

impl ShopCoin<'_> {
    fn ensure_shop(&self, state: &mut PlayerState) -> RuleResult {
        state.set_if_missing(&self.coin[..2], || json!({"info": [], "progressInfo": {}}))?;
        Ok(())
    }

    pub fn write(&self, state: &mut PlayerState, balance: i64) -> RuleResult {
        self.ensure_shop(state)?;
        self.write_mirrors(state, balance)
    }

    // 关卡可能先发币，再初始化完整活动。此时不能提前创建只有余额的活动记录。
    pub fn sync_existing_activity(
        &self,
        state: &mut PlayerState,
        balance: i64,
        repair_null_shop: bool,
    ) -> RuleResult {
        if repair_null_shop && state.get(&self.coin[..2]).is_none_or(|value| value.is_null()) {
            state.set_value(
                &self.coin[..2],
                json!({"coin": balance, "info": [], "progressInfo": {}}),
            )?;
        } else {
            self.ensure_shop(state)?;
            if state.get_i64(&self.coin) != Some(balance) {
                state.set_i64(&self.coin, balance)?;
            }
        }
        if state.contains(&self.mirror[..3]) && state.get_i64(&self.mirror) != Some(balance) {
            state.set_i64(&self.mirror, balance)?;
        }
        Ok(())
    }
}

pub(in crate::activities) fn credit_shop_coin(
    state: &mut PlayerState,
    activity_type: &str,
    edition: &str,
    shop: &str,
    added: i64,
) -> RuleResult {
    let wallet = ShopCoin::new(shop, ["activity", activity_type, edition, "coin"]);
    let balance = wallet.balance(state).max(0).saturating_add(added);
    wallet.write(state, balance)
}

// 同一期次的商店与代币只能成对使用，刷新余额与发奖共用入账规则。
macro_rules! edition_shops {
    ($grant:ident $(, $sync:ident)?; $entries:expr => |$state:ident, $id:ident, $shop:ident, $item:ident, $gain:ident| $credit:expr) => {
        pub(crate) const CURRENCIES: [(&str, &str, &str); 2] = $entries;

        fn credit_edition(
            $state: &mut PlayerState, $id: &str, $shop: &str, $item: &str, $gain: i64,
        ) -> RuleResult {
            $credit
        }

        pub(crate) fn $grant(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
            let Some((edition, shop, item)) = CURRENCIES.into_iter().find(|&(_, _, item)| item == reward.id) else {
                return Ok(false);
            };
            credit_edition(state, edition, shop, item, reward.count)?;
            Ok(true)
        }

        $(pub(crate) fn $sync(state: &mut PlayerState, edition: &str) -> RuleResult {
            if let Some((_, shop, item)) = CURRENCIES.into_iter().find(|&(id, _, _)| id == edition) {
                credit_edition(state, edition, shop, item, 0)?;
            }
            Ok(())
        })?
    };
}

pub(in crate::activities) use edition_shops;
