use dtnext_state::PlayerState;
use serde_json::json;
use crate::RuleError;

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

    pub fn stored_balance(&self, state: &mut PlayerState) -> Option<i64> {
        state.get_i64(&self.coin).or_else(|| state.get_i64(&self.mirror))
    }

    pub fn balance(&self, state: &mut PlayerState) -> i64 {
        self.stored_balance(state).unwrap_or_default()
    }

    /// 仅写余额，避免在首次发币时提前创建商店购买记录。
    pub fn write_mirrors(&self, state: &mut PlayerState, balance: i64) -> Result<(), RuleError> {
        state.set_i64(&self.coin, balance)?;
        state.set_i64(&self.mirror, balance)?;
        Ok(())
    }

    pub fn credit_mirrors(&self, state: &mut PlayerState, added: i64) -> Result<(), RuleError> {
        let balance = self.balance(state).saturating_add(added);
        self.write_mirrors(state, balance)
    }
}

impl ShopCoin<'_> {
    fn ensure_shop(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        state.set_if_missing(&self.coin[..2], || json!({"info": [], "progressInfo": {}}))?;
        Ok(())
    }

    pub fn write(&self, state: &mut PlayerState, balance: i64) -> Result<(), RuleError> {
        self.ensure_shop(state)?;
        self.write_mirrors(state, balance)
    }

    // 关卡可能先发币，再初始化完整活动。此时不能提前创建只有余额的活动记录。
    pub fn sync_existing_activity(
        &self,
        state: &mut PlayerState,
        balance: i64,
        repair_null_shop: bool,
    ) -> Result<(), RuleError> {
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
) -> Result<(), RuleError> {
    let wallet = ShopCoin::new(shop, ["activity", activity_type, edition, "coin"]);
    let balance = wallet.balance(state).max(0).saturating_add(added);
    wallet.write(state, balance)
}
