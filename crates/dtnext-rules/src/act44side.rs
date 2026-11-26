//! 相谈室·御影的营业、闲言碎语和成交回馈。

mod content;
mod game;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_set};
use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::item::GrantedItem;
use crate::RuleError;

use content::Activity;
use game::{Game, RESULT, SINGLE_RESULT};

const TYPE: &str = "TYPE_ACT44SIDE";
const MAIN_ENTRY: &str = "main_01-10";
const ORIGINAL: &str = "act44side";
const RERUN: &str = "act44sre";
const ORIGINAL_MEDAL_TARGET: i64 = 175_000;
pub(crate) const MEDAL_TEMPLATE: &str = "ActivityMilestonePoint";

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Start,
    Next(i64),
    Select(i64),
    Insight,
}

pub fn is_activity(package: &Package, activity_id: &str) -> bool {
    content::is_activity(package, activity_id)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Option<String>, RuleError> {
    if cleared_stage.is_some_and(|stage| stage != MAIN_ENTRY && !stage.starts_with("act44")) {
        return Ok(None);
    }
    let Some(id) = content::active_id(package, now) else {
        return Ok(None);
    };
    let activity = content::load(package, id)?;
    if cleared_stage.is_some_and(|stage| stage != MAIN_ENTRY && stage != activity.entry_stage) {
        return Ok(None);
    }
    let opened = initialize(state, id, &activity)?;
    Ok(opened.then(|| id.to_owned()))
}

fn initialize(state: &mut PlayerState, id: &str, activity: &Activity) -> Result<bool, RuleError> {
    let open_path = ["activity", TYPE, id, "outerOpen"];
    let was_open = state.get(&open_path) == Some(Value::Bool(true));
    let should_open =
        was_open || (passed(state, MAIN_ENTRY) && passed(state, &activity.entry_stage));
    if !should_open && !state.contains(&["activity", TYPE, id]) {
        return Ok(false);
    }

    let tokens = state.inventory_count(&activity.token_id);
    let day = state
        .get_i64(&["activity", TYPE, id, "businessDay"])
        .unwrap_or(0);
    for (key, default) in [
        ("coin", json!(0)),
        ("favorList", json!([])),
        ("informantPt", json!(tokens)),
        ("businessDay", json!(0)),
        ("isNew", json!(day == 0)),
        ("unlockedCustomers", json!({})),
        ("unlockedTags", json!({})),
    ] {
        let path = ["activity", TYPE, id, key];
        if state.get(&path).is_none_or(|value| value.is_null()) {
            state.set_value(&path, default)?;
        }
    }
    for (key, default) in [("point", json!(0)), ("got", json!([]))] {
        let path = ["activity", TYPE, id, "milestone", key];
        if state.get(&path).is_none_or(|value| value.is_null()) {
            state.set_value(&path, default)?;
        }
    }
    let game_path = ["activity", TYPE, id, "game"];
    if !state.contains(&game_path) {
        state.set_value(&game_path, Value::Null)?;
    }
    state.set_value(&open_path, json!(should_open))?;
    Ok(should_open && !was_open)
}

fn passed(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    action: Action,
) -> Result<(), RuleError> {
    let activity = content::load(package, activity_id)?;
    if !(activity.start..=activity.end).contains(&now) {
        return Err(RuleError::bad_request("相谈室当前未营业"));
    }
    initialize(state, activity_id, &activity)?;
    if state.get(&["activity", TYPE, activity_id, "outerOpen"]) != Some(Value::Bool(true)) {
        return Err(RuleError::bad_request("请先通关 AT-TR-1"));
    }

    let game_path = ["activity", TYPE, activity_id, "game"];
    let saved = state.get(&game_path).filter(|value| !value.is_null());
    let day_path = ["activity", TYPE, activity_id, "businessDay"];
    let day = state.get_i64(&day_path).unwrap_or(0);
    let training = day == 0;
    let rng_path = ["act44side", activity_id, "rng"];
    let mut rng = ext_get(state, &rng_path)
        .and_then(|value| value.as_u64())
        .unwrap_or_else(|| seed(state, activity_id, day, now));

    let game = match (action, saved) {
        (Action::Start, Some(_)) | (Action::Next(RESULT), None) => return Ok(()),
        (Action::Start, None) => {
            let game = Game::start(&activity, day, &mut rng)?;
            if !training {
                spend_rumors(state, activity_id, &activity)?;
            }
            game
        }
        (_, None) => return Err(RuleError::bad_request("请先开始营业")),
        (action, Some(value)) => {
            let mut game: Game = serde_json::from_value(value).map_err(invalid_game)?;
            match action {
                Action::Start => unreachable!(),
                Action::Next(requested) if requested != game.state => return Ok(()),
                Action::Next(RESULT) => {
                    for row in game.settle {
                        if row.customer_id != game::BEGINNER {
                            state.set_i64(
                                &[
                                    "activity",
                                    TYPE,
                                    activity_id,
                                    "unlockedCustomers",
                                    &row.customer_id,
                                ],
                                1,
                            )?;
                        }
                        if activity.tags.contains(&row.tag_id) {
                            state.set_i64(
                                &["activity", TYPE, activity_id, "unlockedTags", &row.tag_id],
                                1,
                            )?;
                        }
                    }
                    state.set_i64(&day_path, day.saturating_add(1))?;
                    state.set_value(&["activity", TYPE, activity_id, "isNew"], json!(false))?;
                    state.set_value(&game_path, Value::Null)?;
                    return Ok(());
                }
                Action::Next(_) => {
                    let previous = game.state;
                    game.advance(&activity, training, &mut rng)?;
                    if previous == SINGLE_RESULT && game.state == RESULT {
                        let path = ["activity", TYPE, activity_id, "milestone", "point"];
                        let points = state.get_i64(&path).unwrap_or(0);
                        state.set_i64(&path, points.saturating_add(game.income()))?;
                        crate::medal_progress::settle_informant_medals(state, package, now)?;
                    }
                }
                Action::Select(index) => game.select(&activity, index, training, &mut rng)?,
                Action::Insight => game.use_insight()?,
            }
            game
        }
    };
    state.set_value(
        &game_path,
        serde_json::to_value(game).map_err(invalid_game)?,
    )?;
    ext_set(state, &rng_path, json!(rng))?;
    Ok(())
}

fn invalid_game(error: serde_json::Error) -> RuleError {
    RuleError::internal(format!("相谈室存档结构无效：{error}"))
}

fn seed(state: &mut PlayerState, activity_id: &str, day: i64, now: i64) -> u64 {
    let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
    uid.bytes().chain(activity_id.bytes()).fold(
        now as u64 ^ crate::random::splitmix64(day as u64),
        |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3),
    )
}

