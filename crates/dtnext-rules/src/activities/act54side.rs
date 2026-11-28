//! 「月行水上」的塔罗牌盒、固定牌阵和日常占卜。

use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::RuleError;
use crate::battle::{self, StandardBattleStage, seeded_stage_drop};
use crate::grant::{RewardBundle, grant_rewards_with_chars};
use crate::random::next_u64;
use crate::reset::latest_game_day_start;

mod drops;
pub(crate) use drops::adjust_drops;

const TABLE: &str = "activity_table";
const TYPE: &str = "TYPE_ACT54SIDE";
pub(crate) const ID: &str = "act54side";
pub(crate) const SHOP: &str = "shop_act54side";
pub(crate) const COIN: &str = "act54side_token_tape";
const MAIN_ENTRY: &str = "main_01-10";
const STAGE_PREFIX: &str = "act54side_";
const FAVOR: [&str; 4] = [
    "char_4217_makoto",
    "char_4218_aigis",
    "char_4219_yukari",
    "char_4220_kormr",
];
const LOCKED: i64 = 0;
const CARD_UNLOCKED: i64 = 1;
const CARD_GAINED: i64 = 2;
const GAINABLE: i64 = 1;
const READY: i64 = 2;
const COMPLETE: i64 = 3;
const REWARD_AVAILABLE: i64 = 1;
const REWARD_CLAIMED: i64 = 2;

const SAVE: [&str; 3] = ["activity", TYPE, ID];
pub(crate) const COIN_PATH: [&str; 4] = ["activity", TYPE, ID, "coin"];
const SHOP_COIN: [&str; 3] = ["tshop", SHOP, "coin"];

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with(STAGE_PREFIX)
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    let valid = package.record("stage_table", "StageValidInfo", stage);
    valid.is_some_and(|row| {
        matches!((row.i64("StartTs"), row.i64("EndTs")),
            (Some(start), Some(end)) if (start..=end).contains(&now))
    })
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    cleared(state, MAIN_ENTRY)
}

pub(crate) fn rewarding(package: &Package, now: i64) -> bool {
    package.record(TABLE, "BasicInfo", ID).is_some_and(|row| {
        matches!((row.i64("StartTime"), row.i64("RewardEndTime")),
            (Some(start), Some(end)) if (start..=end).contains(&now))
    })
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    FAVOR.contains(&char_id) && stage_open(package, stage, started_at)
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
    let shop = state.get_i64(&SHOP_COIN);
    let activity = state.get_i64(&COIN_PATH);
    // 早期实现将旧磁带发进通用仓库。迁入活动余额后移除原库存。
    let legacy = state.inventory_count(COIN).max(0);
    let balance = shop
        .or(activity)
        .unwrap_or(0)
        .checked_add(legacy)
        .and_then(|balance| balance.checked_add(count))
        .filter(|&balance| balance >= 0)
        .ok_or_else(|| RuleError::internal("校园商店余额无效"))?;
    if !state.contains(&["tshop", SHOP]) {
        state.set_value(&["tshop", SHOP], json!({"info": [], "progressInfo": {}}))?;
    }
    state.set_i64(&SHOP_COIN, balance)?;
    if activity.is_some() {
        state.set_i64(&COIN_PATH, balance)?;
    }
    if legacy > 0 {
        state.remove_value_with_delta(&["inventory", COIN])?;
    }
    Ok(())
}

struct Activity<'a> {
    start: i64,
    reward_end: i64,
    entry: &'a str,
    drop_zone: &'a str,
    cards: BTreeMap<&'a str, &'a str>,
    spreads: BTreeMap<&'a str, Spread<'a>>,
    final_reward: RewardBundle,
}

struct Spread<'a> {
    order: i64,
    stage: Option<&'a str>,
    previous: Option<&'a str>,
    repeatable: bool,
    slots: usize,
    rewards: Vec<RewardBundle>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct Progress {
    card_map: BTreeMap<String, i64>,
    spreads: BTreeMap<String, SpreadProgress>,
    coin: i64,
    favor_list: Vec<String>,
    outer_open: bool,
    reward_state: i64,
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default)]
struct SpreadProgress {
    state: i64,
    cards: Vec<Value>,
}

#[derive(Clone, Debug, Default)]
pub struct Update {
    pub changed: bool,
    pub push: Vec<Value>,
}

