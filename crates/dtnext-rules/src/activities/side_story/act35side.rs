//! 宝石铭刻的课程、结业进度与里程碑领奖。

mod content;
mod course;
mod processing;
mod shop;
mod stages;

pub(crate) use stages::{live_zone, player_stage_open, retro_stage, stage_open};

use crate::activities::shared::medals::{ActivityMedals, ActivityScope};
use dtnext_data::Package;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_remove, ext_write};
use crate::activities::shared::rewards::ActivityRewards;
use crate::RuleError;

use content::{Activity, Challenge, Milestone, ACTIVITY_TYPE};
use course::{Course, Phase};
use shop::ShopCounters;

const EXT: &str = "act35side";
pub(crate) const MEDAL_TEMPLATE: &str = "Act35SideFinishCarving";

pub enum Action<'a> {
    Create(&'a str),
    ToBuy,
    RefreshShop,
    BuyCard(i64),
    BuySlot,
    ToProcess,
    Process(&'a [String]),
    NextRound,
    Settle,
}

pub enum Outcome {
    Updated,
    Processed {
        score: i64,
        task_finished: bool,
        frames: Value,
    },
    Settled(Settlement),
}

pub struct Settlement {
    pub challenge_id: String,
    pub score: i64,
    pub old_round: i64,
    pub new_round: i64,
    pub point_stage: i64,
    pub point_round: i64,
    pub point_before: i64,
    pub point_after: i64,
    pub unlocked: Vec<String>,
}

pub struct Claim {
    pub milestone_list: Vec<String>,
    pub items: Vec<Value>,
}

#[derive(Serialize, Deserialize)]
struct RunState {
    rng: u64,
    shop: ShopCounters,
}

impl RunState {
    fn new(uid: &str, activity_id: &str, challenge_id: &str, now: i64) -> Self {
        let rng = [uid, activity_id, challenge_id]
            .into_iter()
            .fold(now as u64, |hash, part| {
                part.bytes()
                    .fold(crate::random::splitmix64(hash), |hash, byte| {
                        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
                    })
            });
        Self {
            rng,
            shop: ShopCounters::default(),
        }
    }
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    package
        .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id)
        .and_then(|row| package.enum_name("enum__Torappu_ActivityType", row.i64("Type")?))
        == Some(ACTIVITY_TYPE)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    battle: Option<(&str, i64)>,
) -> Result<Option<String>, RuleError> {
    if battle.is_some_and(|(stage, _)| !stage.starts_with("act35side_")) {
        return Ok(None);
    }
    let Some(activity) = content::active(package, now)? else {
        return Ok(None);
    };
    if battle.is_some_and(|(stage, _)| {
        stage != activity.entry_requirement && stage != activity.campaign_stage
    }) {
        return Ok(None);
    }
    let id = &activity.id;
    let (was_unlocked, unlocked) = refresh_courses(state, &activity, now, battle.is_none())?;
    if let Some((stage, kills)) = battle {
        if stage == activity.campaign_stage && now <= activity.end_ts && kills > 0 {
            let path = ["activity", ACTIVITY_TYPE, id, "campaignCnt"];
            let best = state.get_i64(&path).unwrap_or(0);
            state.set_value(
                &path,
                json!(best.max(kills.min(activity.campaign_enemy_count))),
            )?;
        }
        return Ok(
            (stage == activity.entry_requirement && !was_unlocked && !unlocked.is_empty())
                .then(|| id.clone()),
        );
    }
    if now > activity.end_ts {
        if let Some(course) = read_course(state, id)? {
            settle(state, package, now, &activity, course)?;
        }
    }
    Ok(None)
}

