//! 制铳师之夜的咖啡、订单、工坊日志与每日收益。

pub(crate) mod content;
pub(crate) mod economy;
mod objectives;

use crate::PlayerEdit;
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use dtnext_rules_core::activity::main_entry_cleared;
use dtnext_rules_core::prelude::*;
use crate::activities::shared::side_story::{ActivityEntry, stage_cleared as passed};
use crate::activities::shared::battle::GrantedBattle;
use dtnext_rules_core::squad::squad_inst_ids;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::grant::grant_rewards_with_chars;
use crate::reset::game_day_key;
use content::{Activity, TYPE};

pub(crate) const EXT: &str = "act42side";
const LOCKED: i64 = 0;
const UNLOCKED: i64 = 1;
const ACCEPTED: i64 = 2;
const CAN_SUBMIT: i64 = 3;
const COMPLETE: i64 = 4;

pub struct GetDailyRewards {
    pub activity_id: String,
}

pub struct DailyRewards {
    pub rewards: Vec<Value>,
}

pub struct GetDailyTrustedItem {
    pub activity_id: String,
}

pub struct TrustedItem {
    pub activity_id: String,
}

pub struct AcceptTask {
    pub activity_id: String,
    pub task_id: String,
}

pub struct ConfirmTask {
    pub activity_id: String,
    pub task_id: String,
}

#[derive(Default)]
pub struct TaskRewards {
    pub rewards: Vec<Value>,
    pub push_message: Option<Vec<Value>>,
}

pub use economy::stage_belongs;

fn task_state(state: &mut PlayerState, id: &str, task: &str) -> i64 {
    state
        .get_i64(&["activity", TYPE, id, "taskMap", task, "state"])
        .unwrap_or(LOCKED)
}

fn set_task(state: &mut PlayerState, id: &str, task: &str, value: i64) -> RuleResult {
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

fn update_unlocks(state: &mut PlayerState, id: &str, activity: &Activity) -> RuleResult<Vec<String>> {
    let mut unlocked = Vec::new();
    let mut done = 0;
    for customer in &activity.customers {
        let mut complete = true;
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
            complete &= saved == COMPLETE;
            previous = saved;
        }
        let path = ["activity", TYPE, id, "gunMap", &customer.gun];
        done += usize::from(complete);
        let saved = state.get_i64_or_zero(&path);
        state.set_i64(&path, saved.max(i64::from(complete)))?;
    }
    for (index, file) in activity.files.iter().enumerate() {
        let path = ["activity", TYPE, id, "fileMap", file];
        let saved = state.get_i64_or_zero(&path);
        let available = i64::from((index + 1).min(activity.customers.len()) <= done);
        if saved == 0 && available != 0 {
            unlocked.push(file.clone());
        }
        state.set_i64(&path, saved.max(available))?;
    }
    Ok(unlocked)
}

