use std::collections::BTreeMap;
use std::sync::OnceLock;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ID, STABLE};
use crate::RuleError;
use crate::grant::{RewardBundle, grant_rewards};

const FAMILY: &str = "ROGUELIKE";
const ACTIVITY: &[&str] = &["activity", FAMILY, ID];
const SAVED: &[&str] = &["dnExt", ID, "activity"];
const BUFF_TOKEN: &[&str] = &["activity", FAMILY, ID, "buffToken"];
const MILESTONE_TOKEN: &[&str] = &["activity", FAMILY, ID, "milestone", "token"];
const LAST_TS: &[&str] = &["activity", FAMILY, ID, "game", "lastTs"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct History {
    start_time: i64,
    end_time: i64,
    reward_end_time: i64,
    relic_unlock_time: i64,
    re_open_cool_down: i64,
    score_per_buff_token: i64,
    score_per_milestone_token: i64,
    unlock_relic_buff_token: i64,
    unlock_relic_milestone_token: i64,
    entry_stages: [String; 2],
    out_buff_costs: BTreeMap<String, Vec<i64>>,
    milestone: Vec<Milestone>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Milestone {
    mile_stone_id: String,
    token_num: i64,
    item: RewardBundle,
}

fn history() -> &'static History {
    static HISTORY: OnceLock<History> = OnceLock::new();
    HISTORY.get_or_init(|| {
        dtnext_json::from_str(include_str!("../../../../../../data/act12d6/activity.json"))
            .expect("灰蕈迷境历史活动配置无效")
    })
}

fn window(package: &Package) -> Option<(i64, i64, i64)> {
    if let Some(row) = package.record("activity_table", "BasicInfo", ID) {
        if package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?) != Some(FAMILY) {
            return None;
        }
        let start = row.i64("StartTime")?;
        let end = row.i64("EndTime")?;
        let reward_end = row.i64("RewardEndTime")?;
        return (start > 0 && start <= end && end <= reward_end)
            .then_some((start, end, reward_end));
    }
    let table = history();
    Some((table.start_time, table.end_time, table.reward_end_time))
}

pub(super) fn playing(package: &Package, now: i64) -> bool {
    window(package).is_some_and(|(start, end, _)| (start..=end).contains(&now))
}

pub(super) fn rewarding(package: &Package, now: i64) -> bool {
    window(package).is_some_and(|(start, _, end)| (start..=end).contains(&now))
}

pub(super) fn full_unlock(now: i64) -> bool {
    now >= history().relic_unlock_time
}

pub(super) fn entered(state: &mut PlayerState, now: i64) -> bool {
    let [event_stage, main_stage] = &history().entry_stages;
    let mut passed = |id: &str| {
        state
            .get_i64(&["dungeon", "stages", id, "state"])
            .unwrap_or_default()
            >= 2
    };
    passed(main_stage) && (full_unlock(now) || passed(event_stage))
}

pub(super) fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !rewarding(package, now) {
        if let Some(visible) = state.get(ACTIVITY) {
            if visible.is_object() {
                state.set_value(SAVED, visible)?;
            }
            state.remove_value_with_delta(ACTIVITY)?;
        }
        return Ok(());
    }

    let mut progress = state
        .get(ACTIVITY)
        .filter(Value::is_object)
        .or_else(|| state.get(SAVED).filter(Value::is_object))
        .unwrap_or_else(|| json!({}));
    if progress["buffToken"].is_null() {
        progress["buffToken"] = json!(0);
    }
    if !progress["milestone"].is_object() {
        progress["milestone"] = json!({});
    }
    if progress["milestone"]["token"].is_null() {
        progress["milestone"]["token"] = json!(0);
    }
    if !progress["milestone"]["got"].is_object() {
        progress["milestone"]["got"] = json!({});
    }
    if !progress["game"].is_object() {
        progress["game"] = json!({});
    }
    if progress["game"]["lastTs"].is_null() {
        progress["game"]["lastTs"] = json!(0);
    }
    state.set_value(ACTIVITY, progress)?;
    state.remove_value(SAVED)?;
    Ok(())
}

