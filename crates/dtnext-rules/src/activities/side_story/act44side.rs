mod battle;
mod content;
mod game;

pub(crate) use dtnext_rules_core::activity::stage_cleared as passed;
use crate::PlayerEdit;
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use dtnext_rules_core::prelude::*;
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::milestone;
use crate::activities::shared::sidestory::ActivityEntry;
use crate::activities::shared::window::ActivityPeriod;
use crate::ext::{ext_get, ext_set};

pub use battle::stage_belongs;
pub(in crate::activities) use battle::STAGES;
pub(crate) use battle::{
    adjust_drops, favor_bonus, seed_stage_entries,
};
pub use content::is_activity;
use content::Activity;
use game::{Game, RESULT};

const TYPE: &str = "TYPE_ACT44SIDE";
pub(crate) const MAIN_ENTRY: &str = "main_01-10";
pub(crate) use dtnext_rules_core::activity::act44side::{active_id as edition_at, ORIGINAL, RERUN};

pub(crate) const RETRO: &str = "permanent_sidestory_34_Ato";
const FAVOR_CHARACTERS: [&str; 4] = [
    "char_1044_hsgma2",
    "char_4202_haruka",
    "char_4203_kichi",
    "char_4199_makiri",
];
const ORIGINAL_MEDAL_TARGET: i64 = 175_000;

pub struct StartGame {
    pub activity_id: String,
}

pub struct NextState {
    pub activity_id: String,
    pub state: i64,
}

pub struct SelectChoice {
    pub activity_id: String,
    pub index: i64,
}

pub struct UseInsight {
    pub activity_id: String,
}

pub struct GameUpdate {
    pub activity_id: String,
}

enum Action {
    Start,
    Next(i64),
    Select(i64),
    Insight,
}

pub fn may_refresh(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some() || battle::archive_open(package, now)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> RuleResult<Option<String>> {
    if cleared_stage.is_some_and(|stage| stage != MAIN_ENTRY && !stage_belongs(stage)) {
        return Ok(None);
    }
    seed_stage_entries(state, package, now)?;
    let id = some_or!(edition_at(package, now, true), return Ok(None));
    if !passed(state, MAIN_ENTRY) {
        return Ok(None);
    }
    crate::activities::missions::refresh_informant(state, package, now)?;
    let activity = content::load(package, id)?;
    let entry = initialize(state, id, &activity, cleared_stage.is_none())?;
    Ok((cleared_stage.is_some() && entry.newly_opened()).then(|| id.to_owned()))
}

fn initialize(
    state: &mut PlayerState,
    id: &str,
    activity: &Activity,
    defer_push: bool,
) -> RuleResult<ActivityEntry> {
    let open_path = ["activity", TYPE, id, "outerOpen"];
    let previous = state.object_row(&open_path).and_then(|value| {
        value.as_bool().or_else(|| value.as_i64().map(|flag| flag == 1))
    });
    let entry = ActivityEntry::resolve(previous, || passed(state, &activity.entry_stage));
    let tokens = currency_count(state, id, &activity.token_id, "informantPt");
    let day = state.get_i64_or_zero(&["activity", TYPE, id, "businessDay"]);
    for (key, default) in [
        ("businessDay", json!(0)),
        ("isNew", json!(day == 0)),
        ("unlockedCustomers", json!({})),
        ("unlockedTags", json!({})),
    ] {
        let path = ["activity", TYPE, id, key];
        state.set_if_missing_or_null(&path, || default)?;
    }
    if let Some((shop, coin)) = shop_currency(id) {
        let amount = currency_balance(state, id, coin, shop);
        ShopCoin::new(shop, ["activity", TYPE, id, "coin"]).write(state, amount)?;
    }
    state.set_value(
        &["activity", TYPE, id, "favorList"],
        json!(FAVOR_CHARACTERS),
    )?;
    state.set_i64(&["activity", TYPE, id, "informantPt"], tokens)?;
    for (key, default) in [("point", json!(0)), ("got", json!([]))] {
        let path = ["activity", TYPE, id, "milestone", key];
        state.set_if_missing_or_null(&path, || default)?;
    }
    let game_path = ["activity", TYPE, id, "game"];
    state.set_if_missing(&game_path, || Value::Null)?;
    state.set_value(&open_path, json!(entry.open))?;
    if defer_push {
        entry.notify(state, id, "act44sideOuterOpen")?;
    }
    Ok(entry)
}

pub fn start_game(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: StartGame,
) -> RuleResult<GameUpdate> {
    play(player, package, now, command.activity_id, Action::Start)
}

pub fn next_state(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: NextState,
) -> RuleResult<GameUpdate> {
    play(player, package, now, command.activity_id, Action::Next(command.state))
}

pub fn select_choice(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SelectChoice,
) -> RuleResult<GameUpdate> {
    play(player, package, now, command.activity_id, Action::Select(command.index))
}

pub fn use_insight(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: UseInsight,
) -> RuleResult<GameUpdate> {
    play(player, package, now, command.activity_id, Action::Insight)
}

fn play(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    activity_id: String,
    action: Action,
) -> RuleResult<GameUpdate> {
    let state = player.state;
    let update = GameUpdate { activity_id };
    let activity_id = update.activity_id.as_str();
    let activity = content::load(package, activity_id)?;
    RuleError::reject_if(!activity.window.allows(ActivityPeriod::Play, now), "相谈室当前未营业")?;
    RuleError::reject_if(!passed(state, MAIN_ENTRY), "请先通关主线 1-10")?;
    if !initialize(state, activity_id, &activity, true)?.open {
        return Err(RuleError::bad_request("请先通关 AT-TR-1"));
    }

    let game_path = ["activity", TYPE, activity_id, "game"];
    let saved = state.object_row(&game_path).filter(|value| !value.is_null());
    if matches!(action, Action::Start) && saved.is_some() {
        return Ok(update);
    }
    let saved = saved.map(|row| row.to_value());
    let day_path = ["activity", TYPE, activity_id, "businessDay"];
    let day = state.get_i64_or_zero(&day_path);
    let training = day == 0;
    let rng_path = ["act44side", activity_id, "rng"];
    let mut rng = ext_get(state, &rng_path)
        .and_then(|value| value.as_u64())
        .unwrap_or_else(|| seed(state, activity_id, day, now));

    let game = match (action, saved) {
        (Action::Next(RESULT), None) => return Ok(update),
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
                    return Ok(update);
                }
                Action::Next(requested) => {
                    let previous = game.state;
                    game.advance(&activity, requested, training, &mut rng)?;
                    if previous != RESULT && game.state == RESULT {
                        let path = ["activity", TYPE, activity_id, "milestone", "point"];
                        let points = state.get_i64_or_zero(&path);
                        state.set_i64(&path, points.saturating_add(game.income()))?;
                        settle_activity_medals(state, package, now, ActivityScope::Informant)?;
                    }
                }
                Action::Select(index) => game.select(&activity, index, training, &mut rng)?,
                Action::Insight => game.use_insight(&activity)?,
            }
            game
        }
    };
    state.set_value(
        &game_path,
        serde_json::to_value(game).map_err(invalid_game)?,
    )?;
    ext_set(state, &rng_path, json!(rng))?;
    Ok(update)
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

