use dtnext_rules_core::prelude::*;
use dtnext_rules_core::report::report_fields;

use super::{
    activity, archive, compatibility, continuous, drop_patterns,
    StandardBattleFinishOutcome as Outcome, StandardBattleStage, COMPLETE_STATE, DUNGEON,
    FAIL_STATE, PENDING_BATTLE,
};
use crate::campaign::{self, CampaignGain, CampaignStageKind};
use crate::ext::{ext_get, ext_set};

mod cost;
mod progress;
mod rewards;

pub(super) fn battle_finish_checked(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    campaign_entry: bool,
    battle_data: Option<&Value>,
    drop_patterns: Option<&drop_patterns::DropPatterns>,
    decode: &dyn Fn(i64) -> RuleResult<Value>,
) -> RuleResult<Outcome> {
    let Some(pending) = ext_get(state, &["battle", PENDING_BATTLE]) else {
        return Ok(Outcome::rejected());
    };
    if pending["settled"] == 1 {
        return Ok(Outcome::rejected());
    }
    let stage_id = pending["stageId"]
        .as_str()
        .or_internal("开战凭证缺少关卡编号")?;
    let login_time = pending["loginTime"]
        .as_i64()
        .or_internal("开战凭证缺少登录时间")?;
    let mut report = decode(login_time)?;
    let (battle_id, complete_state, kills) = report_fields(&report);
    if battle_id.is_empty()
        || pending["battleId"] != battle_id
        || !(FAIL_STATE..=COMPLETE_STATE).contains(&complete_state)
    {
        return Ok(Outcome::rejected());
    }
    let package = some_or!(package, return Ok(Outcome::rejected()));
    let campaign_kind = check_origin(package, &pending, campaign_entry)?;
    if activity::requires_special_entry(package, stage_id) {
        return Ok(Outcome::rejected());
    }
    let started_at = pending["ts"].as_i64().or_internal("开战凭证缺少开战时间")?;
    let Some(mut activities) =
        activity::Activities::from_pending(package, &pending, stage_id, started_at, now)
    else {
        return Ok(Outcome::rejected());
    };
    let kills = activities.merge_report(stage_id, &mut report, battle_data, kills);
    let mut stage = some_or!(
        activities.resolve_stage(stage_id),
        return Ok(Outcome::rejected())
    );
    // 模拟作战与演习独立。旧凭证没有模拟标记，仍按原有方式结算。
    if pending["sixStarSimulation"].as_bool() == Some(true) {
        if campaign_entry {
            return Ok(Outcome::rejected());
        }
        return finish_simulation(state, package, &pending, stage_id, complete_state);
    }
    if activities
        .restore_retro_stage(stage_id, &mut stage)
        .is_none()
        || stage.is_campaign() != campaign_entry
    {
        return Ok(Outcome::rejected());
    }
    if let Some(outcome) = activities.finish_escort(state, stage_id, complete_state, &report)? {
        return Ok(outcome);
    }

    let campaign_gain = if campaign_entry {
        let Some(gain) =
            resolve_campaign(state, package, now, stage_id, campaign_kind, kills, &report)?
        else {
            return Ok(Outcome::rejected());
        };
        Some(gain)
    } else {
        None
    };
    let is_practice = continuous::flag(&pending, "isPractice");
    if !is_practice {
        activities.configure_trial(&mut stage, complete_state, &report)?;
    }
    Settlement {
        phase: Pending,
        package,
        pending: &pending,
        stage: &stage,
        report: &report,
        stats: report.pointer("/battleData/stats"),
        battle_data,
        started_at,
        now,
        campaign_gain,
        outcome: Outcome {
            complete_state,
            is_practice,
            campaign: campaign_entry,
            kills,
            ..Default::default()
        },
    }
    .consume_pending(state, &activities)?
    .settle(state, activities, stage_id, &battle_id, drop_patterns)
}

fn check_origin(
    package: &Package,
    pending: &Value,
    campaign_entry: bool,
) -> RuleResult<Option<CampaignStageKind>> {
    let campaign_kind = pending["campaignKind"]
        .as_i64()
        .and_then(CampaignStageKind::from_i64);
    let checks_origin = if campaign_entry {
        // 新剿灭凭证来自标准开战并有冻结的剿灭类别；老凭证保留原兼容路径。
        pending["entry"].as_str() == Some("standard") && campaign_kind.is_some()
    } else {
        matches!(pending["entry"].as_str(), Some("quest" | "standard"))
    };
    RuleError::reject_if(
        checks_origin && archive::origin_matches(&pending["replayOrigin"], package) == Some(false),
        "当前内容与开战版本不同，未结算或发奖。请恢复开战时的资源和自定义内容，再提交本场。",
    )?;
    Ok(campaign_kind)
}

fn finish_simulation(
    state: &mut PlayerState,
    package: &Package,
    pending: &Value,
    stage_id: &str,
    complete_state: i64,
) -> RuleResult<Outcome> {
    let selected = six_star_selected_tags(state, pending, stage_id);
    let Some(extra) =
        crate::six_star::simulation_score(state, package, stage_id, complete_state, &selected)?
    else {
        return Ok(Outcome::rejected());
    };
    ext_set(state, &["battle", PENDING_BATTLE, "settled"], json!(1))?;
    Ok(Outcome {
        applied: true,
        changed: true,
        result: 0,
        stage_id: Some(stage_id.to_owned()),
        complete_state,
        six_star_extra: Some(extra),
        ..Default::default()
    })
}