pub fn apply(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    uid: &str,
    activity_id: &str,
    action: Action<'_>,
) -> Result<Outcome, RuleError> {
    let activity = content::load(package, activity_id)?;
    let deadline = if matches!(action, Action::Settle) {
        activity.reward_end_ts
    } else {
        activity.end_ts
    };
    if !(activity.start_ts..=deadline).contains(&now) || !entry_unlocked(state, &activity) {
        return Err(RuleError::bad_request("宝石铭刻尚未开放"));
    }
    if matches!(action, Action::Settle) {
        // 结算在写入最新通关记录后一次性收集定时和前置解锁。
        initialize(state, &activity)?;
    } else {
        refresh_courses(state, &activity, now, true)?;
    }

    let saved = read_course(state, activity_id)?;
    let path = ["activity", ACTIVITY_TYPE, activity_id, "carving"];
    let private = [EXT, activity_id];
    if let Action::Create(challenge_id) = action {
        if state.get_i64(&[
            "activity",
            ACTIVITY_TYPE,
            activity_id,
            "unlock",
            challenge_id,
        ]) != Some(1)
        {
            return Err(RuleError::bad_request("铭刻课程尚未解锁"));
        }
        if let Some(course) = saved {
            return if course.id == challenge_id {
                Ok(Outcome::Updated)
            } else {
                Err(RuleError::bad_request("请先结算正在进行的课程"))
            };
        }
        challenge(&activity, challenge_id)?;
        let mut run = RunState::new(uid, activity_id, challenge_id, now);
        let course = Course::start(&activity, challenge_id, &mut run.rng)?;
        state.set_value(&path, serde_json::to_value(&course)?)?;
        ext_write(state, &private, &run)?;
        return Ok(Outcome::Updated);
    }

    let mut course = saved.ok_or_else(|| RuleError::bad_request("没有正在进行的铭刻课程"))?;
    let challenge = challenge(&activity, &course.id)?;
    if matches!(action, Action::Settle) {
        return settle(state, package, now, &activity, course).map(Outcome::Settled);
    }
    let mut run = ext_get(state, &private)
        .map(decode)
        .transpose()?
        .unwrap_or_else(|| {
            let mut run = RunState::new(uid, activity_id, &course.id, now);
            run.shop = ShopCounters::resume(&course.shop, &course.id, course.round);
            run
        });
    let mut outcome = Outcome::Updated;
    match action {
        Action::ToBuy => {
            if !course.in_phase(Phase::Buy) {
                course.require(Phase::Info)?;
                course.state = Phase::Buy as i64;
            }
        }
        Action::RefreshShop => {
            course.require(Phase::Buy)?;
            course.shop.refresh(
                &activity,
                &course.id,
                course.round,
                course.slot_cnt,
                &course.card,
                &mut run.rng,
                &mut run.shop,
            )?;
        }
        Action::BuyCard(slot) => {
            course.require(Phase::Buy)?;
            course.shop.buy_card(
                &activity,
                &course.id,
                course.round,
                &mut course.card,
                slot,
                &mut run.shop,
            )?;
        }
        Action::BuySlot => {
            course.require(Phase::Buy)?;
            if course.slot_cnt >= activity.max_slots {
                return Err(RuleError::bad_request("操作台已达到槽位上限"));
            }
            course.shop.buy_slot(&mut course.slot_cnt)?;
        }
        Action::ToProcess => {
            if !course.in_phase(Phase::Process) {
                course.require(Phase::Buy)?;
                if course.shop.free_card_cnt > 0 {
                    return Err(RuleError::bad_request("请先用完免费工艺次数"));
                }
                course.state = Phase::Process as i64;
            }
        }
        Action::Process(cards) => {
            let (output, task_finished) = course.process(&activity, challenge, cards)?;
            for id in cards.iter().filter(|id| !course.card.contains_key(*id)) {
                state.remove_value_with_delta(&[
                    "activity",
                    ACTIVITY_TYPE,
                    activity_id,
                    "carving",
                    "card",
                    id,
                ])?;
            }
            outcome = Outcome::Processed {
                score: output.score,
                task_finished,
                frames: serde_json::to_value(&output.frames)?,
            };
        }
        Action::NextRound => {
            let removed = course.next_round(&activity, challenge, &mut run.rng)?;
            for id in &removed {
                state.remove_value_with_delta(&[
                    "activity",
                    ACTIVITY_TYPE,
                    activity_id,
                    "carving",
                    "material",
                    id,
                ])?;
            }
            run.shop = ShopCounters::default();
        }
        Action::Create(_) | Action::Settle => unreachable!(),
    }

    state.set_value(&path, serde_json::to_value(&course)?)?;
    ext_write(state, &private, &run)?;
    Ok(outcome)
}

fn initialize(state: &mut PlayerState, activity: &Activity) -> Result<(), RuleError> {
    let base = ["activity", ACTIVITY_TYPE, &activity.id];
    for (field, initial) in [
        ("carving", Value::Null),
        ("unlock", json!({})),
        ("record", json!({})),
        ("milestone", json!({"point":0,"got":[]})),
        ("campaignCnt", json!(0)),
        ("coin", json!(0)),
        ("favorList", json!([])),
    ] {
        let path = [base[0], base[1], base[2], field];
        if state.get(&path).is_none() {
            state.set_value(&path, initial)?;
        }
    }
    Ok(())
}