fn spend_rumors(state: &mut PlayerState, id: &str, activity: &Activity) -> RuleResult {
    let tokens = currency_count(state, id, &activity.token_id, "informantPt");
    RuleError::reject_if(tokens < activity.token_cost, "闲言碎语不足")?;
    let remaining = tokens - activity.token_cost;
    state.set_i64(&["activity", TYPE, id, "informantPt"], remaining)?;
    state.inventory_set(&activity.token_id, remaining)?;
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
        .unwrap_or_else(|| {
            ShopCoin::new(shop, ["activity", TYPE, activity_id, "coin"]).balance(state)
        })
        .max(0)
}

pub(crate) fn grant_currency(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
    let item = reward.id.as_str();
    for id in [ORIGINAL, RERUN] {
        if let Some((shop, coin)) = shop_currency(id).filter(|(_, coin)| *coin == item) {
            let amount = currency_balance(state, id, coin, shop).saturating_add(reward.count);
            state.inventory_set(coin, amount)?;
            ShopCoin::new(shop, ["activity", TYPE, id, "coin"]).write(state, amount)?;
            return Ok(true);
        }
    }
    let id = match item {
        "act44side_token_information" => ORIGINAL,
        "act44side_token_information_rep_1" => RERUN,
        _ => return Ok(false),
    };
    let amount = currency_count(state, id, item, "informantPt").saturating_add(reward.count);
    state.inventory_set(item, amount)?;
    state.set_i64(&["activity", TYPE, id, "informantPt"], amount)?;
    Ok(true)
}

pub(crate) fn replicate_reward(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    if activity_id == RERUN && reward.item_type == "FURN" {
        dtnext_rules_core::reward::replicate_furniture(state, package, activity_id, reward)
    } else {
        Ok(vec![reward.clone()])
    }
}

pub use crate::activities::shared::milestone::Claim;

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestone_id: Option<&str>,
) -> RuleResult<Claim> {
    let activity = content::load(package, activity_id)?;
    if !activity.window.allows(ActivityPeriod::Claim, now) || !passed(state, MAIN_ENTRY) {
        return Err(RuleError::bad_request("成交回馈未开放"));
    }
    let points = milestone_points(state, activity_id).unwrap_or(0);
    RuleError::reject_if(!milestone::request_reachable(&activity.milestones, milestone_id, points), "奖励档位不存在或宝物袋不足")?;
    let got_path = ["activity", TYPE, activity_id, "milestone", "got"];
    let got = milestone::claimed(state, &got_path).map_err(invalid_game)?;
    milestone::grant_reached(
        state,
        package,
        now,
        &got_path,
        got,
        activity.milestones,
        |key| milestone_id.is_none_or(|id| id == key),
        points,
        |state, _, reward| replicate_reward(state, package, activity_id, &reward),
    )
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

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act44side::{MAIN_ENTRY, ORIGINAL, RERUN};

    pub(crate) fn is_edition(id: &str) -> bool {
        matches!(id, ORIGINAL | RERUN)
    }

    pub(crate) fn entry_unlocked(state: &mut PlayerState) -> bool {
        stage_cleared(state, MAIN_ENTRY)
    }

    pub fn refresh_informant(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        let edition = some_or!(crate::act44side::edition_at(pkg, now, true), return Ok(()));
        if !entry_unlocked(state) {
            return Ok(());
        }
        stage_clear::ClearRule::Informant.apply(state, pkg, edition, None)
    }

    pub(crate) fn record_informant_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage_id: &str,
        rank: i64,
    ) -> RuleResult {
        if rank < 2 || !crate::act44side::stage_belongs(stage_id) || !entry_unlocked(state) {
            return Ok(());
        }
        let edition = some_or!(crate::act44side::edition_at(pkg, started_at, false), return Ok(()));
        stage_clear::ClearRule::Informant.apply(state, pkg, edition, Some((stage_id, rank)))
    }

    pub(crate) fn claim_open(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        activity_id: &str,
    ) -> bool {
        entry_unlocked(state) && crate::act44side::edition_at(pkg, now, true) == Some(activity_id)
    }
}