fn resolve_campaign(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    campaign_kind: Option<CampaignStageKind>,
    kills: i64,
    report: &Value,
) -> RuleResult<Option<(CampaignStageKind, CampaignGain)>> {
    let kind = campaign_kind
        .or_else(|| campaign::validate_campaign_stage(state, package, now, stage_id).ok());
    let Some(kind) = kind else {
        return Ok(None);
    };
    let gain = campaign::campaign_gain(package, stage_id, kind, kills)?;
    let invalid_kills = report
        .get("killCnt")
        .is_some_and(|v| v.as_i64().is_none_or(|n| n < 0));
    if invalid_kills || kills > campaign::campaign_max_kills(package, stage_id)? {
        return Ok(None);
    }
    Ok(Some((kind, gain)))
}

struct Pending;

struct Settlement<'a, Phase> {
    phase: Phase,
    package: &'a Package,
    pending: &'a Value,
    stage: &'a StandardBattleStage,
    report: &'a Value,
    stats: Option<&'a Value>,
    battle_data: Option<&'a Value>,
    started_at: i64,
    now: i64,
    campaign_gain: Option<(CampaignStageKind, CampaignGain)>,
    outcome: Outcome,
}

impl<'a> Settlement<'a, cost::Cost> {
    fn settle(
        mut self,
        state: &mut PlayerState,
        activities: activity::Activities<'a>,
        pending_stage_id: &str,
        battle_id: &'a str,
        drop_patterns: Option<&drop_patterns::DropPatterns>,
    ) -> RuleResult<Outcome> {
        if self.outcome.is_practice {
            self.outcome.evidence.hit("演习只处理未通关记录和适用任务");
            self.outcome
                .record_incomplete_stage(state, &self.stage.stage_id, false)?;
            // 演习也计入 CompleteStage 和 CompleteStageAnyType。
            if self.passed() {
                crate::mission::on_battle_finish(
                    state,
                    self.package,
                    self.now,
                    &self.mission_context(),
                )?;
            }
            return Ok(self.outcome);
        }

        let mut activity = activities.battle(
            self.stage,
            self.report,
            battle_id,
            self.outcome.complete_state,
        );
        activity.record_encounters(state, &mut self.outcome)?;
        if self.outcome.complete_state == FAIL_STATE && !self.outcome.campaign {
            self.on_failure(state, &activity)?;
            return Ok(self.outcome);
        }

        let mut rewards = activity.prepare_rewards(self.phase.charged);
        self.calculate_base_gains(state)?;
        activity.before_progress(state, &mut self.outcome, &mut rewards)?;
        let first_pass = self.record_progress(state, &mut activity)?;
        self.grant_base_gains(state)?;
        activity.grant_rewards(
            state,
            &mut self.outcome,
            &mut rewards,
            self.phase.total,
            self.phase.runs,
            first_pass,
            drop_patterns,
        )?;
        if self.outcome.complete_state == COMPLETE_STATE
            && !self.outcome.campaign
            && !self.outcome.is_replay
            && self.phase.single()
            && !continuous::flag(self.report, "giveUp")
            && !continuous::flag(self.report, "interrupt")
        {
            compatibility::sync_completed(
                state,
                self.package,
                self.stage,
                self.pending,
                self.started_at,
                self.now,
                &mut self.outcome,
            )?;
        }

        // 此时剿灭和联锁竞赛的退款已确定，代理指挥+只计实际结算场次。
        let ap_spent = self.phase.total.saturating_sub(self.outcome.ap_fail_return);
        self.outcome.favor_gain = self.favor_gain(ap_spent);
        activity.apply_favor(state, &mut self.outcome, &rewards)?;
        self.grant_campaign(state)?;
        if self.passed() {
            self.grant_paradox(state)?;
        }
        activity.record_ap(state, &mut self.outcome, ap_spent)?;
        self.record_ap_spent(state, ap_spent)?;

        let mission_ctx = self.mission_context();
        if self.passed() {
            self.record_missions(state, &mission_ctx, ap_spent, first_pass)?;
        }
        activity.after_grant(state, &mut self.outcome, &mission_ctx, self.phase.runs)?;
        if self.passed() {
            self.record_equipment_progress(state)?;
        }
        activity.finish(state, pending_stage_id, &self.outcome)?;
        self.outcome.ap_fail_return += self.phase.unused_ap();
        Ok(self.outcome)
    }
}

impl<Phase> Settlement<'_, Phase> {
    fn passed(&self) -> bool {
        rank_passed(self.outcome.complete_state)
    }
}

fn six_star_selected_tags(state: &mut PlayerState, pending: &Value, stage_id: &str) -> Vec<String> {
    if let Some(value) = pending.get("sixStarTags") {
        return value
            .as_array()
            .map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
    }
    state
        .get(&[DUNGEON, "sixStar", "stages", stage_id, "tagSelected"])
        .and_then(|value| value.as_array().cloned())
        .map(|tags| {
            tags.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}
