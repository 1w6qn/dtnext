use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::{merge_item, merge_items};
use serde::Deserialize;

use super::{catalog, progress, supplies, Season, MAX_CLIENT};
use crate::grant::grant_rewards;

const BOUNTY: (&str, &str) = ("CRISIS_SHOP_COIN", "CRS_SHOP_COIN");
pub(super) const PROTOCOL: (&str, &str) = ("CRISIS_RUNE_COIN", "CRS_RUNE_COIN");

pub(super) struct Rewards<'a> {
    state: &'a mut PlayerState,
    package: Option<&'a Package>,
    root: &'a mut Value,
    season_id: &'a str,
    now: i64,
    items: Vec<GrantedItem>,
}

impl<'a> Rewards<'a> {
    pub(super) fn new(
        state: &'a mut PlayerState,
        package: Option<&'a Package>,
        root: &'a mut Value,
        season: &Season<'a>,
    ) -> Self {
        Self {
            state,
            package,
            root,
            season_id: season.id,
            now: season.now,
            items: Vec::new(),
        }
    }

    pub(super) fn challenges(mut self, entries: Vec<&Value>) -> RuleResult<Vec<GrantedItem>> {
        for entry in entries {
            let reward = catalog::Reward::deserialize(entry)
                .map_err(|e| RuleError::internal(format!("危机合约 V1 奖励定义损坏：{e}")))?;
            self.currency(BOUNTY, reward.shop_coin)?;
            self.currency(PROTOCOL, reward.rune_coin)?;
            if let Some(item) = reward.item_reward {
                self.grant(item)?;
            }
        }
        Ok(self.items)
    }

    pub(super) fn bundles(
        mut self,
        rewards: impl IntoIterator<Item = RewardBundle>,
    ) -> RuleResult<Vec<GrantedItem>> {
        for reward in rewards {
            self.grant(reward)?;
        }
        Ok(self.items)
    }

    fn grant(&mut self, bundle: RewardBundle) -> RuleResult {
        match (bundle.id.as_str(), bundle.item_type.as_str()) {
            BOUNTY => self.currency(BOUNTY, bundle.count)?,
            PROTOCOL => self.currency(PROTOCOL, bundle.count)?,
            (_, supplies::SUPPLY_TYPE) => {
                supplies::grant(self.state, self.package, bundle, &mut self.items)?
            }
            _ => merge_items(
                &mut self.items,
                grant_rewards(self.state, self.package, self.now, &[bundle])?,
            ),
        }
        Ok(())
    }

    fn currency(&mut self, currency: (&str, &str), amount: i64) -> RuleResult {
        if amount <= 0 {
            return Ok(());
        }
        if currency == PROTOCOL {
            let season = progress::ensure_season(self.root, self.season_id);
            add_client_amount(&mut season["coin"], amount)?;
            add_client_amount(&mut season["tCoin"], amount)?;
        } else {
            add_client_amount(&mut self.root["shop"]["coin"], amount)?;
        }
        merge_item(
            &mut self.items,
            GrantedItem {
                id: currency.0.to_owned(),
                count: amount,
                ty: currency.1.to_owned(),
            },
        );
        Ok(())
    }
}

fn add_client_amount(value: &mut Value, amount: i64) -> RuleResult {
    let old = match value {
        Value::Null => 0,
        _ => value
            .as_i64()
            .filter(|n| (0..=MAX_CLIENT).contains(n))
            .or_internal("危机合约 V1 货币余额非法")?,
    };
    *value = json!(old
        .checked_add(amount)
        .filter(|n| (0..=MAX_CLIENT).contains(n))
        .or_bad_request("危机合约 V1 货币余额超出上限")?);
    Ok(())
}