fn refresh_courses(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    notify_entry: bool,
) -> Result<(bool, Vec<String>), RuleError> {
    let previous = state.get(&["activity", ACTIVITY_TYPE, &activity.id, "unlock"]);
    let baseline = previous.as_ref().and_then(Value::as_object);
    let was_unlocked = baseline.is_some_and(|map| !map.is_empty());
    initialize(state, activity)?;
    let unlocked = unlock_courses(state, activity, now)?;
    if !unlocked.is_empty() {
        if was_unlocked {
            crate::system_push::enqueue(state, "act35sideUnlockChallenge",
                json!({"actId":activity.id,"unlock":unlocked}))?;
        } else if notify_entry && baseline.is_some() {
            crate::system_push::enqueue(state, "act35sideUnlockCarving", json!({"actId":activity.id}))?;
        }
    }
    Ok((was_unlocked, unlocked))
}

fn unlock_courses(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    if now > activity.end_ts || !entry_unlocked(state, activity) {
        return Ok(Vec::new());
    }
    let mut unlocked = Vec::new();
    for (id, challenge) in &activity.challenges {
        let path = ["activity", ACTIVITY_TYPE, &activity.id, "unlock", id];
        if now >= challenge.open_time
            && state.get_i64(&path) != Some(1)
            && (activity.is_replicate
                || challenge.prerequisite.as_ref().is_none_or(|pre| {
                    record(state, &activity.id, pre) >= activity.challenges[pre].pass_round
                }))
        {
            state.set_value(&path, json!(1))?;
            unlocked.push(id.clone());
        }
    }
    Ok(unlocked)
}

fn entry_unlocked(state: &mut PlayerState, activity: &Activity) -> bool {
    state
        .get_i64(&["dungeon", "stages", &activity.entry_requirement, "state"])
        .unwrap_or(0)
        >= 2
}

fn record(state: &mut PlayerState, activity_id: &str, challenge_id: &str) -> i64 {
    state
        .get_i64(&[
            "activity",
            ACTIVITY_TYPE,
            activity_id,
            "record",
            challenge_id,
        ])
        .unwrap_or(0)
        .max(0)
}

fn challenge<'a>(activity: &'a Activity, id: &str) -> Result<&'a Challenge, RuleError> {
    activity
        .challenges
        .get(id)
        .ok_or_else(|| RuleError::bad_request("未知的铭刻课程"))
}

fn read_course(state: &mut PlayerState, activity_id: &str) -> Result<Option<Course>, RuleError> {
    state
        .get(&["activity", ACTIVITY_TYPE, activity_id, "carving"])
        .filter(|value| !value.is_null())
        .map(decode)
        .transpose()
}