fn spend_rumors(state: &mut PlayerState, id: &str, activity: &Activity) -> Result<(), RuleError> {
    let path = ["activity", TYPE, id, "informantPt"];
    let tokens = state.get_i64(&path).unwrap_or(0);
    if tokens < activity.token_cost {
        return Err(RuleError::bad_request("闲言碎语不足"));
    }
    let remaining = tokens - activity.token_cost;
    state.set_i64(&path, remaining)?;
    if state.contains(&["inventory", &activity.token_id]) {
        state.set_i64(&["inventory", &activity.token_id], remaining)?;
    }
    Ok(())
}

pub(crate) fn rumor_drop(
    package: &Package,
    now: i64,
    stage_id: &str,
    ap_cost: i64,
) -> Option<RewardBundle> {
    if ap_cost <= 0 || !rumor_stage(stage_id) {
        return None;
    }
    let id = content::active_id(package, now)?;
    let end = package
        .record("activity_table", "BasicInfo", id)?
        .i64("EndTime")?;
    let (token, item_type) = content::token(package, id)?;
    (now <= end).then(|| RewardBundle::new(token, ap_cost, item_type))
}

fn rumor_stage(stage_id: &str) -> bool {
    matches!(
        stage_id.strip_prefix("act44side_"),
        Some("01" | "02" | "03" | "04" | "05" | "06" | "07" | "08")
    )
}

