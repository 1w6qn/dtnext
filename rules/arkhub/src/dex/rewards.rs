use super::super::ACTIVITY_ID;
use super::*;
use dtnext_rules_core::reset::{game_day_key, latest_game_day_start};

pub(super) fn daily_supply(dex: &mut Dex, content: &Content<'_>, now: i64) -> RuleResult<Value> {
    if dex.supply_day.is_some_and(|day| day >= game_day_key(now)) {
        return Ok(json!({"code": OK, "coin": dex.coin, "claimed": false}));
    }
    let (rewards, item_changes) = content.grant_configured_reward(dex, "reward_daily_task_01")?;
    dex.supply_day = Some(game_day_key(now));
    dex.supply_days = dex.supply_days.saturating_add(1);
    if now >= PHASE_TWO {
        dex.phase_two_supply_days = dex.phase_two_supply_days.saturating_add(1);
    }
    Ok(json!({
        "code": OK, "coin": dex.coin, "claimed": true, "itemChanges": item_changes, "rewards": rewards,
        "dailyTaskTs": latest_game_day_start(now),
    }))
}

// 已领取时直接返回，跳过图鉴序列化和计数器回写。
pub(super) fn claim_guide(
    state: &mut PlayerState,
    dex: &mut Dex,
    package: Option<&Package>,
    now: i64,
    args: &Value,
) -> RuleResult<Option<Value>> {
    let reward = match args["rewardId"].as_str() {
        Some("reward_guide_01") => "reward_guide_01",
        Some("reward_guide_02") if now >= PHASE_TWO => "reward_guide_02",
        _ => return Err(RuleError::bad_request("奇象巡展引导奖励未开放")),
    };
    let claimed = ["dnExt", "arkhub", "claimedRewards", reward];
    if state.get(&claimed).is_some() {
        return Ok(None);
    }
    let introduction = state.get_i64_or_zero(INTRO_GUIDE);
    RuleError::reject_if(
        state.get_i64_or_zero(CAPTURE_GUIDE) == 0
            || (reward == "reward_guide_02" && introduction == 0),
        "奇象巡展引导尚未完成",
    )?;
    let (rewards, item_changes) = Content::load(package)?.grant_configured_reward(dex, reward)?;
    state.set_value(&claimed, json!(true))?;
    if reward == "reward_guide_01" {
        state.set_i64(CAPTURE_GUIDE, 2)?;
        if introduction == 1 {
            state.set_i64(INTRO_GUIDE, 2)?;
        }
    } else {
        state.set_i64(
            &["dnExt", "arkhub", "guideFlags", "capture_update_guide"],
            1,
        )?;
    }
    Ok(Some(json!({
        "code": OK, "coin": dex.coin, "claimed": true,
        "itemChanges": item_changes, "rewards": rewards,
    })))
}

impl Content<'_> {
    pub(super) fn grant_settlement_rewards(
        &self,
        dex: &mut Dex,
        coin: i64,
        mode: &str,
        drop_seed: Option<u64>,
    ) -> RuleResult<(Vec<Value>, Vec<Value>)> {
        if coin == 0 {
            return Ok((Vec::new(), Vec::new()));
        }
        let gold = self.item(GOLD_ID).or_internal("缺少奇象兑换券配置")?;
        let gained = grant_stack(&mut dex.coin, coin, gold)?;
        let mut rewards = Vec::new();
        if gained > 0 {
            rewards.push(json!({"id": GOLD_ID, "count": gained}));
        }
        let mut changes = Vec::new();
        if let Some((id, count, gained)) =
            drop_seed.and_then(|seed| self.roll_settlement_item(dex, mode, seed))
        {
            dex.items.insert(id, count);
            rewards.push(json!({"id": id, "count": gained}));
            changes.push(json!({"itemId": id, "count": count}));
        }
        Ok((rewards, changes))
    }

    fn roll_settlement_item(&self, dex: &Dex, mode: &str, seed: u64) -> Option<(i64, i64, i64)> {
        use rand::{rngs::StdRng, SeedableRng};
        let choices = dtnext_rules_drops::mode_pool(self.package, mode, ACTIVITY_ID)?;
        // 堆叠已满时本次掉落作废，不把概率转移给其他物品。
        let (item, qty) =
            dtnext_rules_drops::draw_mode(choices, &mut StdRng::seed_from_u64(seed))?;
        let id = item.parse::<i64>().ok()?;
        let spec = self.item(id).filter(|r| r.i64("ItemType") == Some(3))?;
        let old = dex.items.get(&id).copied().unwrap_or_default();
        let count = old.checked_add(qty)?.min(spec.i64("StackLimit")?);
        (count > old).then_some((id, count, count - old))
    }

    fn grant_configured_reward(
        &self,
        dex: &mut Dex,
        reward: &str,
    ) -> RuleResult<(Vec<Value>, Vec<Value>)> {
        let row = self
            .activity
            .dict_record("RewardDataDict", reward)
            .ok_or_else(|| RuleError::internal(format!("缺少奇象巡展奖励 {reward}")))?;
        let mut rewards = Vec::new();
        let mut changes = Vec::new();
        for item in row.records("ItemList") {
            let item_type = item
                .i64("ItemType")
                .ok_or_else(|| RuleError::internal(format!("奇象巡展奖励缺少物品类型 {reward}")))?;
            let count = item
                .i64("Count")
                .filter(|&count| count > 0)
                .ok_or_else(|| RuleError::internal(format!("奇象巡展奖励数量无效 {reward}")))?;
            let definition = item
                .str("ItemId")
                .and_then(|id| self.items.dict_record("ItemData", id))
                .filter(|row| row.i64("ItemType") == Some(item_type))
                .ok_or_else(|| RuleError::internal(format!("奇象巡展奖励物品无效 {reward}")))?;
            let id = definition
                .i64("ItemNumId")
                .ok_or_else(|| RuleError::internal(format!("奇象巡展奖励缺少物品编号 {reward}")))?;
            let current = match item_type {
                2 if id == GOLD_ID => &mut dex.coin,
                3 if id > 0 => dex.items.entry(id).or_default(),
                _ => {
                    return Err(RuleError::internal(format!(
                        "奇象巡展奖励类型无效 {reward}"
                    )))
                }
            };
            let gained = grant_stack(current, count, definition)?;
            if gained > 0 {
                if item_type == 3 {
                    changes.push(json!({"itemId": id, "count": *current}));
                }
                rewards.push(json!({"id": id, "count": gained}));
            }
        }
        Ok((rewards, changes))
    }
}

fn grant_stack(current: &mut i64, count: i64, definition: Record<'_>) -> RuleResult<i64> {
    let limit = definition
        .i64("StackLimit")
        .filter(|&limit| limit > 0)
        .or_internal("奇象巡展奖励堆叠上限无效")?;
    let before = *current;
    *current = before.max(before.saturating_add(count).min(limit));
    Ok(*current - before)
}
