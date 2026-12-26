use super::*;
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};

impl Ledger {
    pub(super) fn claim_prizes(
        mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        now: i64,
        catalog: &Catalog<'_>,
    ) -> RuleResult<Value> {
        let prizes = catalog
            .goods()
            .field_object("accumulativePrizeGoods")
            .or_internal("卫戍商店累计消费奖励目录缺失")?;

        let used = self.spent();
        let received = self.received();
        let mut available = Vec::new();
        for (id, prize) in prizes {
            let required = nonnegative_integer(prize, "costTotal")?;
            if used < required
                || received
                    .iter()
                    .any(|value| value.as_str() == Some(id.as_str()))
            {
                continue;
            }
            let reward = RewardBundle::new(
                required_string(prize, "itemId")?,
                positive_integer(prize, "count")?,
                enum_name(package, prize.get("itemType"), ITEM_TYPE_ENUM)?,
            );
            available.push((required, id, reward));
        }
        available.sort_by(|left, right| (left.0, left.1).cmp(&(right.0, right.1)));
        if available.is_empty() {
            return Ok(json!({"itemList": [], "pushMessage": []}));
        }

        let (ids, rewards): (Vec<_>, Vec<_>) = available
            .into_iter()
            .map(|(_, id, reward)| (id.as_str(), reward))
            .unzip();
        state.try_update(|next| {
            let items = grant_rewards(next, package, data, now, &rewards)?;
            self.record_claims(ids.into_iter());
            self.save(next, catalog)?;
            Ok(json!({"itemList": items, "pushMessage": []}))
        })
    }
}

pub(super) fn grant_rewards(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    now: i64,
    rewards: &[RewardBundle],
) -> RuleResult<Vec<Value>> {
    for reward in rewards
        .iter()
        .filter(|reward| reward.item_type == "AUTOCHESS_SKIN")
    {
        let skin = data
            .shared
            .get("skinDataDict")
            .and_then(|skins| skins.get(&reward.id))
            .or_internal("卫戍终端主题定义缺失")?;
        RuleError::internal_if(
            reward.count != 1 || skin.field_str("id") != Some(reward.id.as_str()),
            "卫戍终端主题奖励配置无效",
        )?;
        RuleError::reject_if(
            skin.field_i64("skinStartTime")
                .is_some_and(|start| start > now),
            "卫戍终端主题尚未开放",
        )?;
        if let Some(owned) = state.get(&[ROOT, "skins", &reward.id]) {
            RuleError::internal_if(!owned.is_object(), "卫戍终端主题存档无效")?;
        }
    }
    let mut items = Vec::new();
    for reward in rewards {
        if reward.item_type == "AUTOCHESS_SKIN" {
            if !state.contains(&[ROOT, "skins", &reward.id]) {
                state.set_value(
                    &[ROOT, "skins", &reward.id],
                    json!({"unlockTs": now, "voiceLan": 0}),
                )?;
                crate::system_push::enqueue(
                    state,
                    "unlockAutoChessSkin",
                    json!({"skinId":reward.id}),
                )?;
            }
            items.push(json!({"id": reward.id, "type": reward.item_type, "count": 1}));
        } else if reward.item_type == "EMOTICON_SET" {
            let configured_type = package
                .record(ITEM_TABLE, ITEMS_CONTAINER, &reward.id)
                .and_then(|item| item.i64("ItemType"))
                .and_then(|kind| package.enum_name(ITEM_TYPE_ENUM, kind));
            RuleError::internal_if(
                reward.count != 1 || configured_type != Some("EMOTICON_SET"),
                "卫戍商店表情套组配置无效",
            )?;
            RuleError::reject_if(
                !crate::grant_reward(state, Some(package), now, reward)?,
                "已拥有该商品",
            )?;
            items.push(json!({"id": reward.id, "type": reward.item_type, "count": 1}));
        } else {
            items.extend(crate::template_shop::grant_template_rewards(
                state,
                Some(package),
                now,
                std::slice::from_ref(reward),
            )?);
        }
    }
    Ok(items)
}