fn records(list: List<'_>) -> impl Iterator<Item = Record<'_>> {
    (0..list.len()).filter_map(move |index| list.table(index))
}

fn config(package: &Package) -> Option<Activity<'_>> {
    let basic = package.record(TABLE, "BasicInfo", ID)?;
    let row = package
        .root_record(TABLE, "clz_Torappu_ActivityTable")?
        .table("Activity")?
        .list("TypeAct54SideData")?;
    let row = records(row)
        .find(|entry| entry.str("Key") == Some(ID))?
        .table("Value")?;
    let constants = row.table("ConstData")?;
    let entry = constants.str("DivinationUnlockStageId")?;
    let drop_zone = package
        .record("stage_table", "Stages", entry)?
        .str("ZoneId")?;
    let cards: BTreeMap<_, _> = records(row.list("Cards")?)
        .map(|entry| {
            let card = entry.table("Value")?;
            Some((entry.str("Key")?, card.str("UnlockStageId")?))
        })
        .collect::<Option<_>>()?;
    let spreads: BTreeMap<_, _> = records(row.list("Spreads")?)
        .map(|entry| {
            let spread = entry.table("Value")?;
            let slots = spread.list("SpreadInfoList")?.len();
            let repeatable = spread.i64("AvailTimesDivination")? == -1;
            Some((
                entry.str("Key")?,
                Spread {
                    slots,
                    repeatable,
                    order: spread.i64("SortId")?,
                    stage: spread
                        .str("UnlockStageId")
                        .filter(|value| !value.is_empty()),
                    previous: spread
                        .str("UnlockSpreadId")
                        .filter(|value| !value.is_empty()),
                    rewards: spread
                        .list("Rewards")
                        .map(|list| RewardBundle::from_list(package, list))
                        .unwrap_or_default(),
                },
            ))
        })
        .collect::<Option<_>>()?;
    let final_reward = RewardBundle::from_record(package, constants.table("FinalReward")?);
    let start = basic.i64("StartTime")?;
    let end = basic.i64("EndTime")?;
    let reward_end = basic.i64("RewardEndTime")?;
    if cards.is_empty()
        || !spreads.values().any(|spread| !spread.repeatable)
        || spreads
            .values()
            .any(|spread| spread.slots == 0 || spread.slots > cards.len())
        || final_reward.id.is_empty()
        || final_reward.count <= 0
        || start > end
        || end > reward_end
    {
        return None;
    }
    Some(Activity {
        start,
        reward_end,
        entry,
        drop_zone,
        cards,
        spreads,
        final_reward,
    })
}

fn cleared(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or_default()
        >= 2
}

fn load(saved: Option<&Value>) -> Result<Progress, RuleError> {
    match saved.filter(|value| !value.is_null()) {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|error| RuleError::internal(format!("今日答案存档无效：{error}"))),
        None => Ok(Progress::default()),
    }
}

fn push(events: &mut Vec<Value>, path: &str, payload: Value) {
    events.push(json!({"path": path, "payload": payload}));
}

fn refresh_progress(
    progress: &mut Progress,
    state: &mut PlayerState,
    activity: &Activity<'_>,
    now: i64,
    events: &mut Vec<Value>,
) {
    if !progress.outer_open && entered(state) && cleared(state, activity.entry) {
        progress.outer_open = true;
        push(events, "act54sideOuterOpen", json!({"actId": ID}));
    }
    let mut unlocked = Vec::new();
    for (&id, &stage) in &activity.cards {
        let card = progress.card_map.entry(id.to_owned()).or_insert(LOCKED);
        if progress.outer_open && *card == LOCKED && cleared(state, stage) {
            *card = CARD_UNLOCKED;
            unlocked.push(id);
        }
    }
    if !unlocked.is_empty() {
        push(
            events,
            "act54sideNewCardUnlock",
            json!({"actId": ID, "cards": unlocked}),
        );
    }
    refresh_spreads(progress, state, activity, now, events);
}

