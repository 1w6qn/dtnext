//! 「月行水上」的塔罗牌盒、固定牌阵和日常占卜。

use std::collections::BTreeMap;

use dtnext_data::{List, Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::ext::{ext_get_i64, ext_set_i64};
use crate::grant::{grant_rewards_with_chars, RewardBundle};
use crate::random::next_u64;
use crate::reset::latest_game_day_start;
use crate::RuleError;

const TABLE: &str = "activity_table";
const TYPE: &str = "TYPE_ACT54SIDE";
const ID: &str = "act54side";
const MAIN_ENTRY: &str = "main_01-10";
const LOCKED: i64 = 0;
const CARD_UNLOCKED: i64 = 1;
const CARD_GAINED: i64 = 2;
const GAINABLE: i64 = 1;
const READY: i64 = 2;
const COMPLETE: i64 = 3;
const REWARD_AVAILABLE: i64 = 1;
const REWARD_CLAIMED: i64 = 2;

const SAVE: [&str; 3] = ["activity", TYPE, ID];
const LAST_READING_DAY: [&str; 2] = [ID, "lastReadingDay"];

struct Activity<'a> {
    start: i64,
    end: i64,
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
    pub saved: Option<Value>,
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
        end,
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
    if !progress.outer_open && cleared(state, MAIN_ENTRY) && cleared(state, activity.entry) {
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
    let last_reading = ext_get_i64(state, &LAST_READING_DAY);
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
        // 下一个固定牌阵在跨过游戏日后继续收集。日常占卜在最后一阵揭示后即开放。
        let next = if !progress.outer_open || !previous_revealed || !stage_cleared {
            LOCKED
        } else if spread.repeatable && all_revealed {
            READY
        } else if spread.repeatable
            || elapsed_days < spread.order - 1
            || last_reading.is_some_and(|last| last >= day)
        {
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
    let saved = if previous.as_ref() != Some(&value) {
        restore(state, &value)?;
        Some(value)
    } else {
        None
    };
    Ok(Update { saved, push })
}

pub fn restore(state: &mut PlayerState, value: &Value) -> Result<(), RuleError> {
    state.set_value(&SAVE, value.clone())?;
    Ok(())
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
    let previous = state.get(&SAVE);
    let mut progress = load(previous.as_ref())?;
    let mut events = Vec::new();
    refresh_progress(&mut progress, state, &activity, now, &mut events);
    save(state, previous, progress, events)
}

fn pick_card<'a>(pool: &mut Vec<&'a str>, seed: &mut u64) -> (&'a str, bool) {
    let index = (next_u64(seed) % pool.len() as u64) as usize;
    (pool.swap_remove(index), next_u64(seed) & 1 == 0)
}

pub(crate) fn battle_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &crate::battle::StandardBattleStage,
    battle_id: &str,
    was_cleared: bool,
) -> Result<Update, RuleError> {
    if stage.stage_id == MAIN_ENTRY {
        return refresh(state, package, now, Some(MAIN_ENTRY));
    }
    if !stage.stage_id.starts_with("act54side_") {
        return Ok(Update::default());
    }
    let Some(activity) = config(package).filter(|act| (act.start..=act.end).contains(&now)) else {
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
        if let Some((_, spread)) = progress
            .spreads
            .iter_mut()
            .find(|(_, value)| value.state == GAINABLE)
        {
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
            let mut seed = battle_id
                .bytes()
                .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                    (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
                });
            // 内容包未给掉率，私服使用每次有效通关二分之一概率。
            if !pool.is_empty() && next_u64(&mut seed) & 1 == 0 {
                let (id, upright) = pick_card(&mut pool, &mut seed);
                progress.card_map.insert(id.to_owned(), CARD_GAINED);
                push(
                    &mut events,
                    "act54sideNewCardGet",
                    json!({"actId": ID, "cardId": id}),
                );
                spread.cards.push(json!({"id": id, "upright": upright}));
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

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    action: Action<'_>,
    mut seed: u64,
) -> Result<Vec<Value>, RuleError> {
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
                return Ok(Vec::new());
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
                        json!({"id": id, "upright": upright})
                    })
                    .collect();
            } else {
                saved.state = COMPLETE;
                ext_set_i64(state, &LAST_READING_DAY, latest_game_day_start(now))?;
            }
            &spread.rewards
        }
        Action::GetFinalReward => {
            if progress.reward_state == REWARD_CLAIMED {
                return Ok(Vec::new());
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
    save(state, previous, progress, events)?;
    Ok(granted.reward_items)
}
