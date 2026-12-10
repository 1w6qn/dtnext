//! 制铳师之夜的咖啡、订单、工坊日志与每日收益。

pub(crate) mod content;
pub(crate) mod economy;
mod objectives;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::activities::shared::sidestory::stage_cleared as passed;
use crate::battle::activity::GrantedBattle;
use crate::battle::squad_inst_ids;
use crate::RuleError;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::grant::grant_rewards_with_chars;
use crate::reset::game_day_key;

use content::{Activity, TYPE};

pub(crate) const EXT: &str = "act42side";
const MAIN_ENTRY: &str = "main_01-10";
const LOCKED: i64 = 0;
const UNLOCKED: i64 = 1;
const ACCEPTED: i64 = 2;
const CAN_SUBMIT: i64 = 3;
const COMPLETE: i64 = 4;
pub(crate) const MEDAL_TEMPLATE: &str = "Act42sideUnlockGunCnt";

pub enum Action<'a> {
    GetDailyRewards,
    GetDailyTrustedItem,
    AcceptTask(&'a str),
    ConfirmTask(&'a str),
}

#[derive(Default)]
pub struct Outcome {
    pub rewards: Vec<Value>,
    pub push: Vec<Value>,
}

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act42side_")
}

fn task_state(state: &mut PlayerState, id: &str, task: &str) -> i64 {
    state
        .get_i64(&["activity", TYPE, id, "taskMap", task, "state"])
        .unwrap_or(LOCKED)
}

fn set_task(state: &mut PlayerState, id: &str, task: &str, value: i64) -> Result<(), RuleError> {
    state.set_i64(&["activity", TYPE, id, "taskMap", task, "state"], value)?;
    Ok(())
}

fn completed_orders(state: &mut PlayerState, id: &str, activity: &Activity) -> usize {
    activity
        .tasks
        .keys()
        .filter(|task| task_state(state, id, task) == COMPLETE)
        .count()
}

fn completed_customers(state: &mut PlayerState, id: &str, activity: &Activity) -> usize {
    activity
        .customers
        .iter()
        .filter(|customer| {
            customer
                .tasks
                .iter()
                .all(|task| task_state(state, id, task) == COMPLETE)
        })
        .count()
}

fn update_unlocks(
    state: &mut PlayerState,
    id: &str,
    activity: &Activity,
) -> Result<Vec<String>, RuleError> {
    let mut unlocked = Vec::new();
    for customer in &activity.customers {
        let mut previous = COMPLETE;
        for task in &customer.tasks {
            let saved = task_state(state, id, task);
            let ready = previous == COMPLETE;
            if !state.contains(&["activity", TYPE, id, "taskMap", task])
                || (ready && saved == LOCKED)
            {
                set_task(state, id, task, if ready { UNLOCKED } else { LOCKED })?;
                if ready {
                    unlocked.push(task.clone());
                }
            }
            previous = saved;
        }
        let path = ["activity", TYPE, id, "gunMap", &customer.gun];
        let available = i64::from(
            customer
                .tasks
                .iter()
                .all(|task| task_state(state, id, task) == COMPLETE),
        );
        let saved = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, saved.max(available))?;
    }
    let done = completed_customers(state, id, activity);
    for (index, file) in activity.files.iter().enumerate() {
        let path = ["activity", TYPE, id, "fileMap", file];
        let saved = state.get_i64(&path).unwrap_or(0);
        let available = i64::from((index + 1).min(activity.customers.len()) <= done);
        if saved == 0 && available != 0 {
            unlocked.push(file.clone());
        }
        state.set_i64(&path, saved.max(available))?;
    }
    Ok(unlocked)
}

