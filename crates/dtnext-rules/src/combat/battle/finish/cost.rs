use std::collections::BTreeSet;

use dtnext_rules_core::prelude::*;
use dtnext_state::DungeonStageField;

use super::super::policy;
use super::{activity, continuous, Settlement, COMPLETE_STATE, FAIL_STATE, PENDING_BATTLE};
use crate::ext::ext_set;

pub(super) struct Cost {
    pub(super) charged: i64,
    pub(super) runs: i64,
    pub(super) total: i64,
    pub(super) net_ap_favor: bool,
    full_failure_refund: bool,
    continuous: bool,
    multiple: Option<i64>,
}

impl Cost {
    pub(super) fn single(&self) -> bool {
        !self.continuous && self.multiple.is_none()
    }

    pub(super) fn unused_ap(&self) -> i64 {
        self.multiple
            .map_or(0, |count| (count - self.runs) * self.charged)
    }
}

impl<'a> Settlement<'a, super::Pending> {
    pub(super) fn consume_pending(
        mut self,
        state: &mut PlayerState,
        activities: &activity::Activities<'_>,
    ) -> RuleResult<Settlement<'a, Cost>> {
        let (pending, report) = (self.pending, self.report);
        let (is_practice, campaign_entry) = (self.outcome.is_practice, self.outcome.campaign);
        let ap_charged = pending["apCharged"]
            .as_i64()
            .filter(|&amount| amount >= 0)
            .or_internal("开战凭证的理智消耗缺失或无效")?;
        let continuous = pending.get("continuous").is_some();
        let multiple = pending
            .get("multipleTimes")
            .map(|value| {
                value
                    .as_i64()
                    .filter(|times| (2..=continuous::MAX_ROUNDS).contains(times))
                    .filter(|_| !continuous && !campaign_entry && !is_practice && ap_charged > 0)
                    .or_internal("代理指挥+凭证无效")
            })
            .transpose()?;
        if multiple.is_some()
            && (continuous::flag(report, "giveUp") || continuous::flag(report, "interrupt"))
        {
            self.outcome.complete_state = FAIL_STATE;
        }
        let complete_state = self.outcome.complete_state;
        let passed = self.passed();
        let (full_failure_refund, net_ap_favor) = self.cost_policy(ap_charged, continuous)?;
        if continuous && passed {
            self.debit_continuous(state)?;
        }
        let squad = pending.get("squad").or_internal("开战凭证缺少编队")?;
        let assist_friend = !pending["assistFriend"].is_null() && pending["assistFriend"] != "";
        let is_replay = continuous::flag(pending, "isReplay");
        let auto_replay_cancelled = self.auto_replay_cancelled(multiple.is_some(), is_replay);
        let runs = multiple
            .filter(|_| complete_state == COMPLETE_STATE && !auto_replay_cancelled)
            .unwrap_or(1);
        let total_won_ap = ap_charged
            .checked_mul(runs)
            .or_internal("代理指挥+理智总额溢出")?;
        if multiple.is_some()
            && passed
            && !continuous::debit_ap(state, Some(self.package), self.now, total_won_ap)?
        {
            return Err(RuleError::bad_request("剩余理智不足以结算代理指挥+"));
        }
        ext_set(state, &["battle", PENDING_BATTLE, "settled"], json!(1))?;
        if pending["entry"].as_str() == Some("quest") {
            let eligible = complete_state == COMPLETE_STATE
                && !assist_friend
                && !is_practice
                && multiple.is_none()
                && (!is_replay || auto_replay_cancelled)
                && activities.can_replay(&self.stage.stage_id);
            ext_set(
                state,
                &["battle", PENDING_BATTLE, "replaySaveEligible"],
                json!(eligible),
            )?;
        }
        let outcome = &mut self.outcome;
        outcome.applied = true;
        outcome.stage_id = Some(self.stage.stage_id.clone());
        outcome.mainss = activities.mainss();
        outcome.campaign_kind = self.campaign_gain.as_ref().map(|(kind, _)| kind.as_i64());
        outcome.squad = squad.clone();
        outcome.assist_friend = assist_friend;
        outcome.is_replay = is_replay;
        outcome.auto_replay_cancelled = auto_replay_cancelled;