fn refresh_spreads(
    progress: &mut Progress,
    state: &mut PlayerState,
    activity: &Activity<'_>,
    now: i64,
    events: &mut Vec<Value>,
) {
    let day = latest_game_day_start(now);
    let elapsed_days = (day - latest_game_day_start(activity.start)) / 86_400;
    let all_revealed = activity
        .spreads
        .iter()
        .filter(|(_, spread)| !spread.repeatable)
        .all(|(id, _)| {
            progress
                .spreads
                .get(*id)
                .is_some_and(|saved| saved.state == COMPLETE)
        });
    for (&id, spread) in &activity.spreads {
        let previous_revealed = spread.previous.is_none_or(|previous| {
            progress
                .spreads
                .get(previous)
                .is_some_and(|saved| saved.state == COMPLETE)
        });
        let stage_cleared = spread.stage.is_none_or(|stage| cleared(state, stage));
        let saved = progress.spreads.entry(id.to_owned()).or_default();
        if saved.state == COMPLETE {
            continue;
        }
        let next = if !progress.outer_open || !previous_revealed || !stage_cleared {
            LOCKED
        } else if spread.repeatable && all_revealed {
            READY
        } else if spread.repeatable || elapsed_days < spread.order - 1 {
            LOCKED
        } else if saved.cards.len() >= spread.slots {
            READY
        } else {
            GAINABLE
        };
        if next == READY && saved.state < READY && !spread.repeatable {
            push(
                events,
                "act54sideSpreadCollected",
                json!({"actId": ID, "spreadId": id}),
            );
        }
        saved.state = next;
    }
    if progress.reward_state != REWARD_CLAIMED {
        progress.reward_state = if all_revealed {
            REWARD_AVAILABLE
        } else {
            LOCKED
        };
    }
}

fn save(
    state: &mut PlayerState,
    previous: Option<Value>,
    progress: Progress,
    push: Vec<Value>,
) -> Result<Update, RuleError> {
    let value = serde_json::to_value(progress)
        .map_err(|error| RuleError::internal(format!("今日答案存档编码失败：{error}")))?;
    Ok(Update {
        changed: previous.as_ref() != Some(&value) && state.set_value(&SAVE, value)?,
        push,
    })
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    cleared_stage: Option<&str>,
) -> Result<Update, RuleError> {
    let Some(activity) = config(package).filter(|act| (act.start..=act.reward_end).contains(&now))
    else {
        return Ok(Update::default());
    };
    if cleared_stage.is_some_and(|stage| stage != activity.entry && stage != MAIN_ENTRY) {
        return Ok(Update::default());
    }
    if !entered(state) {
        return Ok(Update::default());
    }
    let before = state.version();
    if cleared_stage.is_none() {
        // 同步时补建活动起点和新开放的 EX 起点。
        for id in [activity.entry, "act54side_ex01"] {
            let path = ["dungeon", "stages", id];
            if state.contains(&path) {
                continue;
            }
            if let Some((stage, _)) = battle::resolve_player_stage_at(state, package, id, now) {
                if battle::stage_conditions_satisfied(state, &stage.unlock_conditions) {
                    state.set_value(&path, battle::default_stage_state(id))?;
                }
            }
        }
    }
    let previous = state.get(&SAVE);
    let mut progress = load(previous.as_ref())?;
    if progress.favor_list.is_empty() {
        progress.favor_list = FAVOR.iter().map(|id| (*id).to_owned()).collect();
    }
    if let Some(balance) = state.get_i64(&SHOP_COIN) {
        progress.coin = balance;
    }
    let mut events = Vec::new();
    refresh_progress(&mut progress, state, &activity, now, &mut events);
    let mut update = save(state, previous, progress, events)?;
    sync_currency(state)?;
    crate::mission::refresh_act54side_missions(state, package, now)?;
    update.changed = before != state.version();
    Ok(update)
}

fn pick_card<'a>(pool: &mut Vec<&'a str>, seed: &mut u64) -> (&'a str, bool) {
    let index = (next_u64(seed) % pool.len() as u64) as usize;
    (pool.swap_remove(index), next_u64(seed) & 1 == 0)
}

