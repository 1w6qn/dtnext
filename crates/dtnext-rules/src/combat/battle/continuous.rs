use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{stage_cleared, stage_state};
use dtnext_rules_core::report::report_fields;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_CLASS, ACTIVITY_TABLE};
use dtnext_rules_core::reward::merge_items;
use serde::{Deserialize, Serialize};
use super::{
    quest_start, stage_record_at, ApMode, BattleStartOptions, StandardBattleFinishOutcome,
    StandardBattleStartOutcome, COMPLETE_STATE, DUNGEON, PENDING_BATTLE,
};
use crate::ext::{ext_get, ext_get_i64, ext_read, ext_remove, ext_set};

mod limits {
    //! 从同一内容包导出的连战次数规则；仅用于新开局，不改变已冻结的轮次。
    use dtnext_rules_core::some_or;
    use std::ops::RangeInclusive;

    use dtnext_data::{Kind, Package};
    use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};

    use super::MAX_ROUNDS;

    const OPEN: &str = "MultipleActionOpen";
    const MIN: &str = "DefaultMinMultipleBattleTimes";
    const MAX: &str = "DefaultMaxMultipleBattleTimes";
    const MIN_BATCH: i64 = 2;

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(crate) enum BatchPolicy {
        Configured { min: i64, max: i64 },
        Disabled,
        Invalid,
    }

    impl BatchPolicy {
        pub(crate) fn bounds(self) -> Option<RangeInclusive<i64>> {
            match self {
                Self::Configured { min, max } => Some(min..=max),
                Self::Disabled | Self::Invalid => None,
            }
        }
    }

    pub(crate) fn batch_policy(package: &Package) -> BatchPolicy {
        *package.cached_projection(|| {
            let schema = some_or!(package.schema.class(GAME_DATA_CLASS), return BatchPolicy::Invalid);
            let row = some_or!(package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS), return BatchPolicy::Invalid);
            if !schema.field(OPEN).is_some_and(|field| field.kind == Kind::Bool) {
                return BatchPolicy::Invalid;
            }
            // FlatBuffers bool defaults to false when the authored slot is omitted.
            if row.bool(OPEN) != Some(true) {
                return BatchPolicy::Disabled;
            }
            if ![MIN, MAX].into_iter().all(|name| schema.field(name)
                .is_some_and(|field| matches!(field.kind, Kind::Int(_))))
            {
                return BatchPolicy::Invalid;
            }
            let (Some(min), Some(max)) = (row.i64(MIN), row.i64(MAX)) else {
                return BatchPolicy::Invalid;
            };
            if min < 1 || max < min {
                return BatchPolicy::Invalid;
            }
            // 内容范围含 1（单场）；单场入口独立，且不消耗连战预算。
            let min = min.max(MIN_BATCH);
            let max = max.min(MAX_ROUNDS);
            if min > max {
                return BatchPolicy::Disabled;
            }
            BatchPolicy::Configured { min, max }
        })
    }
}
pub(super) use limits::{batch_policy, BatchPolicy};

pub fn batch_policy_diagnostics(package: &Package) -> Value {
    let policy = batch_policy(package);
    let source = match policy {
        BatchPolicy::Configured { .. } | BatchPolicy::Disabled => "content",
        BatchPolicy::Invalid => "invalid",
    };
    let bounds = policy.bounds().map(|range| json!({
        "min": *range.start(), "max": *range.end(),
    }));
    json!({ "source": source, "bounds": bounds })
}

const RUN_PATH: &[&str] = &["battle", PENDING_BATTLE, "continuous"];
// 协议与服务器工作量的绝对上限，内容可以收窄，不能放宽。
pub const MAX_ROUNDS: i64 = 10;

#[derive(Clone, Copy)]
pub enum AutoDeploy {
    Continuous(i64),
    Multiple(i64),
}

#[derive(Default, Serialize, Deserialize)]
struct Rewards {
    ordinary: Vec<GrantedItem>,
    first: Vec<GrantedItem>,
    unusual: Vec<GrantedItem>,
    additional: Vec<GrantedItem>,
    furniture: Vec<GrantedItem>,
    unlocked: Vec<String>,
    exp_scale: f64,
    gold_scale: f64,
    ap_fail_return: i64,
    item_return: Option<GrantedItem>,
}

impl Rewards {
    fn record(&mut self, outcome: &StandardBattleFinishOutcome) {
        merge_items(&mut self.ordinary, outcome.rewards.clone());
        merge_items(&mut self.first, outcome.first_rewards.clone());
        merge_items(&mut self.unusual, outcome.unusual_rewards.clone());
        merge_items(&mut self.additional, outcome.additional_rewards.clone());
        merge_items(&mut self.furniture, outcome.furniture_rewards.clone());
        for stage in &outcome.unlock_stages {
            if !self.unlocked.contains(stage) {
                self.unlocked.push(stage.clone());
            }
        }
        if outcome.complete_state >= 2 {
            self.exp_scale = outcome.exp_scale;
            self.gold_scale = outcome.gold_scale;
        }
    }