fn settle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &Activity,
    course: Course,
) -> Result<Settlement, RuleError> {
    let activity_id = &activity.id;
    let challenge = challenge(activity, &course.id)?;
    let old_round = record(state, activity_id, &course.id);
    let new_round = old_round.max(course.passed_rounds(activity, challenge)?);
    let cleared = old_round < challenge.pass_round && new_round >= challenge.pass_round;
    let point_stage = if cleared {
        challenge.first_clear_points
    } else {
        0
    };
    let point_round: i64 = if new_round > old_round {
        round_experience(package, old_round, new_round)?
    } else {
        0
    };
    let path = ["activity", ACTIVITY_TYPE, activity_id, "milestone", "point"];
    let point_before = state.get_i64(&path).unwrap_or(0);
    let point_after = point_before
        .checked_add(point_stage)
        .and_then(|value| value.checked_add(point_round))
        .filter(|&value| i32::try_from(value).is_ok())
        .ok_or_else(|| RuleError::internal("宝石铭刻结课经验超过客户端字段范围"))?;
    if new_round > old_round {
        state.set_value(
            &["activity", ACTIVITY_TYPE, activity_id, "record", &course.id],
            json!(new_round),
        )?;
        state.set_value(&path, json!(point_after))?;
    }
    state.set_value(
        &["activity", ACTIVITY_TYPE, activity_id, "carving"],
        Value::Null,
    )?;
    ext_remove(state, &[EXT, activity_id])?;
    let unlocked = unlock_courses(state, activity, now)?;
    if cleared {
        state.settle_activity_medals(package, now, ActivityScope::Carving)?;
    }
    Ok(Settlement {
        challenge_id: course.id,
        score: course.score,
        old_round,
        new_round,
        point_stage,
        point_round,
        point_before,
        point_after,
        unlocked,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RoundExperience {
    bands: Vec<ExperienceBand>,
    later_round_points: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExperienceBand {
    through_round: i64,
    points: i64,
}

fn decode_round_experience(bytes: &[u8]) -> Result<RoundExperience, RuleError> {
    let data: RoundExperience = dtnext_json::from_slice(bytes)
        .map_err(|err| RuleError::internal(format!("invalid carving-round-experience: {err}")))?;
    let points_valid = |points: i64| points >= 0 && i32::try_from(points).is_ok();
    let mut previous = 0;
    if data.bands.is_empty()
        || !points_valid(data.later_round_points)
        || data.bands.iter().any(|band| {
            let valid = band.through_round > previous && points_valid(band.points);
            previous = band.through_round;
            !valid
        })
    {
        return Err(RuleError::internal("invalid carving-round-experience bands"));
    }
    Ok(data)
}

fn round_experience(package: &Package, old: i64, new: i64) -> Result<i64, RuleError> {
    const BASELINE: &[u8] = include_bytes!("../../../../../data/rule-data/carving-round-experience.json");
    let rules = package.cached_projection(|| {
        decode_round_experience(package.rule_data("carving-round-experience").unwrap_or(BASELINE))
    });
    let rules = rules.as_ref().as_ref().map_err(Clone::clone)?;
    let mut cursor = old;
    let mut total = 0i64;
    let overflow = || RuleError::internal("宝石铭刻轮次经验超过客户端字段范围");
    for band in &rules.bands {
        let through = band.through_round.min(new);
        if through > cursor {
            total = (through - cursor)
                .checked_mul(band.points)
                .and_then(|points| total.checked_add(points))
                .ok_or_else(overflow)?;
            cursor = through;
        }
    }
    (new - cursor)
        .checked_mul(rules.later_round_points)
        .and_then(|points| total.checked_add(points))
        .filter(|&points| i32::try_from(points).is_ok())
        .ok_or_else(overflow)
}

pub(crate) fn cleared_courses(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
) -> Option<i64> {
    let count = |state: &mut PlayerState, id| {
        let records = state.get(&["activity", ACTIVITY_TYPE, id, "record"])?;
        content::passed_courses(package, id, records.as_object()?)
    };
    let current = count(state, activity_id);
    if activity_id == "act35sre" {
        current.max(count(state, "act35side"))
    } else {
        current
    }
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    milestone_id: Option<&str>,
) -> Result<Claim, RuleError> {
    let activity = content::load(package, activity_id)?;
    if !(activity.start_ts..=activity.reward_end_ts).contains(&now)
        || !entry_unlocked(state, &activity)
    {
        return Err(RuleError::bad_request("宝石铭刻结业奖励尚未开放"));
    }
    initialize(state, &activity)?;
    if now > activity.end_ts {
        if let Some(course) = read_course(state, activity_id)? {
            settle(state, package, now, &activity, course)?;
        }
    }
    let got_path = ["activity", ACTIVITY_TYPE, activity_id, "milestone", "got"];
    let mut got = milestone_got(state, activity_id)?;
    let points = state
        .get_i64(&["activity", ACTIVITY_TYPE, activity_id, "milestone", "point"])
        .unwrap_or(0);
    if milestone_id.is_some_and(|id| {
        !activity
            .milestones
            .iter()
            .any(|row| row.id == id && row.points <= points)
    }) {
        return Err(RuleError::bad_request("结业奖励不存在或经验不足"));
    }
    let original_got = if activity.is_replicate {
        milestone_got(state, "act35side")?
    } else {
        Vec::new()
    };
    let mut milestone_list = Vec::new();
    let mut rewards = Vec::new();
    for row in activity.milestones {
        if row.points > points
            || got.contains(&row.id)
            || milestone_id.is_some_and(|id| id != row.id)
        {
            continue;
        }
        rewards.push(repeat_reward(&row, &original_got).unwrap_or(row.reward));
        milestone_list.push(row.id);
    }
    let items = state.grant_rewards_with_chars(package, now, &rewards)?.reward_items;
    if !milestone_list.is_empty() {
        got.extend(milestone_list.iter().cloned());
        state.set_value(&got_path, json!(got))?;
    }
    Ok(Claim {
        milestone_list,
        items,
    })
}

fn milestone_got(state: &mut PlayerState, activity_id: &str) -> Result<Vec<String>, RuleError> {
    state
        .get(&["activity", ACTIVITY_TYPE, activity_id, "milestone", "got"])
        .filter(|value| !value.is_null())
        .map(decode)
        .transpose()
        .map(Option::unwrap_or_default)
}

fn repeat_reward(milestone: &Milestone, original_got: &[String]) -> Option<RewardBundle> {
    if !original_got.contains(&milestone.id) {
        return None;
    }
    let count = match milestone.reward.id.as_str() {
        "furni_citizengarden_ceilingplant_01" => 65,
        "furni_citizengarden_sink_01" => 100,
        "furni_citizengarden_bench_01" | "furni_citizengarden_jewelcat_01" => 125,
        _ => return None,
    };
    Some(RewardBundle::new("REP_COIN", count, "REP_COIN"))
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T, RuleError> {
    serde_json::from_value(value)
        .map_err(|error| RuleError::internal(format!("宝石铭刻存档结构无效: {error}")))
}
