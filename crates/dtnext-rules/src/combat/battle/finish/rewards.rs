use dtnext_rules_core::item::grant_ap;
use dtnext_rules_core::prelude::*;

use super::super::{
    complete_gain_bonus, grant_player_exp, paradox_meta, policy, ParadoxMeta, CAMPAIGN_DIAMOND_ID,
    CAMPAIGN_DIAMOND_TYPE, GOLD_ID, GOLD_TYPE,
};
use super::cost::Cost;
use super::{campaign, drop_patterns, Settlement, COMPLETE_STATE};
use crate::grant::grant_rewards;

impl Settlement<'_> {
    pub(super) fn calculate_base_gains(
        &mut self,
        state: &mut PlayerState,
        cost: &Cost,
    ) -> RuleResult {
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
            if outcome.ap_fail_return > 0 {
                grant_ap(state, Some(package), now, outcome.ap_fail_return)?;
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
            outcome.exp_gain =
                ((stage.exp_gain as f64 * scale).floor() as i64).saturating_mul(runs);
            let native_gold = (stage.gold_gain as f64 * scale).floor() as i64;
            // 资源关固定龙门币已含基础收益。
            let gold = if matches!(
                stage.complete_drops,
                dtnext_rules_core::stage::NativeDropGroups::Absent
            ) {
                drop_patterns::fixed(
                    package,
                    &stage.zone_id,
                    &stage.stage_id,
                    complete_state,
                    false,
                    GOLD_ID,
                )
                .unwrap_or(native_gold)
            } else {
                native_gold
            };
            outcome.gold_gain = gold.saturating_mul(runs);
        }
        Ok(())
    }

    pub(super) fn grant_base_gains(&mut self, state: &mut PlayerState) -> RuleResult {
        let (package, now) = (self.package, self.now);
        let outcome = &mut self.outcome;
        if outcome.gold_gain > 0 {
            dtnext_rules_core::item::grant(
                state,
                Some(package),
                now,
                GOLD_ID,
                GOLD_TYPE,
                outcome.gold_gain,
            )?;
            outcome.rewards.push(GrantedItem {
                id: GOLD_ID.to_string(),
                count: outcome.gold_gain,
                ty: GOLD_TYPE.to_string(),
            });
        }
        grant_player_exp(state, package, now, outcome.exp_gain)
    }

    pub(super) fn favor_gain(&self, cost: &Cost, ap_spent: i64) -> RuleResult<i64> {
        let stage = self.stage;
        // 「未许之地」起，信赖按净消耗理智发放，不再按通关星级选静态配置。
        let authored_favor = if let Some((_, gain)) = &self.campaign_gain {
            gain.favor
        } else {
            match self.outcome.complete_state {
                COMPLETE_STATE => stage.complete_favor.max(0),
                2 => stage.pass_favor.max(0),
                _ => 0,
            }
            .saturating_mul(cost.runs)
        };
        policy::agreed_value(
            cost.net_ap_favor,
            authored_favor,
            ap_spent,
            "当前原包无法确认本关信赖是否按实际消耗理智结算",
        )
    }

    pub(super) fn grant_campaign(&mut self, state: &mut PlayerState) -> RuleResult {
        let Some((kind, _)) = self.campaign_gain else {
            return Ok(());
        };
        let (stage, package, now) = (self.stage, self.package, self.now);
        let outcome = &mut self.outcome;
        outcome.campaign_fee_before = campaign::campaign_budget(state, package, now)?.current;
        let gained = campaign::accrue_campaign_result(
            state,
            package,
            now,
            &stage.stage_id,
            kind,
            outcome.kills,
            !outcome.assist_friend && !outcome.auto_replay_cancelled,
        )?;
        outcome.campaign_gained = gained;
        outcome.campaign_fee_after = outcome.campaign_fee_before + gained;
        if gained > 0 {
            grant_rewards(
                state,
                Some(package),
                now,
                &[RewardBundle::new(
                    CAMPAIGN_DIAMOND_ID,
                    gained,
                    CAMPAIGN_DIAMOND_TYPE,
                )],
            )?;
        }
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