pub(crate) fn original_district_open(package: &Package, stage_id: &str, now: i64) -> bool {
    let in_district = rumor_stage(stage_id)
        || matches!(
            stage_id,
            "act44side_st01"
                | "act44side_tr01"
                | "act44side_tr02"
                | "act44side_st02"
                | "act44side_st03"
        );
    if !in_district || content::active_id(package, now) != Some(ORIGINAL) {
        return false;
    }
    // 复刻沿用这些关卡 ID，新内容包的关卡窗口已替换为复刻日期。
    package
        .record("activity_table", "BasicInfo", ORIGINAL)
        .and_then(|record| record.i64("EndTime"))
        .is_some_and(|end| now <= end)
}

pub(crate) fn is_rumor(item_id: &str) -> bool {
    matches!(
        item_id,
        "act44side_token_information" | "act44side_token_information_rep_1"
    )
}

pub(crate) fn sync_rumor_drop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    drop_rewards: &[GrantedItem],
) -> Result<(), RuleError> {
    let Some(reward) = drop_rewards.iter().find(|item| is_rumor(&item.id)) else {
        return Ok(());
    };
    let Some(id) = content::active_id(package, now) else {
        return Ok(());
    };
    if content::token(package, id).is_none_or(|(id, _)| id != reward.id) {
        return Ok(());
    }
    let path = ["activity", TYPE, id, "informantPt"];
    let total = state.get_i64(&path).map_or_else(
        || state.inventory_count(&reward.id),
        |previous| previous.saturating_add(reward.count),
    );
    state.set_i64(&path, total)?;
    state.set_i64(&["inventory", &reward.id], total)?;
    Ok(())
}

pub struct Claim {
    pub milestone_list: Vec<String>,
    pub items: Vec<Value>,
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestone_id: Option<&str>,
) -> Result<Claim, RuleError> {
    let activity = content::load(package, activity_id)?;
    if !(activity.start..=activity.reward_end).contains(&now) {
        return Err(RuleError::bad_request("成交回馈未开放"));
    }
    let points = milestone_points(state, activity_id).unwrap_or(0);
    if milestone_id.is_some_and(|id| {
        !activity
            .milestones
            .iter()
            .any(|row| row.id == id && row.points <= points)
    }) {
        return Err(RuleError::bad_request("奖励档位不存在或宝物袋不足"));
    }
    let got_path = ["activity", TYPE, activity_id, "milestone", "got"];
    let mut got: Vec<String> = state
        .get(&got_path)
        .filter(|value| !value.is_null())
        .map(serde_json::from_value)
        .transpose()
        .map_err(invalid_game)?
        .unwrap_or_default();
    let mut milestone_list = Vec::new();
    let mut rewards = Vec::new();
    for row in activity.milestones {
        if row.points > points
            || got.contains(&row.id)
            || milestone_id.is_some_and(|id| id != row.id)
        {
            continue;
        }
        let reward = if activity_id == RERUN
            && row.reward.item_type == "FURN"
            && state
                .get_i64(&["building", "furniture", &row.reward.id, "count"])
                .unwrap_or(0)
                >= row.reward.count
        {
            content::repeat_reward(package, activity_id, &row.reward.id).unwrap_or(row.reward)
        } else {
            row.reward
        };
        rewards.push(reward);
        milestone_list.push(row.id);
    }
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.reward_items;
    if !milestone_list.is_empty() {
        got.extend(milestone_list.iter().cloned());
        state.set_value(&got_path, json!(got))?;
    }
    Ok(Claim {
        milestone_list,
        items,
    })
}

pub(crate) fn milestone_points(state: &mut PlayerState, id: &str) -> Option<i64> {
    state.get_i64(&["activity", TYPE, id, "milestone", "point"])
}

pub(crate) fn medal_progress(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    target: i64,
) -> Option<(i64, i64)> {
    let active = content::active_id(package, now)?;
    match (active, id) {
        (ORIGINAL, ORIGINAL) => milestone_points(state, ORIGINAL).map(|points| (points, target)),
        // 较新的内容包仅保留复刻的勋章配置，首开期间仍按当期门槛结算。
        (ORIGINAL, RERUN) => {
            milestone_points(state, ORIGINAL).map(|points| (points, ORIGINAL_MEDAL_TARGET))
        }
        (RERUN, RERUN) => {
            let current = milestone_points(state, RERUN);
            let original = milestone_points(state, ORIGINAL);
            current
                .into_iter()
                .chain(original)
                .max()
                .map(|points| (points, target))
        }
        _ => None,
    }
}
