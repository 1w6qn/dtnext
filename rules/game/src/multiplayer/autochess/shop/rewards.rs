use super::*;
use crate::reward_claim::Batch;

impl Ledger {
    pub(super) fn claim_prizes(
        mut self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        catalog: &Catalog<'_>,
    ) -> RuleResult<Value> {
        let prizes = catalog
            .goods()
            .field_object("accumulativePrizeGoods")
            .or_internal("卫戍商店累计消费奖励目录缺失")?;

        let used = self.spent();
        let mut available = Vec::new();
        for (id, prize) in prizes {
            let required = nonnegative_integer(prize, "costTotal")?;
            if used >= required {
                available.push((required, id.as_str(), prize));
            }
        }
        available.sort_by_key(|(required, id, _)| (*required, *id));
        let rows = available.into_iter().map(|(_, id, prize)| Ok((id, prize)));
        let batch = Batch::collect(rows, self.received(), |_, prize| {
            let reward = RewardBundle::new(
                required_string(prize, "itemId")?,
                positive_integer(prize, "count")?,
                enum_name(package, prize.get("itemType"), ITEM_TYPE_ENUM)?,
            );
            Ok(Some([reward]))
        })?;
        if batch.ids.is_empty() {
            return Ok(json!({"itemList": [], "pushMessage": []}));
        }

        state.try_update(|next| {
            let items = crate::template_shop::grant_template_rewards(next, Some(package), now, &batch.rewards)?;
            self.record_claims(batch.ids);
            self.save(next, catalog)?;
            next.record_rule("卫戍商店累计消费达到领奖档位");
            Ok(json!({"itemList": items, "pushMessage": []}))
        })
    }
}
