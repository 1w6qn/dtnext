//! 「时间啊，向前！」的活动窗口、战时新闻委员会和活动代币。

mod content;
mod drops;

use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::RuleError;
use crate::battle::{self, COMPLETE_STATE, STAGE_TABLE, STAGE_VALID_INFO_CONTAINER};
use crate::grant::{RewardBundle, grant_rewards_with_chars};

use content::{ACTIVITY_TYPE as TYPE, Activity, Paper};
pub(crate) use drops::adjust_drops;

pub const ID: &str = "act55side";
pub(crate) const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const SHOP: &str = "shop_act55side";
pub(crate) const COIN: &str = "act55side_token_record";
pub(crate) const COIN_PATH: [&str; 4] = ["activity", TYPE, ID, "coin"];
const SHOP_COIN: [&str; 3] = ["tshop", SHOP, "coin"];
const FAVOR: [&str; 4] = [
    "char_4247_oxi",
    "char_4244_tocka",
    "char_4246_dminon",
    "char_4245_alga",
];
pub(crate) const TRAP_DOMAIN: &str = "template_trap_55side";
const TRAPS: [&str; 3] = ["templateTrap", "domains", TRAP_DOMAIN];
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

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act55side_")
}

pub fn rewarding(package: &Package, now: i64) -> bool {
    content::basic_info(package, ID).is_some_and(|row| {
        matches!((row.i64("StartTime"), row.i64("RewardEndTime")),
            (Some(start), Some(end)) if (start..=end).contains(&now))
    })
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    passed(state, MAIN_ENTRY)
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    if !stage_belongs(stage)
        || !content::basic_info(package, ID)
            .and_then(content::window)
            .is_some_and(|(start, end)| (start..=end).contains(&now))
    {
        return false;
    }
    let valid = package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage);
    let base_valid = || {
        package.record(
            STAGE_TABLE,
            STAGE_VALID_INFO_CONTAINER,
            stage.strip_suffix("#f#")?,
        )
    };
    valid.or_else(base_valid).is_some_and(|row| {
        matches!((row.i64("StartTs"), row.i64("EndTs")),
            (Some(start), Some(end)) if (start..=end).contains(&now))
    })
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char: &str) -> bool {
    FAVOR.contains(&char) && stage_open(package, stage, started_at)
}

pub(crate) fn sync_currency(state: &mut PlayerState) -> Result<(), RuleError> {
    credit_currency(state, 0)
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.id != COIN {
        return Ok(false);
    }
    credit_currency(state, reward.count)?;
    Ok(true)
}

fn credit_currency(state: &mut PlayerState, count: i64) -> Result<(), RuleError> {
    let inventory = state.inventory_count(COIN).max(0);
    let balance = state
        .get_i64(&SHOP_COIN)
        .or_else(|| state.get_i64(&COIN_PATH))
        .unwrap_or_default()
        .checked_add(inventory)
        .and_then(|balance| balance.checked_add(count))
        .filter(|&balance| balance >= 0)
        .ok_or_else(|| RuleError::internal("失效的记录余额无效"))?;
    for path in [&COIN_PATH[..2], &COIN_PATH[..3], &SHOP_COIN[..2]] {
        if state.get(path) == Some(Value::Null) {
            state.set_value(path, json!({}))?;
        }
    }
    for (field, default) in [("info", json!([])), ("progressInfo", json!({}))] {
        let path = ["tshop", SHOP, field];
        if state.get(&path).is_none_or(|value| value.is_null()) {
            state.set_value(&path, default)?;
        }
    }
    state.set_i64(&SHOP_COIN, balance)?;
    state.set_i64(&COIN_PATH, balance)?;
    if inventory > 0 {
        state.remove_value_with_delta(&["inventory", COIN])?;
    }
    Ok(())
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Unlocks, RuleError> {
    if cleared_stage.is_some_and(|stage| stage != MAIN_ENTRY && !stage_belongs(stage))
        || !rewarding(package, now)
        || !entered(state)
    {
        return Ok(Unlocks::default());
    }
    sync_currency(state)?;
    let Some(activity) = content::active(package, now)? else {
        return Ok(Unlocks::default());
    };
    if cleared_stage.is_none() {
        seed_stage_entries(state, package, now)?;
    }
    refresh_activity(state, package, &activity, now)
}

fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for id in ["act55side_st01", "act55side_ex01", "act55side_s01"] {
        let path = ["dungeon", "stages", id];
        if !state.contains(&path)
            && stage_open(package, id, now)
            && battle::resolve_stage_at(package, id, now).is_some_and(|stage| {
                battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.set_value(&path, battle::default_stage_state(id))?;
        }
    }
    Ok(())
}

fn passed(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
}

fn refresh_activity(
    state: &mut PlayerState,
    package: &Package,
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
        .is_some_and(|rank| rank >= COMPLETE_STATE);
    let open = was_open || (entered(state) && entry_completed);
    let mut unlocks = Unlocks {
        activity_id: id.clone(),
        outer: open && !was_open,
        papers: Vec::new(),
    };
    state.set_value(&["activity", TYPE, id, "favorList"], json!(FAVOR))?;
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
    sync_influence(state, package, activity, total, open)?;
    Ok(unlocks)
}

fn sync_influence(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    total: i64,
    outer_open: bool,
) -> Result<(), RuleError> {
    let level = activity
        .influence_thresholds
        .iter()
        .filter(|(score, _)| *score <= total && outer_open)
        .map(|(_, level)| *level)
        .max()
        .unwrap_or_default();
    let Some(traps) = package
        .record(content::TABLE, "ActivityTraps", TRAP_DOMAIN)
        .and_then(|domain| domain.list("TemplateTraps"))
    else {
        return Ok(());
    };
    let current = content::trap_for_level(traps, level);
    // 各档符文独立提供完整的费用减免，战斗只使用当前最高档。
    let owned = [TRAPS[0], TRAPS[1], TRAPS[2], "traps"];
    if let Some(previous) = state.object_keys(&owned) {
        for id in previous {
            if current != Some(id.as_str()) {
                state.remove_value_with_delta(&[owned[0], owned[1], owned[2], owned[3], &id])?;
            }
        }
    } else {
        state.set_value(&owned, json!({}))?;
    }
    if let Some(id) = current {
        state.set_value(
            &[owned[0], owned[1], owned[2], owned[3], id],
            json!({"count": 1}),
        )?;
    }
    let squad: Vec<_> = current.into_iter().collect();
    state.set_value(&[TRAPS[0], TRAPS[1], TRAPS[2], "squad"], json!(squad))?;
    Ok(())
}

pub(crate) fn valid_trap_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    squad: &[String],
) -> bool {
    content::basic_info(package, ID)
        .and_then(content::window)
        .is_some_and(|(start, end)| (start..=end).contains(&now))
        && entered(state)
        && state.get(&[TRAPS[0], TRAPS[1], TRAPS[2], "squad"]) == Some(json!(squad))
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
    if !(activity.start..=activity.end).contains(&now) || !entered(state) {
        return Err(RuleError::bad_request("战时新闻委员会当前不可印刷"));
    }
    let paper = activity
        .papers
        .iter()
        .find(|paper| paper.id == newspaper_id)
        .ok_or_else(|| RuleError::bad_request("未知的报纸版面"))?;
    let score = score(paper, card_list)?;
    let unlocks = refresh_activity(state, package, &activity, now)?;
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
        let total = total - prev_score + score;
        state.set_i64(&total_path, total)?;
        sync_influence(state, package, &activity, total, true)?;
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