fn refresh_entry(state: &mut PlayerState, id: &str, activity: &Activity, now: i64) -> RuleResult<ActivityEntry> {
    let path = ["activity", TYPE, id, "outerPlayerOpen"];
    let previous = state.object_row(&path).and_then(|row| row.as_bool());
    let entry = ActivityEntry::resolve(previous, || main_entry_cleared(state) && passed(state, &activity.entry));
    let coffee = activity.daily_coffee;
    let has_path = ["activity", TYPE, id, "trustedItem", "has"];
    let got_path = ["activity", TYPE, id, "trustedItem", "got"];
    let coffee_state_path = ["activity", TYPE, id, "trustedItem", "dailyState"];
    let reward_path = ["activity", TYPE, id, "dailyRewardState"];
    let day_path = [EXT, id, "refreshDay"];
    let pending_path = [EXT, id, "pendingCoffee"];
    let tier_path = [EXT, id, "dailyRewardTier"];
    let day = game_day_key(now);
    state.set_value(&path, json!(entry.open))?;
    state.set_if_missing(&["activity", TYPE, id, "favorList"], || json!(economy::FAVOR))?;
    economy::sync_currency(state, id)?;
    if !entry.open {
        for key in ["taskMap", "gunMap", "fileMap"] {
            let map = ["activity", TYPE, id, key];
            state.set_if_missing(&map, || json!({}))?;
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
        return Ok(entry);
    }
    update_unlocks(state, id, activity)?;
    if entry.newly_opened() {
        state.set_i64(&has_path, coffee)?;
        state.set_i64(&got_path, coffee)?;
        state.set_i64(&coffee_state_path, 0)?;
        state.set_i64(&reward_path, 1)?;
        ext_set_i64(state, &day_path, day)?;
        ext_set_i64(state, &tier_path, 0)?;
        return Ok(entry);
    }
    let previous = ext_get_i64(state, &day_path);
    if previous.is_some_and(|previous| day <= previous) {
        return Ok(entry);
    }
    let room = activity
        .coffee_limit
        .saturating_sub(state.get_i64_or_zero(&has_path))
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
    } else if state.get_i64_or_zero(&coffee_state_path) > 0 && still_taking_orders {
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
    Ok(entry)
}

fn collect_coffee(state: &mut PlayerState, id: &str) -> RuleResult {
    let pending_path = [EXT, id, "pendingCoffee"];
    let pending = ext_get_i64(state, &pending_path).unwrap_or(0);
    if pending > 0 {
        for field in ["has", "got"] {
            let path = ["activity", TYPE, id, "trustedItem", field];
            let previous = state.get_i64_or_zero(&path);
            state.set_i64(&path, previous.saturating_add(pending))?;
        }
        state.set_i64(&["activity", TYPE, id, "trustedItem", "dailyState"], 0)?;
        ext_set_i64(state, &pending_path, 0)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if let Some(id) = content::edition_at(package, now, true) {
        let activity = content::load(package, id)?;
        refresh_entry(state, id, &activity, now)?;
        crate::activities::missions::refresh_gunsmith_missions(state, package, now)?;
    }
    Ok(())
}

fn open_workshop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> RuleResult<Activity> {
    let activity = content::load(package, id)?;
    RuleError::reject_if(!(activity.schedule.start..=activity.schedule.reward_end).contains(&now), "制铳师之夜当前未开放")?;
    if !refresh_entry(state, id, &activity, now)?.open {
        return Err(RuleError::bad_request("请先通关 MT-1"));
    }
    Ok(activity)
}

pub fn get_daily_trusted_item(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: GetDailyTrustedItem,
) -> RuleResult<TrustedItem> {
    open_workshop(player.state, package, now, &command.activity_id)?;
    collect_coffee(player.state, &command.activity_id)?;
    Ok(TrustedItem { activity_id: command.activity_id })
}

pub fn get_daily_rewards(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: GetDailyRewards,
) -> RuleResult<DailyRewards> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let activity = open_workshop(state, package, now, id)?;
    let path = ["activity", TYPE, id, "dailyRewardState"];
    if state.get_i64(&path) != Some(1) {
        return Ok(DailyRewards { rewards: Vec::new() });
    }
    let tier = ext_get_i64(state, &[EXT, id, "dailyRewardTier"]).unwrap_or(0);
    let (_, reward) = usize::try_from(tier)
        .ok().and_then(|i| activity.daily_rewards.get(i)).or_internal("工坊赠品档位无效")?;
    let rewards = grant_rewards_with_chars(state, package, now, std::slice::from_ref(reward))?
        .reward_items;
    crate::reward_claim::mark(state, &path, 0, "领取当日工坊赠品")?;
    Ok(DailyRewards { rewards })
}

pub fn accept_task(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: AcceptTask,
) -> RuleResult {
    let state = player.state;
    let id = command.activity_id.as_str();
    let task = command.task_id.as_str();
    let activity = open_workshop(state, package, now, id)?;
    let definition = activity
        .tasks
        .get(task).or_bad_request("未知的工坊订单")?;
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
        let has = state.get_i64_or_zero(&path);
        RuleError::reject_if(has <= 0, "特浓咖啡不足")?;
        state.set_i64(&path, has - 1)?;
        set_task(state, id, task, ACCEPTED)?;
    }
    Ok(())
}

pub fn confirm_task(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ConfirmTask,
) -> RuleResult<TaskRewards> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let task = command.task_id.as_str();
    let activity = open_workshop(state, package, now, id)?;
    let definition = activity.tasks.get(task).or_bad_request("未知的工坊订单")?;
    match task_state(state, id, task) {
        COMPLETE => return Ok(TaskRewards::default()),
        CAN_SUBMIT => {}
        _ => return Err(RuleError::bad_request("工坊订单目标尚未完成")),
    }
    let rewards = grant_rewards_with_chars(state, package, now, &definition.rewards)?.reward_items;
    set_task(state, id, task, COMPLETE)?;
    let unlocked = update_unlocks(state, id, &activity)?;
    let push_message = (!unlocked.is_empty()).then(|| {
        vec![json!({"path": "act42sideUnlock", "payload": {"actId": id, "unlockList": unlocked}})]
    });
    settle_activity_medals(state, package, now, ActivityScope::Gunsmith)?;
    Ok(TaskRewards { rewards, push_message })
}

pub(crate) fn freeze_orders(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
) -> RuleResult<Value> {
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
    ) -> RuleResult {
        if let Some(id) = self.reward_edition {
            if content::edition_at(package, battle.now, true) == Some(id) {
                self.update_orders(state, package, battle, id, push)?;
            }
        }
        if let Some(id) = self.edition {
            crate::activities::missions::record_gunsmith_battle(
                state, package, id, battle.stage, battle.rank, battle.runs,
            )?;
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
    ) -> RuleResult {
        if !rank_passed(battle.rank) {
            return Ok(());
        }
        let activity = content::load(package, id)?;
        if battle.stage == activity.entry && refresh_entry(state, id, &activity, battle.now)?.newly_opened() {
            push.push(json!({"path": "act42sideOuterOpen", "payload": {"actId": id}}));
        }
        if battle.rank != dtnext_rules_core::stage::COMPLETE_STATE {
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

pub(crate) use objectives::mission_rules;
