mod stage_content;
use stage_content::content;
mod course;
mod processing;
mod shop;
use stage_content::stages;

pub(crate) use stages::{live_zone, player_stage_open, stage_open};

use crate::activities::missions::StageMissionActivity;
use crate::activities::shared::currency::credit_shop_coin;
use crate::activities::shared::medals::ActivityScope;
use crate::battle::activity::{DropRound, Drops};
use crate::medal_progress::settle_activity_medals;
use crate::PlayerEdit;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use crate::ext::{ext_get, ext_remove, ext_write};
use crate::reward_claim::{self, Medals, Request};
use content::{Activity, Challenge, ACTIVITY_TYPE};
use course::{Course, Phase};
use shop::ShopCounters;

pub(crate) const ORIGINAL: &str = "act35side";
pub(crate) const RERUN: &str = "act35sre";
const STAGE_PREFIX: &str = "act35side_";
const EXT: &str = ORIGINAL;
const FAVOR: [&str; 4] = ["char_4058_pepe", "char_4138_narant", "char_4140_lasher", "char_4139_papyrs"];

pub(crate) fn stage_belongs(stage: &str) -> bool {
    stage.starts_with(STAGE_PREFIX)
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, now: i64, character: &str) -> bool {
    FAVOR.contains(&character) && stage_belongs(stage) && edition_at(package, now, false).is_some()
}

crate::activities::shared::currency::edition_shops! {
    grant_currency, sync_currency;
    [
        (ORIGINAL, "shop_act35side", "act35side_token_dust"),
        (RERUN, "shop_act35sre", "act35side_token_dust_rep_1"),
    ] => |state, edition, shop, _item, gain| credit_shop_coin(state, ACTIVITY_TYPE, edition, shop, gain)
}

pub(crate) fn edition_at(pkg: &Package, now: i64, rewards: bool) -> Option<&'static str> {
    dtnext_rules_core::activity::window::edition_at(pkg, now, rewards, [ORIGINAL, RERUN])
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    drops.authored_edition_currency(round, STAGE_PREFIX, CURRENCIES, || {
        edition_at(round.package, round.started_at, false)
    });
}

pub(crate) const MEDAL_TEMPLATE: &str = "Act35SideFinishCarving";

pub struct Create {
    pub activity_id: String,
    pub challenge_id: String,
}

pub struct ToBuy {
    pub activity_id: String,
}

pub struct RefreshShop {
    pub activity_id: String,
}

pub struct BuyCard {
    pub activity_id: String,
    pub slot: i64,
}

pub struct BuySlot {
    pub activity_id: String,
}

pub struct ToProcess {
    pub activity_id: String,
}

pub struct Process {
    pub activity_id: String,
    pub cards: Vec<String>,
}

pub struct NextRound {
    pub activity_id: String,
}

pub struct Settle {
    pub activity_id: String,
}

pub struct Processed {
    pub score: i64,
    pub is_task_finished: bool,
    pub frames: Value,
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
    pub push_message: Option<Vec<Value>>,
}

pub use crate::reward_claim::Claim;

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
                crate::random::fnv1a_from(crate::random::splitmix64(hash), &[part.as_bytes()])
            });
        Self {
            rng,
            shop: ShopCounters::default(),
        }
    }
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    package
        .activity_info(id)
        .and_then(|row| package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?))
        == Some(ACTIVITY_TYPE)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    battle: Option<(&str, i64)>,
) -> RuleResult<Option<String>> {
    if battle.is_none_or(|(stage, _)| stage == crate::MAIN_ENTRY) {
        StageMissionActivity::Carving.refresh(state, package, now)?;
    }
    if battle.is_some_and(|(stage, _)| !stage_belongs(stage)) {
        return Ok(None);
    }
    let activity = some_or!(content::active(package, now)?, return Ok(None));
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
            let best = state.get_i64_or_zero(&path);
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
            settle_course(state, package, now, &activity, course)?;
        }
    }
    Ok(None)
}

fn ready(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    settling: bool,
) -> RuleResult<Activity> {
    let activity = content::load(package, activity_id)?;
    let deadline = if settling { activity.reward_end_ts } else { activity.end_ts };
    if !(activity.start_ts..=deadline).contains(&now) || !entry_unlocked(state, &activity) {
        return Err(RuleError::bad_request("宝石铭刻尚未开放"));
    }
    if settling {
        initialize(state, &activity, now)?;
    } else {
        refresh_courses(state, &activity, now, true)?;
    }
    Ok(activity)
}

pub fn create(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Create,
    uid: &str,
) -> RuleResult {
    let state = player.state;
    let activity_id = command.activity_id.as_str();
    let challenge_id = command.challenge_id.as_str();
    let activity = ready(state, package, now, activity_id, false)?;
    let saved = read_course(state, activity_id)?;
    if state.get_i64(&["activity", ACTIVITY_TYPE, activity_id, "unlock", challenge_id]) != Some(1) {
        return Err(RuleError::bad_request("铭刻课程尚未解锁"));
    }
    if let Some(course) = saved {
        return RuleError::reject_if(course.id != challenge_id, "请先结算正在进行的课程");
    }
    let mut run = RunState::new(uid, activity_id, challenge_id, now);
    let course = Course::start(&activity, challenge_id, &mut run.rng)?;
    state.set_value(&["activity", ACTIVITY_TYPE, activity_id, "carving"], serde_json::to_value(&course)?)?;
    ext_write(state, &[EXT, activity_id], &run)?;
    Ok(())
}

