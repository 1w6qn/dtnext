//! 战时新闻委员会的报纸解锁、销量与组版目标。

mod content;

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::grant::grant_rewards_with_chars;
use crate::RuleError;

use content::{Activity, Paper, ACTIVITY_TYPE as TYPE};

const MAIN_ENTRY: &str = "main_01-10";
const LOCKED: i64 = 0;
const UNLOCKED: i64 = 1;
const BASE_FINISHED: i64 = 2;
const ADVANCED_FINISHED: i64 = 3;

pub(crate) const MEDAL_ALL: &str = "Act55sideCompleteAllNewspaper";
pub(crate) const MEDAL_SCORE: &str = "Act55sideNewspaperScore";

#[derive(Debug, Clone, Default)]
pub struct Unlocks {
    pub activity_id: String,
    pub outer: bool,
    pub papers: Vec<String>,
}

pub struct Settlement {
    pub rewards: Vec<Value>,
    pub score: i64,
    pub prev_state: i64,
    pub prev_score: i64,
    pub unlocks: Unlocks,
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Unlocks, RuleError> {
    // 仅在活动相关关卡首通与玩家同步时检查开放条件。
    if cleared_stage.is_some_and(|stage| stage != MAIN_ENTRY && !stage.starts_with("act55")) {
        return Ok(Unlocks::default());
    }
    let Some(activity) = content::active(package, now)? else {
        return Ok(Unlocks::default());
    };
    if cleared_stage.is_some_and(|stage| {
        stage != MAIN_ENTRY
            && stage != activity.entry_stage
            && activity
                .papers
                .iter()
                .all(|paper| paper.unlock_stage != stage)
    }) {
        return Ok(Unlocks::default());
    }
    refresh_activity(state, &activity, now)
}

fn passed(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
}

fn refresh_activity(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
) -> Result<Unlocks, RuleError> {
    let id = &activity.id;
    let base = ["activity", TYPE, id];
    if state.get(&base).is_none_or(|value| value.is_null()) {
        state.set_value(&base, json!({}))?;
    }
    let was_open = state.get(&["activity", TYPE, id, "outerOpen"]) == Some(Value::Bool(true));
    let entry_completed = state
        .get_i64(&["dungeon", "stages", &activity.entry_stage, "state"])
        .is_some_and(|rank| rank >= crate::battle::COMPLETE_STATE);
    let open = was_open || (passed(state, MAIN_ENTRY) && entry_completed);
    let mut unlocks = Unlocks {
        activity_id: id.clone(),
        outer: open && !was_open,
        papers: Vec::new(),
    };
    for (field, default) in [("coin", json!(0)), ("favorList", json!([]))] {
        let path = ["activity", TYPE, id, field];
        if state.get(&path).is_none_or(|value| value.is_null()) {
            state.set_value(&path, default)?;
        }
    }
    state.set_value(&["activity", TYPE, id, "outerOpen"], json!(open))?;
    let mut total = 0;
    for paper in &activity.papers {
        let path = ["activity", TYPE, id, "newspaperMap", &paper.id];
        let saved = state.get(&path);
        let previous = saved
            .as_ref()
            .and_then(|row| row.get("state"))
            .and_then(Value::as_i64)
            .unwrap_or(LOCKED);
        let score = saved
            .as_ref()
            .and_then(|row| row.get("highScore"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        // 首份报纸从活动首秒开放，各日新增报纸的表值为开放前一秒。
        let date_open = paper.unlock_ts <= activity.start || now > paper.unlock_ts;
        if previous == LOCKED && open && date_open && passed(state, &paper.unlock_stage) {
            state.set_value(
                &path,
                json!({"highScore": score, "state": UNLOCKED, "cardList": []}),
            )?;
            if !unlocks.outer {
                unlocks.papers.push(paper.id.clone());
            }
        } else if saved.is_none_or(|value| value.is_null()) {
            state.set_value(
                &path,
                json!({"highScore": 0, "state": LOCKED, "cardList": []}),
            )?;
        }
        total += score;
    }
    state.set_i64(&["activity", TYPE, id, "totalHighScore"], total)?;
    Ok(unlocks)
}

pub fn settle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    newspaper_id: &str,
    card_list: &[String],
) -> Result<Settlement, RuleError> {
    let activity = content::load(package, activity_id)?;
    if !(activity.start..=activity.end).contains(&now) {
        return Err(RuleError::bad_request("战时新闻委员会当前不可印刷"));
    }
    let paper = activity
        .papers
        .iter()
        .find(|paper| paper.id == newspaper_id)
        .ok_or_else(|| RuleError::bad_request("未知的报纸版面"))?;
    let score = score(paper, card_list)?;
    let unlocks = refresh_activity(state, &activity, now)?;
    let outer = ["activity", TYPE, activity_id, "outerOpen"];
    let path = ["activity", TYPE, activity_id, "newspaperMap", newspaper_id];
    let state_path = [
        "activity",
        TYPE,
        activity_id,
        "newspaperMap",
        newspaper_id,
        "state",
    ];
    let prev_state = state.get_i64(&state_path).unwrap_or(LOCKED);
    if state.get(&outer) != Some(Value::Bool(true))
        || !(UNLOCKED..=ADVANCED_FINISHED).contains(&prev_state)
    {
        return Err(RuleError::bad_request("报纸版面尚未开放"));
    }
    let prev_score = high_score(state, activity_id, newspaper_id).unwrap_or(0);
    let next_state = if score >= paper.advanced_target {
        ADVANCED_FINISHED
    } else {
        prev_state.max(BASE_FINISHED)
    };
    let mut bundles = Vec::new();
    if prev_state < BASE_FINISHED {
        bundles.extend_from_slice(&paper.base_rewards);
    }
    if prev_state < ADVANCED_FINISHED && next_state == ADVANCED_FINISHED {
        bundles.extend_from_slice(&paper.advanced_rewards);
    }
    let rewards = grant_rewards_with_chars(state, package, now, &bundles)?.reward_items;
    if prev_state < BASE_FINISHED || score > prev_score {
        state.set_value(
            &path,
            json!({"highScore": score, "state": next_state, "cardList": card_list}),
        )?;
        let total_path = ["activity", TYPE, activity_id, "totalHighScore"];
        let total = state.get_i64(&total_path).unwrap_or(0);
        state.set_i64(&total_path, total - prev_score + score)?;
    } else if next_state != prev_state {
        state.set_i64(&state_path, next_state)?;
    }
    crate::medal_progress::settle_newspaper_medals(state, package, now, activity_id)?;
    Ok(Settlement {
        rewards,
        score,
        prev_state,
        prev_score,
        unlocks,
    })
}

fn score(paper: &Paper, cards: &[String]) -> Result<i64, RuleError> {
    if cards.len() != paper.slots {
        return Err(RuleError::bad_request("请填满报纸的所有空栏"));
    }
    let mut used = BTreeSet::new();
    let mut total = 0;
    for id in cards {
        if !used.insert(id) {
            return Err(RuleError::bad_request("同一份稿件不能重复使用"));
        }
        total += paper
            .card_scores
            .get(id)
            .ok_or_else(|| RuleError::bad_request("该报纸无法使用这份稿件"))?;
    }
    Ok(total)
}

pub(crate) fn high_score(
    state: &mut PlayerState,
    activity_id: &str,
    paper_id: &str,
) -> Option<i64> {
    state.get_i64(&[
        "activity",
        TYPE,
        activity_id,
        "newspaperMap",
        paper_id,
        "highScore",
    ])
}

pub(crate) fn completed_all(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
) -> Option<bool> {
    if !state.contains(&["activity", TYPE, activity_id, "newspaperMap"]) {
        return None;
    }
    let activity = content::load(package, activity_id).ok()?;
    Some(activity.papers.iter().all(|paper| {
        state
            .get_i64(&[
                "activity",
                TYPE,
                activity_id,
                "newspaperMap",
                &paper.id,
                "state",
            ])
            .is_some_and(|value| value >= BASE_FINISHED)
    }))
}
