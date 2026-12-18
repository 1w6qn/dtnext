use dtnext_data::Package;
use dtnext_rules_core::report::report_fields;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_CLASS, ACTIVITY_TABLE};
use dtnext_rules_core::reward::merge_items;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::{
    quest_start, stage_record_at, ApMode, BattleStartOptions, StandardBattleFinishOutcome,
    StandardBattleStartOutcome, COMPLETE_STATE, DUNGEON, PENDING_BATTLE,
};
use crate::ext::{ext_get, ext_get_i64, ext_read, ext_remove, ext_set};
use crate::{GrantedItem, RuleError};

mod limits;
pub(super) use limits::{batch_policy, BatchPolicy};

/// 管理诊断与战斗入口共享同一份连战区间。
pub fn batch_policy_diagnostics(package: &Package) -> Value {
    let policy = batch_policy(package);
    let source = match policy {
        BatchPolicy::Configured { .. } | BatchPolicy::Disabled => "content",
        BatchPolicy::Legacy => "legacyFallback",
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
    let activity_id = (0..map.len())
        .filter_map(|index| map.table(index))
        .find(|entry| entry.str("Key") == Some(zone))
        .and_then(|entry| entry.str("Value"));
    activity_id.is_some_and(|id| activity_open(package, id, now))
}

pub(super) fn eligible_stage(package: &Package, stage_id: &str, now: i64) -> bool {
    let Some(row) = stage_record_at(package, stage_id, now) else {
        return false;
    };
    let zone = row.str("ZoneId").unwrap_or("");
    let kind = package.enum_name("enum__Torappu_StageType", row.i64("StageType").unwrap_or(0));
    row.bool("CanMultipleBattle") == Some(true)
        && row.i64("ApCost").is_some_and(|cost| cost > 0)
        && match kind {
            Some("MAIN" | "DAILY") => true,
            Some("SUB") => zone.starts_with("main_"),
            Some("ACTIVITY") => {
                // 复刻把常用关卡的 ZoneId 指向当期区域，原活动仍用同一关卡 ID。
                stage_id
                    .rsplit_once('_')
                    .is_some_and(|(id, _)| activity_open(package, id, now))
                    || active_activity_zone(package, zone, now)
            }
            _ => false,
        }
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
) -> Result<StandardBattleStartOutcome, RuleError> {
    let count = match mode {
        AutoDeploy::Continuous(count) | AutoDeploy::Multiple(count) => count,
    };
    let rejected = || StandardBattleStartOutcome {
        result: 1,
        ..Default::default()
    };
    let Some(package) = package else {
        return Ok(rejected());
    };
    if !batch_policy(package).bounds().is_some_and(|range| range.contains(&count))
        || !options.is_replay
        || options.is_retro
        || options.assist_friend.is_some()
        || options.use_practice_ticket
        || !eligible_stage(package, stage_id, now)
        || state
            .get_i64(&[DUNGEON, "stages", "tr_06", "state"])
            .unwrap_or(0)
            < 2
        || state.get_i64(&[DUNGEON, "stages", stage_id, "state"]) != Some(COMPLETE_STATE)
        || state.get_i64(&[DUNGEON, "stages", stage_id, "hasBattleReplay"]) != Some(1)
    {
        return Ok(rejected());
    }
    let balance = dtnext_rules_core::item::current_ap(state, Some(package), now);
    let mut draft = state.fork();
    let mut outcome = quest_start(
        &mut draft,
        Some(package),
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
        return Ok(rejected());
    }
    let ap_cost = outcome.ap_charged;
    if ap_cost <= 0
        || count
            .checked_mul(ap_cost)
            .is_none_or(|total| total > balance)
    {
        return Ok(rejected());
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
pub(super) fn outstanding_notices(state: &mut PlayerState) -> Result<Vec<Value>, RuleError> {
    if ext_get_i64(state, &["battle", PENDING_BATTLE, "settled"]) != Some(0) {
        return Ok(Vec::new());
    }
    let path = &["battle", PENDING_BATTLE, "continuous", "notices"];
    let Some(notices) = ext_read::<Vec<Value>>(state, path)? else {
        return Ok(Vec::new());
    };
    ext_remove(state, path)?;
    Ok(notices)
}

pub fn take_previous_session_notices(state: &mut PlayerState) -> Result<Vec<Value>, RuleError> {
    let login = dtnext_rules_core::report::login_time_of(state);
    if ext_get_i64(state, &["battle", PENDING_BATTLE, "loginTime"]).is_some_and(|ts| ts != login) {
        return outstanding_notices(state);
    }
    Ok(Vec::new())
}

fn save(state: &mut PlayerState, run: &Run) -> Result<(), RuleError> {
    let value = serde_json::to_value(run)?;
    ext_set(state, RUN_PATH, value)?;
    Ok(())
}

pub(super) fn flag(report: &Value, key: &str) -> bool {
    report
        .get(key)
        .is_some_and(|flag| flag.as_bool() == Some(true) || flag.as_i64() == Some(1))
}

pub fn submission(
    state: &mut PlayerState,
    data: &str,
    continuing: bool,
) -> Result<Submission, RuleError> {
    let pending = ext_get(state, &["battle", PENDING_BATTLE]).unwrap_or(Value::Null);
    let Some(raw) = pending.get("continuous") else {
        return Ok(if continuing {
            Submission::Rejected
        } else {
            Submission::Standard
        });
    };
    let run: Run = serde_json::from_value(raw.clone())
        .map_err(|error| RuleError::internal(format!("连续代理凭证无效：{error}")))?;
    if !(2..=MAX_ROUNDS).contains(&run.count)
        || !(0..run.count).contains(&run.index)
        || run.ap_cost <= 0
        || run.ap_cost.checked_mul(run.count).is_none()
    {
        return Err(RuleError::internal("连续代理场次或理智凭证无效"));
    }
    let login_time = pending["loginTime"].as_i64().unwrap_or(0);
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
) -> Result<Continued, RuleError> {
    round.run.rewards.record(outcome);
    round.run.notices.append(notices);
    round.run.reply_delta = None;
    let current_id = round.pending["battleId"].as_str().unwrap_or("").to_owned();
    let stage_id = round.pending["stageId"].as_str().unwrap_or("");
    if round.continue_after
        && !outcome.auto_replay_cancelled
        && eligible_stage(package, stage_id, now)
    {
        let mut draft = state.fork();
        let next = quest_start(
            &mut draft,
            Some(package),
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
pub fn remember_delta(state: &mut PlayerState) -> Result<(), RuleError> {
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