pub fn settle(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Settle,
    _uid: &str,
) -> RuleResult<Settlement> {
    let state = player.state;
    let activity = ready(state, package, now, &command.activity_id, true)?;
    let course = read_course(state, &command.activity_id)?.or_bad_request("没有正在进行的铭刻课程")?;
    settle_course(state, package, now, &activity, course)
}

fn update_course<T>(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    uid: &str,
    activity_id: &str,
    edit: impl FnOnce(&mut PlayerState, &Activity, &Challenge, &mut Course, &mut RunState) -> RuleResult<T>,
) -> RuleResult<T> {
    let state = player.state;
    let activity = ready(state, package, now, activity_id, false)?;
    let mut course = read_course(state, activity_id)?.or_bad_request("没有正在进行的铭刻课程")?;
    let challenge = challenge(&activity, &course.id)?;
    let private = [EXT, activity_id];
    let mut run = ext_get(state, &private)
        .map(decode)
        .transpose()?
        .unwrap_or_else(|| {
            let mut run = RunState::new(uid, activity_id, &course.id, now);
            run.shop = ShopCounters::resume(&course.shop, &course.id, course.round);
            run
        });
    let result = edit(state, &activity, challenge, &mut course, &mut run)?;
    state.set_value(&["activity", ACTIVITY_TYPE, activity_id, "carving"], serde_json::to_value(&course)?)?;
    ext_write(state, &private, &run)?;
    Ok(result)
}

pub fn to_buy(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ToBuy,
    uid: &str,
) -> RuleResult {
    update_course(player, package, now, uid, &command.activity_id, |_, _, _, course, _| {
        if !course.in_phase(Phase::Buy) {
            course.require(Phase::Info)?;
            course.state = Phase::Buy as i64;
        }
        Ok(())
    })
}

pub fn refresh_shop(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: RefreshShop,
    uid: &str,
) -> RuleResult {
    update_course(player, package, now, uid, &command.activity_id, |_, activity, _, course, run| {
        course.require(Phase::Buy)?;
        course.shop.refresh(
            activity,
            &course.id,
            course.round,
            course.slot_cnt,
            &course.card,
            &mut run.rng,
            &mut run.shop,
        )
    })
}

pub fn buy_card(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: BuyCard,
    uid: &str,
) -> RuleResult {
    update_course(player, package, now, uid, &command.activity_id, |_, activity, _, course, run| {
        course.require(Phase::Buy)?;
        course.shop.buy_card(
            activity,
            &course.id,
            course.round,
            &mut course.card,
            command.slot,
            &mut run.shop,
        )
    })
}

pub fn buy_slot(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: BuySlot,
    uid: &str,
) -> RuleResult {
    update_course(player, package, now, uid, &command.activity_id, |_, activity, _, course, _| {
        course.require(Phase::Buy)?;
        RuleError::reject_if(course.slot_cnt >= activity.max_slots, "操作台已达到槽位上限")?;
        course.shop.buy_slot(&mut course.slot_cnt)
    })
}

pub fn to_process(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ToProcess,
    uid: &str,
) -> RuleResult {
    update_course(player, package, now, uid, &command.activity_id, |_, _, _, course, _| {
        if !course.in_phase(Phase::Process) {
            course.require(Phase::Buy)?;
            RuleError::reject_if(course.shop.free_card_cnt > 0, "请先用完免费工艺次数")?;
            course.state = Phase::Process as i64;
        }
        Ok(())
    })
}

pub fn process(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Process,
    uid: &str,
) -> RuleResult<Processed> {
    let activity_id = command.activity_id.as_str();
    update_course(player, package, now, uid, activity_id, |state, activity, challenge, course, _| {
        let (output, is_task_finished) = course.process(activity, challenge, &command.cards)?;
        for id in command.cards.iter().filter(|id| !course.card.contains_key(*id)) {
            state.remove_value_with_delta(&["activity", ACTIVITY_TYPE, activity_id, "carving", "card", id])?;
        }
        Ok(Processed {
            score: output.score,
            is_task_finished,
            frames: serde_json::to_value(&output.frames)?,
        })
    })
}

pub fn next_round(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: NextRound,
    uid: &str,
) -> RuleResult {
    let activity_id = command.activity_id.as_str();
    update_course(player, package, now, uid, activity_id, |state, activity, challenge, course, run| {
        let removed = course.next_round(activity, challenge, &mut run.rng)?;
        for id in &removed {
            state.remove_value_with_delta(&["activity", ACTIVITY_TYPE, activity_id, "carving", "material", id])?;
        }
        run.shop = ShopCounters::default();
        Ok(())
    })
}