fn refresh_entry(
    state: &mut PlayerState,
    id: &str,
    activity: &Activity,
    now: i64,
) -> Result<bool, RuleError> {
    let path = ["activity", TYPE, id, "outerPlayerOpen"];
    let was_open = state.get(&path) == Some(Value::Bool(true));
    let available = was_open || (passed(state, MAIN_ENTRY) && passed(state, &activity.entry));
    let coffee = activity.daily_coffee;
    let has_path = ["activity", TYPE, id, "trustedItem", "has"];
    let got_path = ["activity", TYPE, id, "trustedItem", "got"];
    let coffee_state_path = ["activity", TYPE, id, "trustedItem", "dailyState"];
    let reward_path = ["activity", TYPE, id, "dailyRewardState"];
    let day_path = [EXT, id, "refreshDay"];
    let pending_path = [EXT, id, "pendingCoffee"];
    let tier_path = [EXT, id, "dailyRewardTier"];
    let day = game_day_key(now);
    state.set_value(&path, json!(available))?;
    if !state.contains(&["activity", TYPE, id, "favorList"]) {
        state.set_value(&["activity", TYPE, id, "favorList"], json!(economy::FAVOR))?;
    }
    economy::sync_currency(state, id)?;
    if !available {
        for key in ["taskMap", "gunMap", "fileMap"] {
            let map = ["activity", TYPE, id, key];
            if !state.contains(&map) {
                state.set_value(&map, json!({}))?;
            }
        }
        for path in [
            has_path.as_slice(),
            &got_path,
            &coffee_state_path,
            &reward_path,
        ] {
            if state.get_i64(path).is_none() {
                state.set_i64(path, 0)?;
            }
        }
        return Ok(false);
    }
    update_unlocks(state, id, activity)?;
    if !was_open {
        state.set_i64(&has_path, coffee)?;
        state.set_i64(&got_path, coffee)?;
        state.set_i64(&coffee_state_path, 0)?;
        state.set_i64(&reward_path, 1)?;
        ext_set_i64(state, &day_path, day)?;
        ext_set_i64(state, &tier_path, 0)?;
        return Ok(true);
    }
    let previous = ext_get_i64(state, &day_path);
    if previous.is_some_and(|previous| day <= previous) {
        return Ok(false);
    }
    let room = activity
        .coffee_limit
        .saturating_sub(state.get_i64(&has_path).unwrap_or(0))
        .max(0);
    let still_taking_orders = activity
        .tasks
        .keys()
        .any(|task| task_state(state, id, task) < ACCEPTED);
    let pending = if let Some(previous) = previous {
        let waiting = ext_get_i64(state, &pending_path).unwrap_or(0);
        let brewed = if still_taking_orders {
            coffee.saturating_mul(day - previous)
        } else {
            0
        };
        state.set_i64(&reward_path, 1)?;
        waiting.saturating_add(brewed).min(room)
    } else if state.get_i64(&coffee_state_path).unwrap_or(0) > 0 && still_taking_orders {
        // 官服导入只有领咖啡的可用标记，当前批次按当期单日量恢复。
        coffee.min(room)
    } else {
        0
    };
    ext_set_i64(state, &pending_path, pending)?;
    state.set_i64(&coffee_state_path, i64::from(pending > 0))?;
    let done = completed_orders(state, id, activity);
    let tier = activity
        .daily_rewards
        .iter()
        .rposition(|(target, _)| *target <= done)
        .unwrap_or(0);
    ext_set_i64(state, &tier_path, tier as i64)?;
    ext_set_i64(state, &day_path, day)?;
    Ok(false)
}