pub(crate) fn battle_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    started_at: i64,
    stage: &StandardBattleStage,
    battle_id: &str,
    was_cleared: bool,
) -> Result<Update, RuleError> {
    if stage.stage_id == MAIN_ENTRY {
        return refresh(state, package, now, Some(MAIN_ENTRY));
    }
    if !stage_belongs(&stage.stage_id) || !stage_open(package, &stage.stage_id, started_at) {
        return Ok(Update::default());
    }
    let Some(activity) = config(package).filter(|act| (act.start..=act.reward_end).contains(&now))
    else {
        return Ok(Update::default());
    };
    if stage.zone_id != activity.drop_zone || stage.ap_cost <= 0 {
        return Ok(Update::default());
    }
    let previous = state.get(&SAVE);
    let mut progress = load(previous.as_ref())?;
    let mut events = Vec::new();
    refresh_progress(&mut progress, state, &activity, now, &mut events);
    if was_cleared {
        let spread_id = activity
            .spreads
            .iter()
            .filter(|(id, _)| {
                progress
                    .spreads
                    .get(**id)
                    .is_some_and(|saved| saved.state == GAINABLE)
            })
            .min_by_key(|(_, spread)| spread.order)
            .map(|(&id, _)| id);
        if let Some(spread) = spread_id.and_then(|id| progress.spreads.get_mut(id)) {
            let unlocked: Vec<_> = activity
                .cards
                .keys()
                .copied()
                .filter(|id| {
                    progress
                        .card_map
                        .get(*id)
                        .is_some_and(|value| *value >= CARD_UNLOCKED)
                })
                .collect();
            let mut pool: Vec<_> = unlocked
                .iter()
                .copied()
                .filter(|id| {
                    !spread
                        .cards
                        .iter()
                        .any(|card| card.get("id").and_then(Value::as_str) == Some(*id))
                })
                .collect();
            // SR-1 只开放两种牌，首阵有三槽，牌种用尽后仍允许填满。
            if pool.is_empty() {
                pool = unlocked;
            }
            let mut seed = seeded_stage_drop(battle_id, &stage.stage_id, usize::MAX);
            // 内容包未给掉率，每次符合条件的重复通关取 50%。
            if !pool.is_empty() && next_u64(&mut seed) & 1 == 0 {
                let (id, upright) = pick_card(&mut pool, &mut seed);
                progress.card_map.insert(id.to_owned(), CARD_GAINED);
                push(
                    &mut events,
                    "act54sideNewCardGet",
                    json!({"actId": ID, "cardId": id}),
                );
                spread
                    .cards
                    .push(json!({"id": id, "upright": i64::from(upright)}));
                refresh_spreads(&mut progress, state, &activity, now, &mut events);
            }
        }
    }
    save(state, previous, progress, events)
}

#[derive(Clone, Copy)]
pub enum Action<'a> {
    Reading(&'a str),
    GetFinalReward,
}

#[derive(Default)]
pub struct Outcome {
    pub rewards: Vec<Value>,
    pub push: Vec<Value>,
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    action: Action<'_>,
    mut seed: u64,
) -> Result<Outcome, RuleError> {
    if activity_id != ID {
        return Err(RuleError::bad_request("未知的今日答案活动"));
    }
    let activity = config(package).ok_or_else(|| RuleError::internal("今日答案内容不可用"))?;
    if !(activity.start..=activity.reward_end).contains(&now) {
        return Err(RuleError::bad_request("今日答案活动尚未开放或已结束"));
    }
    let previous = state.get(&SAVE);
    let mut progress = load(previous.as_ref())?;
    let mut events = Vec::new();
    refresh_progress(&mut progress, state, &activity, now, &mut events);
    if !progress.outer_open {
        return Err(RuleError::bad_request("今日答案尚未解锁"));
    }
    let rewards = match action {
        Action::Reading(id) => {
            let spread = activity
                .spreads
                .get(id)
                .ok_or_else(|| RuleError::bad_request("未知的牌阵"))?;
            let saved = progress.spreads.get_mut(id).expect("configured spread");
            if !spread.repeatable && saved.state == COMPLETE {
                return Ok(Outcome::default());
            }
            if saved.state < READY {
                return Err(RuleError::bad_request("牌阵尚未满足揭示条件"));
            }
            if spread.repeatable {
                let mut pool: Vec<_> = activity
                    .cards
                    .keys()
                    .copied()
                    .filter(|id| {
                        progress
                            .card_map
                            .get(*id)
                            .is_some_and(|value| *value >= CARD_UNLOCKED)
                    })
                    .collect();
                if pool.len() < spread.slots {
                    return Err(RuleError::bad_request("可用于占卜的塔罗牌不足"));
                }
                saved.cards = (0..spread.slots)
                    .map(|_| {
                        let (id, upright) = pick_card(&mut pool, &mut seed);
                        json!({"id": id, "upright": i64::from(upright)})
                    })
                    .collect();
            } else {
                saved.state = COMPLETE;
            }
            &spread.rewards
        }
        Action::GetFinalReward => {
            if progress.reward_state == REWARD_CLAIMED {
                return Ok(Outcome::default());
            }
            if progress.reward_state != REWARD_AVAILABLE {
                return Err(RuleError::bad_request("完成全部固定牌阵后才可领奖"));
            }
            progress.reward_state = REWARD_CLAIMED;
            std::slice::from_ref(&activity.final_reward)
        }
    };
    let granted = grant_rewards_with_chars(state, package, now, rewards)?;
    refresh_spreads(&mut progress, state, &activity, now, &mut events);
    let update = save(state, previous, progress, events)?;
    Ok(Outcome {
        rewards: granted.reward_items,
        push: update.push,
    })
}