fn initialize(state: &mut PlayerState, activity: &Activity, now: i64) -> RuleResult {
    let base = ["activity", ACTIVITY_TYPE, &activity.id];
    for (field, initial) in [
        ("carving", Value::Null),
        ("unlock", json!({})),
        ("record", json!({})),
        ("milestone", json!({"point":0,"got":[]})),
        ("campaignCnt", json!(0)),
    ] {
        let path = [base[0], base[1], base[2], field];
        state.set_if_missing(&path, || initial)?;
    }
    let favor: &[&str] = if now <= activity.end_ts { &FAVOR } else { &[] };
    state.set_value(&[base[0], base[1], base[2], "favorList"], json!(favor))?;
    sync_currency(state, &activity.id)
}

fn refresh_courses(
    state: &mut PlayerState,
    activity: &Activity,
    now: i64,
    notify_entry: bool,
) -> RuleResult<(bool, Vec<String>)> {
    let baseline = state.object_len(&["activity", ACTIVITY_TYPE, &activity.id, "unlock"]);
    let was_unlocked = baseline.is_some_and(|count| count > 0);
    initialize(state, activity, now)?;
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

fn unlock_courses(state: &mut PlayerState, activity: &Activity, now: i64) -> RuleResult<Vec<String>> {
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
    stage_cleared(state, &activity.entry_requirement)
}

fn record(state: &mut PlayerState, activity_id: &str, challenge_id: &str) -> i64 {
    state
        .get_i64_or_zero(&[
            "activity",
            ACTIVITY_TYPE,
            activity_id,
            "record",
            challenge_id,
        ])
        .max(0)
}

fn challenge<'a>(activity: &'a Activity, id: &str) -> RuleResult<&'a Challenge> {
    activity
        .challenges
        .get(id).or_bad_request("未知的铭刻课程")
}

fn read_course(state: &mut PlayerState, activity_id: &str) -> RuleResult<Option<Course>> {
    state
        .get(&["activity", ACTIVITY_TYPE, activity_id, "carving"])
        .filter(|value| !value.is_null())
        .map(decode)
        .transpose()
}

fn settle_course(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &Activity,
    course: Course,
) -> RuleResult<Settlement> {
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
    // PRTS《太阳甩在身后》两期的结业进度表相同。PassRoundCoin 只用于课程内购物。
    let point_round = (old_round..new_round)
        .map(|completed| match completed + 1 {
            1 | 2 => 50,
            3..=6 | 9..=12 => 75,
            7 | 8 => 100,
            _ => 15,
        })
        .sum::<i64>();
    let path = ["activity", ACTIVITY_TYPE, activity_id, "milestone", "point"];
    let point_before = state.get_i64_or_zero(&path);
    let point_after = point_before
        .checked_add(point_stage)
        .and_then(|value| value.checked_add(point_round))
        .filter(|&value| i32::try_from(value).is_ok()).or_internal("宝石铭刻结课经验超过客户端字段范围")?;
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
        settle_activity_medals(state, package, now, ActivityScope::Carving)?;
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
        push_message: (!unlocked.is_empty()).then(|| vec![json!({
            "path": "act35sideUnlockChallenge",
            "payload": {"actId": activity_id, "unlock": unlocked},
        })]),
    })
}

pub(crate) fn cleared_courses(
    state: &mut PlayerState,
    package: &Package,
    activity_id: &str,
) -> Option<i64> {
    let count = |state: &mut PlayerState, id| {
        let records = state.object_row(&["activity", ACTIVITY_TYPE, id, "record"])?;
        content::passed_courses(package, id, records)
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
) -> RuleResult<Claim> {
    let activity = content::load(package, activity_id)?;
    if !(activity.start_ts..=activity.reward_end_ts).contains(&now)
        || !entry_unlocked(state, &activity)
    {
        return Err(RuleError::bad_request("宝石铭刻结业奖励尚未开放"));
    }
    initialize(state, &activity, now)?;
    if now > activity.end_ts {
        if let Some(course) = read_course(state, activity_id)? {
            settle_course(state, package, now, &activity, course)?;
        }
    }
    let got_path = ["activity", ACTIVITY_TYPE, activity_id, "milestone", "got"];
    let got = milestone_got(state, activity_id)?;
    let points = state.get_i64_or_zero(&["activity", ACTIVITY_TYPE, activity_id, "milestone", "point"]);
    let reached = Request::one_or_all(milestone_id, points, now)
        .milestones(activity.milestones, "结业奖励不存在或经验不足")?;
    reached.direct(&got)?
        .grant_recorded(state, package, now, &got_path, got, Medals::None)
}

fn milestone_got(state: &mut PlayerState, activity_id: &str) -> RuleResult<Vec<String>> {
    reward_claim::claimed(state, &["activity", ACTIVITY_TYPE, activity_id, "milestone", "got"])
        .map_err(invalid_save)
}

fn invalid_save(error: serde_json::Error) -> RuleError {
    RuleError::internal(format!("宝石铭刻存档结构无效: {error}"))
}

fn decode<T: DeserializeOwned>(value: Value) -> RuleResult<T> {
    serde_json::from_value(value).map_err(invalid_save)
}