fn collect_coffee(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let pending_path = [EXT, id, "pendingCoffee"];
    let pending = ext_get_i64(state, &pending_path).unwrap_or(0);
    if pending > 0 {
        for field in ["has", "got"] {
            let path = ["activity", TYPE, id, "trustedItem", field];
            let previous = state.get_i64(&path).unwrap_or(0);
            state.set_i64(&path, previous.saturating_add(pending))?;
        }
        state.set_i64(&["activity", TYPE, id, "trustedItem", "dailyState"], 0)?;
        ext_set_i64(state, &pending_path, 0)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if let Some(id) = content::edition_at(package, now, true) {
        let activity = content::load(package, id)?;
        refresh_entry(state, id, &activity, now)?;
        crate::mission::refresh_gunsmith_missions(state, package, now)?;
    }
    Ok(())
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    !stage_belongs(stage)
        || (passed(state, MAIN_ENTRY)
            && (!economy::retro_stage(package, stage, now)
                || state
                    .get(&["retro", "block", economy::RETRO, "open"])
                    .is_some_and(|open| open == true || open == 1)))
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    action: Action<'_>,
) -> Result<Outcome, RuleError> {
    let activity = content::load(package, id)?;
    if !(activity.schedule.start..=activity.schedule.reward_end).contains(&now) {
        return Err(RuleError::bad_request("制铳师之夜当前未开放"));
    }
    refresh_entry(state, id, &activity, now)?;
    if state.get(&["activity", TYPE, id, "outerPlayerOpen"]) != Some(Value::Bool(true)) {
        return Err(RuleError::bad_request("请先通关 MT-1"));
    }
    let mut outcome = Outcome::default();
    match action {
        Action::GetDailyTrustedItem => collect_coffee(state, id)?,
        Action::GetDailyRewards => {
            let path = ["activity", TYPE, id, "dailyRewardState"];
            if state.get_i64(&path) == Some(1) {
                let tier = ext_get_i64(state, &[EXT, id, "dailyRewardTier"]).unwrap_or(0);
                let (_, reward) = usize::try_from(tier)
                    .ok()
                    .and_then(|i| activity.daily_rewards.get(i))
                    .ok_or_else(|| RuleError::internal("工坊赠品档位无效"))?;
                outcome.rewards =
                    grant_rewards_with_chars(state, package, now, std::slice::from_ref(reward))?
                        .reward_items;
                state.set_i64(&path, 0)?;
            }
        }
        Action::AcceptTask(task) => {
            let definition = activity
                .tasks
                .get(task)
                .ok_or_else(|| RuleError::bad_request("未知的工坊订单"))?;
            let status = task_state(state, id, task);
            if status == LOCKED
                || definition
                    .previous
                    .as_deref()
                    .is_some_and(|previous| task_state(state, id, previous) != COMPLETE)
            {
                return Err(RuleError::bad_request("请先领取上一笔订单的报酬"));
            }
            if status == UNLOCKED {
                collect_coffee(state, id)?;
                let path = ["activity", TYPE, id, "trustedItem", "has"];
                let has = state.get_i64(&path).unwrap_or(0);
                if has <= 0 {
                    return Err(RuleError::bad_request("特浓咖啡不足"));
                }
                state.set_i64(&path, has - 1)?;
                set_task(state, id, task, ACCEPTED)?;
            }
        }
        Action::ConfirmTask(task) => {
            let definition = activity
                .tasks
                .get(task)
                .ok_or_else(|| RuleError::bad_request("未知的工坊订单"))?;
            match task_state(state, id, task) {
                COMPLETE => {}
                CAN_SUBMIT => {
                    outcome.rewards =
                        grant_rewards_with_chars(state, package, now, &definition.rewards)?
                            .reward_items;
                    set_task(state, id, task, COMPLETE)?;
                    let unlocked = update_unlocks(state, id, &activity)?;
                    if !unlocked.is_empty() {
                        outcome.push.push(json!({"path": "act42sideUnlock", "payload": {"actId": id, "unlockList": unlocked}}));
                    }
                    crate::medal_progress::settle_gunsmith_medals(state, package, now)?;
                }
                _ => return Err(RuleError::bad_request("工坊订单目标尚未完成")),
            }
        }
    }
    Ok(outcome)
}

pub(crate) fn freeze_orders(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> Result<Value, RuleError> {
    let Some(id) = content::edition_at(package, now, false) else {
        return Ok(json!({"rewardActivityId": content::edition_at(package, now, true)}));
    };
    let activity = content::load(package, id)?;
    let tasks = activity
        .tasks
        .iter()
        .filter_map(|(task, config)| {
            (config.stage == stage && task_state(state, id, task) == ACCEPTED).then_some(task)
        })
        .collect::<Vec<_>>();
    Ok(json!({"activityId": id, "tasks": tasks}))
}

pub(crate) struct Battle<'a> {
    edition: Option<&'a str>,
    reward_edition: Option<&'a str>,
    orders: Option<&'a Value>,
}

impl<'a> Battle<'a> {
    pub(crate) fn from_pending(
        package: &Package,
        stage: &str,
        started_at: i64,
        pending: &'a Value,
    ) -> Option<Self> {
        if !stage_belongs(stage) {
            return None;
        }
        let orders = pending.get(EXT);
        let (edition, reward_edition) = if let Some(row) = orders {
            let id = row["activityId"].as_str();
            (id, id.or_else(|| row["rewardActivityId"].as_str()))
        } else {
            // 已有的无订单凭证只记录开战时间。
            let id = content::edition_at(package, started_at, false);
            (id, id.or_else(|| content::edition_at(package, started_at, true)))
        };
        Some(Self {
            edition,
            reward_edition,
            orders,
        })
    }

    pub(crate) fn after_grant(
        &self,
        state: &mut PlayerState,
        package: &Package,
        battle: &GrantedBattle<'_>,
        push: &mut Vec<Value>,
    ) -> Result<(), RuleError> {
        if let Some(id) = self.reward_edition {
            if content::edition_at(package, battle.now, true) == Some(id) {
                self.update_orders(state, package, battle, id, push)?;
            }
        }
        if let Some(id) = self.edition {
            crate::mission::record_gunsmith_battle(state, package, id, battle.stage, battle.rank)?;
        }
        Ok(())
    }

    fn update_orders(
        &self,
        state: &mut PlayerState,
        package: &Package,
        battle: &GrantedBattle<'_>,
        id: &str,
        push: &mut Vec<Value>,
    ) -> Result<(), RuleError> {
        if battle.rank < 2 {
            return Ok(());
        }
        let activity = content::load(package, id)?;
        if battle.stage == activity.entry && refresh_entry(state, id, &activity, battle.now)? {
            push.push(json!({"path": "act42sideOuterOpen", "payload": {"actId": id}}));
        }
        if battle.rank != crate::battle::COMPLETE_STATE {
            return Ok(());
        }
        let Some(tasks) = self.orders
            .and_then(|row| row["tasks"].as_array())
            .filter(|tasks| !tasks.is_empty())
        else {
            return Ok(());
        };
        let own_chars = squad_inst_ids(battle.squad)
            .into_iter()
            .filter_map(|inst| state.get_str(&["troop", "chars", &inst.to_string(), "charId"]))
            .collect::<Vec<_>>();
        for task in tasks.iter().filter_map(Value::as_str) {
            if activity
                .tasks
                .get(task)
                .is_some_and(|config| config.stage == battle.stage)
                && task_state(state, id, task) == ACCEPTED
                && objectives::matches(package, task, battle.stats, &own_chars)
            {
                set_task(state, id, task, CAN_SUBMIT)?;
                push.push(
                    json!({"path": "act42sideTaskComplete", "payload": {"actId": id, "taskId": task}}),
                );
            }
        }
        Ok(())
    }
}

pub(crate) fn medal_progress(state: &mut PlayerState, package: &Package, now: i64) -> Option<i64> {
    let id = content::edition_at(package, now, true)?;
    let activity = content::load(package, id).ok()?;
    Some(completed_customers(state, id, &activity) as i64)
}