    fn write_receipt(self, outcome: &mut StandardBattleFinishOutcome) {
        outcome.rewards = self.ordinary;
        outcome.first_rewards = self.first;
        outcome.unusual_rewards = self.unusual;
        outcome.additional_rewards = self.additional;
        outcome.furniture_rewards = self.furniture;
        outcome.unlock_stages = self.unlocked;
        outcome.exp_scale = self.exp_scale;
        outcome.gold_scale = self.gold_scale;
        outcome.ap_fail_return = self.ap_fail_return;
        outcome.item_return = self.item_return;
    }
}

#[derive(Serialize, Deserialize)]
struct Run {
    count: i64,
    index: i64,
    ap_cost: i64,
    rewards: Rewards,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    notices: Vec<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous: Option<Continued>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_delta: Option<String>,
}

impl Run {
    fn remaining_ap(&self) -> i64 {
        (self.count - self.index - 1) * self.ap_cost
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Continued {
    /// 已成功代扣下一场开战费用的上一场 ID。
    previous_id: String,
    pub battle_id: String,
    pub ap_fail_return: i64,
}

pub struct Round {
    run: Run,
    pending: Value,
    continue_after: bool,
}

pub enum Submission {
    Standard,
    Current(Round),
    RetryContinue(Continued, Option<String>),
    RetryFinish(Box<StandardBattleFinishOutcome>, Option<String>),
    Rejected,
}

fn activity_open(package: &Package, id: &str, now: i64) -> bool {
    package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
        .is_some_and(|row| {
            row.i64("StartTime").is_some_and(|start| start <= now)
                && row.i64("EndTime").is_some_and(|end| now <= end)
        })
}

fn active_activity_zone(package: &Package, zone: &str, now: i64) -> bool {
    let Some(map) = package
        .root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.list("ZoneToActivity"))
    else {
        return false;
    };
    let activity_id = map.records()
        .find(|entry| entry.str("Key") == Some(zone))
        .and_then(|entry| entry.str("Value"));
    activity_id.is_some_and(|id| activity_open(package, id, now))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BatchStage {
    Standard,
    ArchivedMainline,
}

fn mainline_sub_stage(package: &Package, stage_id: &str, zone: &str, now: i64) -> Option<BatchStage> {
    let row = package.record("zone_table", "Zones", zone)?;
    let zone_type = |value| package.enum_name("enum__Torappu_ZoneType", value);
    match zone_type(row.i64("Type")?)? {
        "MAINLINE" => Some(BatchStage::Standard),
        "MAINLINE_ACTIVITY" if active_activity_zone(package, zone, now) => Some(BatchStage::Standard),
        "MAINLINE_RETRO" => {
            let original = row.nonempty_str("BindMainlineZoneId")?;
            let chapter = package.record("zone_table", "Zones", original)?;
            let source_stage = package.record(
                dtnext_rules_core::stage::STAGE_TABLE,
                dtnext_rules_core::stage::STAGES_CONTAINER,
                stage_id,
            )?;
            // Verify both directions; an ordinary side-story archive is not a mainline stage.
            (zone_type(chapter.i64("Type")?) == Some("MAINLINE_ACTIVITY")
                && chapter.nonempty_str("BindMainlineRetroZoneId") == Some(zone)
                && source_stage.nonempty_str("ZoneId") == Some(original))
                .then_some(BatchStage::ArchivedMainline)
        }
        _ => None,
    }
}

fn batch_stage(package: &Package, stage_id: &str, now: i64) -> Option<BatchStage> {
    let row = stage_record_at(package, stage_id, now)?;
    if row.bool("CanMultipleBattle") != Some(true)
        || row.bool("CanBattleReplay") != Some(true)
        || row.bool("IsStoryOnly") == Some(true)
        || !row.i64("ApCost").is_some_and(|cost| cost > 0)
    {
        return None;
    }
    let zone = row.str("ZoneId").unwrap_or("");
    match package.enum_name("enum__Torappu_StageType", row.i64_or_zero("StageType"))? {
        "MAIN" | "DAILY" => Some(BatchStage::Standard),
        "SUB" => mainline_sub_stage(package, stage_id, zone, now),
        "ACTIVITY" => {
            // Reissued stages retain their IDs but use the current activity's zone.
            (stage_id.rsplit_once('_').is_some_and(|(id, _)| activity_open(package, id, now))
                || active_activity_zone(package, zone, now))
                .then_some(BatchStage::Standard)
        }
        _ => None,
    }
}

pub(super) fn eligible_stage(package: &Package, stage_id: &str, now: i64) -> bool {
    batch_stage(package, stage_id, now).is_some()
}

#[allow(clippy::too_many_arguments)]
pub fn start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
    mode: AutoDeploy,
) -> RuleResult<StandardBattleStartOutcome> {
    let count = match mode {
        AutoDeploy::Continuous(count) | AutoDeploy::Multiple(count) => count,
    };
    let package = some_or!(package, return Ok(StandardBattleStartOutcome::rejected()));
    let eligible = some_or!(batch_stage(package, stage_id, now),
        return Ok(StandardBattleStartOutcome::rejected()));
    if !batch_policy(package).bounds().is_some_and(|range| range.contains(&count))
        || !options.is_replay
        || (options.is_retro && eligible != BatchStage::ArchivedMainline)
        || options.assist_friend.is_some()
        || options.use_practice_ticket
        || !stage_cleared(state, "tr_06")
        || stage_state(state, stage_id) != COMPLETE_STATE
        || state.get_i64(&[DUNGEON, "stages", stage_id, "hasBattleReplay"]) != Some(1)
    {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    let balance = dtnext_rules_core::item::current_ap(state, Some(package), now);
    let mut draft = state.fork();
    let mut outcome = quest_start(
        &mut draft,
        package,
        now,
        stage_id,
        options,
        squad,
        battle_id,
        match mode {
            AutoDeploy::Continuous(_) => ApMode::Sequential,
            AutoDeploy::Multiple(_) => ApMode::Multiple,
        },
    )?;
    if outcome.result != 0 || outcome.obsidian_entry.is_some() {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    let ap_cost = outcome.ap_charged;
    if ap_cost <= 0
        || count
            .checked_mul(ap_cost)
            .is_none_or(|total| total > balance)
    {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    if matches!(mode, AutoDeploy::Multiple(_)) {
        ext_set(&mut draft, &["battle", PENDING_BATTLE, "multipleTimes"], json!(count))?;
        outcome.ap_fail_return += (count - 1) * ap_cost;
        *state = draft;
        return Ok(outcome);
    }
    let run = Run {
        count,
        index: 0,
        ap_cost,
        rewards: Rewards::default(),
        notices: Vec::new(),
        previous: None,
        reply_delta: None,
    };
    save(&mut draft, &run)?;
    outcome.ap_fail_return += run.remaining_ap();
    *state = draft;
    Ok(outcome)
}

/// 新会话或其他战斗替换凭证时，已结算场次的通知仍属于玩家。
/// 正常续战已把旧凭证标为 settled，由 advance 携带通知进入下一轮。
pub(super) fn outstanding_notices(state: &mut PlayerState) -> RuleResult<Vec<Value>> {
    if ext_get_i64(state, &["battle", PENDING_BATTLE, "settled"]) != Some(0) {
        return Ok(Vec::new());
    }
    let path = &["battle", PENDING_BATTLE, "continuous", "notices"];
    let notices = some_or!(ext_read::<Vec<Value>>(state, path)?, return Ok(Vec::new()));
    ext_remove(state, path)?;
    Ok(notices)
}

pub fn take_previous_session_notices(state: &mut PlayerState) -> RuleResult<Vec<Value>> {
    let login = dtnext_rules_core::report::login_time_of(state);
    if ext_get_i64(state, &["battle", PENDING_BATTLE, "loginTime"]).is_some_and(|ts| ts != login) {
        return outstanding_notices(state);
    }
    Ok(Vec::new())
}

fn save(state: &mut PlayerState, run: &Run) -> RuleResult {
    let value = serde_json::to_value(run)?;
    ext_set(state, RUN_PATH, value)?;
    Ok(())
}

pub(super) fn flag(report: &Value, key: &str) -> bool {
    report
        .get(key)
        .is_some_and(|flag| flag.as_bool() == Some(true) || flag.as_i64() == Some(1))
}

pub fn submission(state: &mut PlayerState, data: &str, continuing: bool) -> RuleResult<Submission> {
    let pending = ext_get(state, &["battle", PENDING_BATTLE]).unwrap_or(Value::Null);
    let Some(raw) = pending.get("continuous") else {
        return Ok(if continuing {
            Submission::Rejected
        } else {
            Submission::Standard
        });
    };
    let run = Run::deserialize(raw)
        .map_err(|error| RuleError::internal(format!("连续代理凭证无效：{error}")))?;
    if !(2..=MAX_ROUNDS).contains(&run.count)
        || !(0..run.count).contains(&run.index)
        || run.ap_cost <= 0
        || run.ap_cost.checked_mul(run.count).is_none()
    {
        return Err(RuleError::internal("连续代理场次或理智凭证无效"));
    }
    let login_time = pending["loginTime"].i64_or_zero();
    let report = dtnext_rules_core::report::decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据解密失败：载荷格式非法"))?;
    let (id, complete_state, _) = report_fields(&report);
    let index = report["currentIndex"].as_i64();
    if id.is_empty() || !(1..=COMPLETE_STATE).contains(&complete_state) {
        return Ok(Submission::Rejected);
    }
    let settled = pending["settled"].as_i64() == Some(1);
    if continuing && !settled && index == Some(run.index - 1) {
        if let Some(receipt) = run
            .previous
            .as_ref()
            .filter(|receipt| receipt.previous_id == id)
        {
            return Ok(Submission::RetryContinue(receipt.clone(), run.reply_delta));
        }
    }
    if pending["battleId"].as_str() != Some(id.as_str()) || index != Some(run.index) {
        return Ok(Submission::Rejected);
    }
    if settled {
        let mut outcome = StandardBattleFinishOutcome::default();
        run.rewards.write_receipt(&mut outcome);
        return Ok(if continuing {
            Submission::RetryContinue(
                Continued {
                    previous_id: id,
                    battle_id: String::new(),
                    ap_fail_return: outcome.ap_fail_return,
                },
                run.reply_delta,
            )
        } else {
            Submission::RetryFinish(Box::new(outcome), run.reply_delta)
        });
    }
    let continue_after = continuing
        && run.index + 1 < run.count
        && complete_state >= 2
        && !flag(&report, "giveUp")
        && !flag(&report, "interrupt");
    Ok(Submission::Current(Round {
        run,
        pending,
        continue_after,
    }))
}

/// 每场只走一次标准战斗结算。历史奖励仅用于终局响应汇总。
pub fn advance(
    mut round: Round,
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    outcome: &mut StandardBattleFinishOutcome,
    next_battle_id: &str,
    notices: &mut Vec<Value>,
) -> RuleResult<Continued> {
    round.run.rewards.record(outcome);
    round.run.notices.append(notices);
    round.run.reply_delta = None;
    let current_id = round.pending["battleId"].str_or_empty().to_owned();
    let stage_id = round.pending["stageId"].str_or_empty();
    if round.continue_after
        && !outcome.auto_replay_cancelled
        && eligible_stage(package, stage_id, now)
    {
        let mut draft = state.fork();
        let next = quest_start(
            &mut draft,
            package,
            now,
            stage_id,
            &BattleStartOptions {
                is_replay: true,
                ..Default::default()
            },
            &round.pending["squad"],
            next_battle_id,
            ApMode::Sequential,
        )?;
        if next.result == 0 && next.ap_charged == round.run.ap_cost && next.obsidian_entry.is_none()
        {
            round.run.index += 1;
            let reply = Continued {
                previous_id: current_id,
                battle_id: next.battle_id,
                ap_fail_return: next.ap_fail_return + round.run.remaining_ap(),
            };
            round.run.previous = Some(reply.clone());
            ext_set(
                &mut draft,
                &["battle", PENDING_BATTLE, "entry"],
                json!("quest"),
            )?;
            if let Some(tags) = round.pending.get("sixStarTags") {
                ext_set(
                    &mut draft,
                    &["battle", PENDING_BATTLE, "sixStarTags"],
                    tags.clone(),
                )?;
            }
            save(&mut draft, &round.run)?;
            *state = draft;
            return Ok(reply);
        }
    }
    let unplayed = round.run.remaining_ap();
    round.run.rewards.ap_fail_return = outcome.ap_fail_return + unplayed;
    round.run.rewards.item_return = outcome.item_return.clone();
    round.run.previous = None;
    // 续战提前中止时只返回续战回执，改由账号同步投递。结算重试不携带历史提示。
    if !next_battle_id.is_empty() {
        crate::system_push::enqueue_messages(state, std::mem::take(&mut round.run.notices))?;
    } else {
        *notices = std::mem::take(&mut round.run.notices);
    }
    save(state, &round.run)?;
    round.run.rewards.write_receipt(outcome);
    Ok(Continued {
        previous_id: current_id,
        battle_id: String::new(),
        ap_fail_return: outcome.ap_fail_return,
    })
}

/// 缓存已提交回包的客户端增量，网络重试无需再次扣费、结算或构造下一场。
pub fn remember_delta(state: &mut PlayerState) -> RuleResult {
    if let Some(delta) = state.fork().take_delta_json() {
        ext_set(
            state,
            &["battle", PENDING_BATTLE, "continuous", "reply_delta"],
            Value::String(delta),
        )?;
    }
    Ok(())
}

pub(super) use dtnext_rules_core::item::debit_ap;
