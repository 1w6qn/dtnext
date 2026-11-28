//! 墟的活动进度、相谈室和奖励。

mod battle;
mod content;
mod game;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_set};
use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::RuleError;

pub use battle::stage_belongs;
pub(crate) use battle::{
    adjust_drops, favor_bonus, player_stage_open, retro_stage, seed_stage_entries, stage_open,
    stage_variant,
};
use content::Activity;
use game::{Game, RESULT};

const TYPE: &str = "TYPE_ACT44SIDE";
pub(crate) const MAIN_ENTRY: &str = "main_01-10";
pub(crate) const ORIGINAL: &str = "act44side";
pub(crate) const RERUN: &str = "act44sre";
pub(crate) const RETRO: &str = "permanent_sidestory_34_Ato";
const FAVOR_CHARACTERS: [&str; 4] = [
    "char_1044_hsgma2",
    "char_4202_haruka",
    "char_4203_kichi",
    "char_4199_makiri",
];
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

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&str> {
    content::active_id(package, now, reward_period)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Option<String>, RuleError> {
    if cleared_stage.is_some_and(|stage| stage != MAIN_ENTRY && !stage_belongs(stage)) {
        return Ok(None);
    }
    seed_stage_entries(state, package, now)?;
    let Some(id) = edition_at(package, now, true) else {
        return Ok(None);
    };
    if !passed(state, MAIN_ENTRY) {
        return Ok(None);
    }
    crate::mission::refresh_informant(state, package, now)?;
    let activity = content::load(package, id)?;
    let opened = initialize(state, id, &activity)?;
    Ok(opened.then(|| id.to_owned()))
}

fn initialize(state: &mut PlayerState, id: &str, activity: &Activity) -> Result<bool, RuleError> {
    let open_path = ["activity", TYPE, id, "outerOpen"];
    let was_open = state
        .get(&open_path)
        .is_some_and(|flag| flag == true || flag == 1);
    let should_open =
        was_open || (passed(state, MAIN_ENTRY) && passed(state, &activity.entry_stage));
    let tokens = currency_count(state, id, &activity.token_id, "informantPt");
    let day = state
        .get_i64(&["activity", TYPE, id, "businessDay"])
        .unwrap_or(0);
    for (key, default) in [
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
    if let Some((shop, coin)) = shop_currency(id) {
        let amount = currency_balance(state, id, coin, shop);
        set_shop_balance(state, id, shop, amount)?;
    }
    state.set_value(
        &["activity", TYPE, id, "favorList"],
        json!(FAVOR_CHARACTERS),
    )?;
    state.set_i64(&["activity", TYPE, id, "informantPt"], tokens)?;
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

pub(crate) fn passed(state: &mut PlayerState, stage: &str) -> bool {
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
    if !passed(state, MAIN_ENTRY) {
        return Err(RuleError::bad_request("请先通关主线 1-10"));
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
                Action::Next(RESULT) if game.state == RESULT => {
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
                Action::Next(requested) => {
                    let previous = game.state;
                    game.advance(&activity, requested, training, &mut rng)?;
                    if previous != RESULT && game.state == RESULT {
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
    let tokens = currency_count(state, id, &activity.token_id, "informantPt");
    if tokens < activity.token_cost {
        return Err(RuleError::bad_request("闲言碎语不足"));
    }
    let remaining = tokens - activity.token_cost;
    state.set_i64(&["activity", TYPE, id, "informantPt"], remaining)?;
    state.set_i64(&["inventory", &activity.token_id], remaining)?;
    Ok(())
}

fn shop_currency(edition: &str) -> Option<(&'static str, &'static str)> {
    match edition {
        ORIGINAL => Some(("shop_act44side", "act44side_token_ticket")),
        RERUN => Some(("shop_act44sre", "act44side_token_ticket_rep_1")),
        _ => None,
    }
}

pub(crate) fn currency_for_shop(shop_id: &str) -> Option<(&'static str, &'static str)> {
    [ORIGINAL, RERUN].into_iter().find_map(|id| {
        shop_currency(id)
            .filter(|(shop, _)| *shop == shop_id)
            .map(|(_, coin)| (id, coin))
    })
}

fn stored_currency(state: &mut PlayerState, id: &str, item: &str, field: &str) -> Option<i64> {
    state
        .get_i64(&["inventory", item])
        .or_else(|| state.get_i64(&["activity", TYPE, id, field]))
}

fn currency_count(state: &mut PlayerState, id: &str, item: &str, field: &str) -> i64 {
    stored_currency(state, id, item, field).unwrap_or(0).max(0)
}

pub(crate) fn currency_balance(
    state: &mut PlayerState,
    activity_id: &str,
    item_id: &str,
    shop: &str,
) -> i64 {
    state
        .get_i64(&["inventory", item_id])
        .or_else(|| state.get_i64(&["tshop", shop, "coin"]))
        .or_else(|| state.get_i64(&["activity", TYPE, activity_id, "coin"]))
        .unwrap_or(0)
        .max(0)
}

fn set_shop_balance(
    state: &mut PlayerState,
    id: &str,
    shop: &str,
    amount: i64,
) -> Result<(), RuleError> {
    if !state.contains(&["tshop", shop]) {
        state.set_value(&["tshop", shop], json!({"info": [], "progressInfo": {}}))?;
    }
    state.set_i64(&["tshop", shop, "coin"], amount)?;
    state.set_i64(&["activity", TYPE, id, "coin"], amount)?;
    Ok(())
}

pub(crate) fn grant_currency(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let item = reward.id.as_str();
    for id in [ORIGINAL, RERUN] {
        if let Some((shop, coin)) = shop_currency(id).filter(|(_, coin)| *coin == item) {
            let amount = currency_balance(state, id, coin, shop).saturating_add(reward.count);
            state.set_i64(&["inventory", coin], amount)?;
            set_shop_balance(state, id, shop, amount)?;
            return Ok(true);
        }
    }
    let id = match item {
        "act44side_token_information" => ORIGINAL,
        "act44side_token_information_rep_1" => RERUN,
        _ => return Ok(false),
    };
    let amount = currency_count(state, id, item, "informantPt").saturating_add(reward.count);
    state.set_i64(&["inventory", item], amount)?;
    state.set_i64(&["activity", TYPE, id, "informantPt"], amount)?;
    Ok(true)
}

pub(crate) fn replicate_reward(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    if activity_id == RERUN && reward.item_type == "FURN" {
        crate::grant::replicate_furniture(state, package, activity_id, reward)
    } else {
        Ok(vec![reward.clone()])
    }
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
    if !(activity.start..=activity.reward_end).contains(&now) || !passed(state, MAIN_ENTRY) {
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
        rewards.extend(replicate_reward(state, package, activity_id, &row.reward)?);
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
    let active = edition_at(package, now, true)?;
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