        outcome.evidence.runs = runs;
        outcome.evidence.hit("战报与未结算的开战凭证匹配");
        if continuous {
            outcome.evidence.hit("连续代理按场结算");
        } else if multiple.is_some() {
            outcome.evidence.hit("代理指挥+按实际场次结算");
        }
        let phase = Cost {
            charged: ap_charged,
            runs,
            total: total_won_ap,
            continuous,
            multiple,
            full_failure_refund,
            net_ap_favor,
        };
        let Self {
            package, pending, stage, report, stats, battle_data, started_at, now,
            campaign_gain, outcome, phase: super::Pending,
        } = self;
        Ok(Settlement {
            package, pending, stage, report, stats, battle_data, started_at, now,
            campaign_gain, outcome, phase,
        })
    }

    fn cost_policy(
        &self,
        ap_charged: i64,
        continuous: bool,
    ) -> RuleResult<(bool, bool)> {
        let (pending, package) = (self.pending, self.package);
        let (is_practice, campaign_entry) = (self.outcome.is_practice, self.outcome.campaign);
        let complete_state = self.outcome.complete_state;
        let passed = self.passed();
        let full_failure_refund = !passed && !campaign_entry && !is_practice && !continuous
            && policy::legacy_flag(pending, "fullFailureRefund")?
                .unwrap_or(self.started_at >= policy::FREE_PRACTICE_AND_REFUND);
        let net_ap_favor = !is_practice && (passed || campaign_entry)
            && policy::legacy_flag(pending, "netApFavor")?
                .unwrap_or(self.started_at >= policy::NET_AP_FAVOR);
        if !is_practice && !campaign_entry {
            if passed && !net_ap_favor {
                policy::require_favor(package, complete_state)?;
            } else if !passed
                && ap_charged > 0
                && !full_failure_refund
                && pending["apFailReturn"].is_null()
            {
                policy::require_refund(package)?;
            }
        }
        Ok((full_failure_refund, net_ap_favor))
    }

    fn debit_continuous(&self, state: &mut PlayerState) -> RuleResult {
        let deferred = self.pending["apFailReturn"]
            .as_i64()
            .or_internal("连续代理凭证缺少延后扣除的理智")?;
        RuleError::reject_if(
            !continuous::debit_ap(state, Some(self.package), self.now, deferred)?,
            "剩余理智不足以结算本场连续代理",
        )?;
        if self.pending["continuousApShield"].as_bool() == Some(true) {
            state.set_dungeon_stage(&self.stage.stage_id, DungeonStageField::NoCostCount, 1)?;
        }
        Ok(())
    }

    fn auto_replay_cancelled(&self, multiple: bool, is_replay: bool) -> bool {
        let cancelled = self.stats.is_some_and(|stats| {
            let flag = &stats["autoReplayCancelled"];
            flag == true || flag.as_i64().is_some_and(|n| n != 0)
        });
        // 代理接管标志也可单独随请求统计送达，续战、录像和多倍结算必须使用同一个判定。
        cancelled
            || ((multiple || (is_replay && self.pending["entry"].as_str() == Some("quest")))
                && self
                    .battle_data
                    .and_then(|data| data.get("stats"))
                    .is_some_and(|stats| continuous::flag(stats, "autoReplayCancelled")))
    }
}

impl Settlement<'_, Cost> {
    pub(super) fn on_failure(
        &mut self,
        state: &mut PlayerState,
        activity: &activity::Battle<'_>,
    ) -> RuleResult {
        let cost = &self.phase;
        let stage = self.stage;
        let outcome = &mut self.outcome;
        let ap_charged = cost.charged;
        let single = cost.single();
        let mut refund = activity.failure_refund(cost.full_failure_refund, ap_charged, !single);
        outcome.evidence.hit("未通关，按失败规则结算返还");
        outcome.record_incomplete_stage(state, &stage.stage_id, single)?;
        if outcome.no_cost_cnt.is_some() {
            outcome.evidence.hit("本次不消耗理智");
            refund = stage.ap_cost;
        }
        if outcome.state_after == FAIL_STATE {
            outcome.enemies = record_failed_encounters(state, &stage.stage_id, self.report)?;
            outcome.write_dex = !outcome.enemies.is_empty();
        }
        let refund = refund.max(0).min(ap_charged);
        outcome.ap_fail_return = refund + cost.unused_ap();
        if refund > 0 && single {
            dtnext_rules_core::item::refund_ap(state, Some(self.package), self.now, refund)?;
        }
        // 多倍代理的回包还包含未打场次的费用，只有本场的净消耗可计入任务。
        self.record_ap_spent(state, ap_charged - refund)?;
        activity.on_failure(state, &mut self.outcome)
    }
}

/// 演习也可能把未通关关卡标为 FAIL；敌情以历次正式尝试的实际遭遇为准。
fn record_failed_encounters(
    state: &mut PlayerState,
    stage_id: &str,
    report: &Value,
) -> RuleResult<Vec<String>> {
    let enemies = some_or!(
        report["battleData"]["stats"]["enemyList"].as_object(),
        return Ok(Vec::new())
    );
    let mut recorded = match state.get(&["dexNav", "enemy", "stage", stage_id]) {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(ids)) => ids,
        _ => return Ok(Vec::new()),
    };
    let known: BTreeSet<_> = recorded.iter().filter_map(Value::as_str).collect();
    let added: Vec<_> = enemies
        .keys()
        .filter(|id| !id.trim().is_empty() && !known.contains(id.as_str()))
        .cloned()
        .collect();
    if !added.is_empty() {
        recorded.extend(added.iter().cloned().map(Value::String));
        dtnext_rules_core::stage::write_dex_enemy(state, stage_id, recorded)?;
    }
    Ok(added)
}
