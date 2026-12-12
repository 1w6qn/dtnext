use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::{grant::RewardBundle, RuleError};

pub(crate) enum ActivityMirror {
    Always,
    ExistingBalance,
}

pub(crate) enum WalletInit {
    CreateMissingShop,
    FillMissingFields,
    RepairNulls,
}

pub(crate) struct ActivityWallet<'a> {
    pub shop: &'a str,
    pub token: &'a str,
    pub activity_coin: [&'a str; 4],
    pub mirror: ActivityMirror,
    pub init: WalletInit,
    pub invalid_balance: &'static str,
}

impl ActivityWallet<'_> {
    pub fn credit(&self, state: &mut PlayerState, added: i64) -> Result<(), RuleError> {
        let shop_coin = ["tshop", self.shop, "coin"];
        let activity = state.get_i64(&self.activity_coin);
        let inventory = state.inventory_count(self.token).max(0);
        // 导入档可能只有一个余额镜像。旧仓库是独立发放的代币，迁入成功后才清除。
        let balance = state
            .get_i64(&shop_coin)
            .or(activity)
            .unwrap_or(0)
            .checked_add(inventory)
            .and_then(|balance| balance.checked_add(added))
            .filter(|balance| *balance >= 0)
            .ok_or_else(|| RuleError::internal(self.invalid_balance))?;

        let activity_mirror = (matches!(self.mirror, ActivityMirror::Always) || activity.is_some())
            .then_some(self.activity_coin.as_slice());
        let mut mirrors = [Some(shop_coin.as_slice()), activity_mirror];
        match self.init {
            WalletInit::CreateMissingShop => {
                if !state.contains(&shop_coin[..2]) {
                    state.set_value(&shop_coin[..2], json!({"info": [], "progressInfo": {}}))?;
                }
            }
            WalletInit::RepairNulls => {
                for path in [
                    &self.activity_coin[..2],
                    &self.activity_coin[..3],
                    &shop_coin[..2],
                ] {
                    if state.get(path) == Some(Value::Null) {
                        state.set_value(path, json!({}))?;
                    }
                }
                self.fill_shop_fields(state, true)?;
            }
            // 故事集首次建档时先写活动分区，保持全量和增量的分区顺序。
            WalletInit::FillMissingFields => mirrors.reverse(),
        }
        for path in mirrors.into_iter().flatten() {
            state.set_i64(path, balance)?;
        }
        if matches!(self.init, WalletInit::FillMissingFields) {
            self.fill_shop_fields(state, false)?;
        }
        if inventory > 0 {
            state.inventory_remove_with_delta(self.token)?;
        }
        Ok(())
    }

    fn fill_shop_fields(
        &self,
        state: &mut PlayerState,
        repair_null: bool,
    ) -> Result<(), RuleError> {
        for (field, default) in [("info", json!([])), ("progressInfo", json!({}))] {
            let path = ["tshop", self.shop, field];
            if !state.contains(&path) || (repair_null && state.get(&path) == Some(Value::Null)) {
                state.set_value(&path, default)?;
            }
        }
        Ok(())
    }

    pub fn grant(&self, state: &mut PlayerState, reward: &RewardBundle) -> Result<bool, RuleError> {
        if reward.id != self.token {
            return Ok(false);
        }
        self.credit(state, reward.count)?;
        Ok(true)
    }
}

/// 商店优先，活动分区只作余额镜像；这类代币不从仓库迁入。
pub(in crate::activities) fn credit_shop_coin(
    state: &mut PlayerState,
    activity_type: &str,
    edition: &str,
    shop: &str,
    added: i64,
) -> Result<(), RuleError> {
    let coin = ["tshop", shop, "coin"];
    let mirror = ["activity", activity_type, edition, "coin"];
    let balance = state
        .get_i64(&coin)
        .or_else(|| state.get_i64(&mirror))
        .unwrap_or_default()
        .max(0)
        .saturating_add(added);
    if !state.contains(&coin[..2]) {
        state.set_value(&coin[..2], json!({"info": [], "progressInfo": {}}))?;
    }
    state.set_i64(&coin, balance)?;
    state.set_i64(&mirror, balance)?;
    Ok(())
}
