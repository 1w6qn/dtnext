use dtnext_rules_core::item::refund_ap;
use dtnext_rules_core::prelude::*;

use super::super::{
    complete_gain_bonus, grant_player_exp, paradox_meta, ParadoxMeta, GOLD_ID, GOLD_TYPE,
};
use super::cost::Cost;
use super::{campaign, drop_patterns, Settlement, COMPLETE_STATE};
use crate::grant::grant_rewards;

impl Settlement<'_, Cost> {
    pub(super) fn calculate_base_gains(
        &mut self,
        state: &mut PlayerState,
    ) -> RuleResult {
        let cost = &self.phase;
        let (stage, package, now) = (self.stage, self.package, self.now);
        let outcome = &mut self.outcome;
        let complete_state = outcome.complete_state;
        let runs = cost.runs;
        if let Some((_, gain)) = &self.campaign_gain {
            outcome.exp_scale = 1.0;
            outcome.gold_scale = 1.0;
            outcome.exp_gain = gain.exp_gain;
            outcome.gold_gain = gain.gold_gain;
            outcome.ap_fail_return = gain.ap_return.clamp(0, cost.charged);
            let paid = self.pending["apCharged"].i64_or_zero();
            let due = cost.charged - outcome.ap_fail_return;
            if paid > due {
                refund_ap(state, Some(package), now, paid - due)?;
            } else if due > paid {
                RuleError::reject_if(
                    !dtnext_rules_core::item::debit_ap(state, Some(package), now, due - paid)?,
                    "剩余理智不足以结算剿灭委托",
                )?;
            }
        } else {
            let scale = if complete_state != COMPLETE_STATE {
                1.0
            } else if stage.exp_gain > 0 || stage.gold_gain > 0 {
                complete_gain_bonus(package)?
            } else {
                // 基础收益为零时缺失倍率不影响结算，独立的固定奖励不参与倍率计算。
                complete_gain_bonus(package).unwrap_or_default()
            };
            outcome.exp_scale = scale;
            outcome.gold_scale = scale;
            for stage in std::iter::once(stage).chain(cost.linked.paid()) {
                let exp = (stage.exp_gain as f64 * scale).floor() as i64;
                let native_gold = (stage.gold_gain as f64 * scale).floor() as i64;
                // 固定龙门币已含基础收益。
                let gold = if !outcome.override_rewards.is_empty() && stage.stage_id == self.stage.stage_id {
                    native_gold
                } else if matches!(drop_patterns::native_groups(stage, complete_state), dtnext_rules_core::stage::NativeDropGroups::Absent) {
                    let zone = drop_patterns::sample_zone(package, stage);
                    let total = |rank| drop_patterns::fixed(package, zone, &stage.stage_id, rank, false, GOLD_ID);
                    if let Some(n) = total(complete_state) {
                        n
                    } else if let Some(complete_gold) = total(COMPLETE_STATE).filter(|_| {
                        complete_state == dtnext_rules_core::stage::PASS_STATE
                            && dtnext_rules_drops::allow_estimates(package)
                    }) {
                        // 同关三星总额含基础奖励的三星加成，二星只沿用额外掉落部分。
                        let base = (stage.gold_gain as f64 * complete_gain_bonus(package)?).floor() as i64;
                        outcome.evidence.hit("按同关三星龙门币定额扣除基础加成");
                        native_gold + (complete_gold - base).max(0)
                    } else {
                        native_gold
                    }
                } else {
                    native_gold
                };
                outcome.exp_gain = outcome.exp_gain.saturating_add(exp.saturating_mul(runs));
                outcome.gold_gain = outcome.gold_gain.saturating_add(gold.saturating_mul(runs));
            }
        }
        Ok(())
    }

    pub(super) fn grant_base_gains(&mut self, state: &mut PlayerState) -> RuleResult {
        let (package, now) = (self.package, self.now);
        let outcome = &mut self.outcome;
        if let Some((_, gain)) = self.campaign_gain {
            outcome.rewards = gain.grant(state, package, now)?;
        } else if outcome.gold_gain > 0 {
            dtnext_rules_core::item::grant(
                state,
                Some(package),
                now,
                GOLD_ID,
                GOLD_TYPE,
                outcome.gold_gain,
            )?;
            outcome.rewards.push(RewardBundle::new(GOLD_ID, outcome.gold_gain, GOLD_TYPE));
        }
        outcome.exp_gain = grant_player_exp(state, package, now, outcome.exp_gain)?;
        Ok(())
    }

    pub(super) fn favor_gain(&self, ap_spent: i64) -> i64 {
        let cost = &self.phase;
        if cost.net_ap_favor {
            return ap_spent;
        }
        let stage = self.stage;
        if let Some((_, gain)) = &self.campaign_gain {
            gain.favor
        } else {
            std::iter::once(stage).chain(cost.linked.paid())
                .map(|stage| match self.outcome.complete_state {
                    COMPLETE_STATE => stage.complete_favor.max(0),
                    // 新版包已将旧关卡的 PassFavor 刷为满额，历史作战沿用当时的二星规则。
                    2 if stage.ap_cost > 0 && stage.pass_favor == stage.ap_cost
                        && stage.complete_favor == stage.ap_cost => {
                        let daily = self.package.stage(&stage.stage_id).is_some_and(|record| {
                            record.enum_name("StageType", dtnext_data::enums::STAGE_TYPE) == Some("DAILY")
                        });
                        if daily { stage.ap_cost / 2 } else { stage.ap_cost - 1 }
                    }
                    2 => stage.pass_favor.max(0),
                    _ => 0,
                })
                .fold(0i64, i64::saturating_add)
                .saturating_mul(cost.runs)
        }
    }

    pub(super) fn grant_campaign(&mut self, state: &mut PlayerState) -> RuleResult {
        let Some(result) = self.campaign_gain else {
            return Ok(());
        };
        let (stage, package, now) = (self.stage, self.package, self.now);
        let outcome = &mut self.outcome;
        let payout = campaign::accrue_campaign_result(
            state,
            package,
            now,
            &stage.stage_id,
            result,
            outcome.kills,
            !outcome.assist_friend
                && self.started_at >= campaign::sweep_start_time(package).or_internal("剿灭代理开放时间缺失")?,
        )?;
        outcome.campaign_gained = payout.gained;
        outcome.campaign_fee_before = payout.before;
        outcome.campaign_fee_after = payout.before + payout.gained;
        Ok(())
    }

    // 手册关卡不在 StageTable，首通奖励另读手册。
    pub(super) fn grant_paradox(&mut self, state: &mut PlayerState) -> RuleResult {
        let (stage, package, now) = (self.stage, self.package, self.now);
        let outcome = &mut self.outcome;
        if let Some(meta) = paradox_meta(package, &stage.stage_id) {
            if outcome.first_clear && !meta.rewards.is_empty() {
                let granted = grant_rewards(state, Some(package), now, &meta.rewards)?;
                outcome.first_rewards.extend(granted);
            }
            write_paradox_addon(state, now, &meta, outcome.complete_state)?;
        }
        Ok(())
    }
}

// 旧档的 fts 可能是 -1 占位，不能覆盖。startTime 是手册解锁标记。
fn write_paradox_addon(
    state: &mut PlayerState,
    now: i64,
    meta: &ParadoxMeta,
    complete_state: i64,
) -> RuleResult {
    let path = [
        "troop",
        "addon",
        meta.char_id.as_str(),
        "stage",
        meta.stage_id.as_str(),
    ];
    let prev = state.get(&path);
    let prev = prev.as_ref().and_then(Value::as_object);
    let prev_i64 = |field: &str| {
        prev.and_then(|object| object.get(field))
            .and_then(Value::as_i64)
    };
    let fts = prev_i64("fts").unwrap_or(now);
    let start_times = prev_i64("startTimes").unwrap_or(0) + 1;
    let complete_times = prev_i64("completeTimes").unwrap_or(0) + 1;
    let start_time = prev_i64("startTime").unwrap_or(2);
    let value = json!({
        "fts": fts,
        "rts": now,
        "startTimes": start_times,
        "completeTimes": complete_times,
        "state": complete_state,
        "startTime": start_time,
    });
    state.set_value(&path, value)?;
    Ok(())
}