pub(super) fn start(state: &mut PlayerState, now: i64) -> Result<(), RuleError> {
    let last = state.get_i64(LAST_TS).unwrap_or_default();
    if now < last.saturating_add(history().re_open_cool_down) {
        return Err(RuleError::bad_request("请等待灰蕈迷境开局冷却结束"));
    }
    state.set_i64(LAST_TS, now)?;
    Ok(())
}

pub(super) fn settle(
    state: &mut PlayerState,
    score: i64,
    unlock_relic_count: i64,
    now: i64,
) -> Result<Value, RuleError> {
    let table = history();
    let score = score.clamp(0, i64::from(i32::MAX));
    let bonus_relics = if full_unlock(now) {
        0
    } else {
        unlock_relic_count.max(0)
    };
    let buff_token = score / table.score_per_buff_token;
    let milestone_token = score / table.score_per_milestone_token;
    let unlock_relic_buff_token = bonus_relics.saturating_mul(table.unlock_relic_buff_token);
    let unlock_relic_milestone_token =
        bonus_relics.saturating_mul(table.unlock_relic_milestone_token);

    for (path, earned, bonus) in [
        (BUFF_TOKEN, buff_token, unlock_relic_buff_token),
        (
            MILESTONE_TOKEN,
            milestone_token,
            unlock_relic_milestone_token,
        ),
    ] {
        let balance = state.get_i64(path).unwrap_or_default();
        let new_balance = balance.saturating_add(earned).saturating_add(bonus);
        state.set_i64(path, new_balance.clamp(0, i64::from(i32::MAX)))?;
    }

    Ok(json!({
        "buffToken": buff_token,
        "milestoneToken": milestone_token,
        "unlockRelicBuffToken": unlock_relic_buff_token,
        "unlockRelicMilestoneToken": unlock_relic_milestone_token,
    }))
}

pub(super) fn upgrade(state: &mut PlayerState, buff_id: &str) -> Result<Value, RuleError> {
    let costs = history()
        .out_buff_costs
        .get(buff_id)
        .ok_or_else(|| RuleError::bad_request("灰蕈迷境强化项目不存在"))?;
    let level_path = [STABLE[0], STABLE[1], "outBuff", buff_id];
    let level = state.get_i64(&level_path).unwrap_or_default();
    let next_level = usize::try_from(level.saturating_add(1))
        .ok()
        .filter(|level| *level > 0)
        .filter(|level| *level < costs.len())
        .ok_or_else(|| RuleError::bad_request("灰蕈迷境强化已达最高等级或等级无效"))?;
    let cost = costs[next_level];
    let balance = state.get_i64(BUFF_TOKEN).unwrap_or_default();
    if balance < cost {
        return Err(RuleError::bad_request("灰蕈迷境蘑菇不足"));
    }

    state.set_i64(&level_path, next_level as i64)?;
    state.set_i64(BUFF_TOKEN, balance - cost)?;
    // 客户端在成功回调中直接关闭强化详情，未读取 result 的字符串值。
    Ok(json!({"result": "success"}))
}

pub(super) fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    mid: Option<&str>,
) -> Result<Value, RuleError> {
    let table = history();
    let token = state.get_i64(MILESTONE_TOKEN).unwrap_or_default();
    if let Some(mid) = mid {
        let milestone = table
            .milestone
            .iter()
            .find(|row| row.mile_stone_id == mid)
            .ok_or_else(|| RuleError::bad_request("灰蕈迷境奖励档位不存在"))?;
        if token < milestone.token_num {
            return Err(RuleError::bad_request("灰蕈迷境蜜饼不足"));
        }
    }

    let mut items = Vec::new();
    let mut draft = state.fork();
    for row in &table.milestone {
        let id = row.mile_stone_id.as_str();
        if mid.is_some_and(|mid| mid != id) || token < row.token_num {
            continue;
        }
        let received = ["activity", FAMILY, ID, "milestone", "got", id];
        if draft.contains(&received) {
            continue;
        }

        items.extend(grant_rewards(
            &mut draft,
            Some(package),
            now,
            std::slice::from_ref(&row.item),
        )?);
        draft.set_i64(&received, now)?;
    }
    *state = draft;
    Ok(json!({"items": items}))
}
