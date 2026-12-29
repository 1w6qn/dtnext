use dtnext_rules_core::activity::main_entry_cleared;
use dtnext_rules_core::prelude::*;
use dtnext_state::ObjectRow;
use super::{archive_root, effects, record_best, Rotation, Rune, Stage, StageKind, Tables};
use super::{ACTIVITY_ID, LAST_BATTLE_DAY};

mod missions;
mod native;
mod shop;
pub use missions::claim;
pub(super) use native::Window;
pub(super) use missions::{Challenge, Progression};
pub(super) use shop::Good;
pub use shop::{buy_goods, goods_list};

const ACTIVITY_PATH: [&str; 3] = ["activity", "TYPE_ACT5D1", ACTIVITY_ID];
const COIN_ID: &str = "act5d1_point_conbounty";
const PT_ID: &str = "act5d1_point_opagrt";
const DAY_SECONDS: i64 = 86_400;
const CN_RESET_UTC: i64 = 72_000;
const STAGE_OPEN: i64 = 1;
const RUNE_UNLOCKED: i64 = 1;
const RUNE_AVAILABLE: i64 = 2;

#[derive(Debug, Clone)]
pub(super) struct Economy {
    goods: Vec<Good>,
    missions: Vec<missions::Mission>,
}

impl Economy {
    pub(super) fn load(
        stages: &super::BTreeMap<String, Stage>,
        rotations: &[Rotation],
        challenges: Vec<Challenge>,
        goods: Vec<Good>,
        progression: Progression,
    ) -> anyhow::Result<Self> {
        shop::validate(&goods)?;
        anyhow::ensure!(
            progression.unlock_costs.iter().all(|&cost| cost > 0),
            "初代危机合约解锁价格非法"
        );
        let missions = missions::build(stages, rotations, challenges, progression)?;
        Ok(Self { goods, missions })
    }
}

pub(super) fn check_entry(state: &mut PlayerState, activity_id: &str) -> RuleResult {
    RuleError::reject_if(activity_id != ACTIVITY_ID, "未知初代危机合约活动")?;
    RuleError::reject_if(!main_entry_cleared(state), "初代危机合约需要先通关主线 1-10")?;
    Ok(())
}

fn balance(state: &mut PlayerState, currency: &str) -> i64 {
    let [activity, kind, id] = ACTIVITY_PATH;
    state.get_i64_or_zero(&[activity, kind, id, currency])
}

fn set_balance(state: &mut PlayerState, currency: &str, quantity: i64) -> RuleResult {
    RuleError::internal_if(!(0..=i64::from(i32::MAX)).contains(&quantity), "初代危机合约货币余额超出范围")?;
    let [activity, kind, id] = ACTIVITY_PATH;
    state.set_i64(&[activity, kind, id, currency], quantity)?;
    Ok(())
}

fn stage_path(stage_id: &str) -> [&str; 5] {
    let [activity, kind, id] = ACTIVITY_PATH;
    [activity, kind, id, "runeStage", stage_id]
}

fn rune_path<'a>(stage_id: &'a str, rune_id: &'a str) -> [&'a str; 7] {
    let [activity, kind, id, map, stage] = stage_path(stage_id);
    [activity, kind, id, map, stage, "rune", rune_id]
}

fn rune_bits<'a>(state: &'a mut PlayerState, stage: &Stage) -> Option<ObjectRow<'a>> {
    state.object_row(&stage_path(&stage.stage_id))?.member("rune")
}

fn is_unlocked(bits: Option<ObjectRow<'_>>, stage: &Stage, rune: &Rune) -> bool {
    stage.kind == StageKind::Daily
        || !rune.needs_purchase
        || bits.is_some_and(|row| row.get_i64_or_zero(&rune.id) & RUNE_UNLOCKED != 0)
}

pub(super) fn check_unlocked(
    state: &mut PlayerState,
    tables: &Tables,
    stage_id: &str,
    ids: &[String],
) -> RuleResult {
    let stage = &tables.stages[stage_id];
    let bits = rune_bits(state, stage);
    RuleError::reject_if(
        stage.runes.iter().any(|rune| ids.contains(&rune.id) && !is_unlocked(bits, stage, rune)),
        "所选常驻合约尚未解锁",
    )?;
    Ok(())
}

fn prerequisite<'a>(stage: &'a Stage, rune: &Rune) -> Option<&'a Rune> {
    stage
        .runes
        .iter()
        .find(|prior| prior.group == rune.group && prior.score == rune.score - 1)
}

fn is_released(rune: &Rune, day: u8) -> bool {
    rune.unlock_day <= day && rune.days.contains(&day)
}

fn can_unlock(bits: Option<ObjectRow<'_>>, stage: &Stage, rune: &Rune, day: u8) -> bool {
    is_released(rune, day)
        && prerequisite(stage, rune)
            .is_none_or(|prior| is_released(prior, day) && is_unlocked(bits, stage, prior))
}

pub fn buy_rune(
    state: &mut PlayerState,
    tables: &Tables,
    now: i64,
    activity_id: &str,
    stage_id: &str,
    rune_id: &str,
) -> RuleResult {
    let day = tables.battle_day(now)?;
    check_entry(state, activity_id)?;
    let stage = tables
        .stages
        .get(stage_id)
        .filter(|stage| stage.kind == StageKind::Permanent).or_bad_request("只能解锁常驻关卡合约")?;
    let rune = stage
        .runes
        .iter().find(|rune| rune.id == rune_id).or_bad_request("未知常驻合约")?;
    let bits = rune_bits(state, stage);
    RuleError::reject_if(is_unlocked(bits, stage, rune), "该合约已解锁")?;
    RuleError::reject_if(!can_unlock(bits, stage, rune, day), "该合约尚未开放或前置合约尚未解锁")?;
    let cost = rune.price;
    let points = balance(state, "pt");
    RuleError::reject_if(points < cost, "行动协议不足")?;
    set_balance(state, "pt", points - cost)?;
    state.set_i64(
        &rune_path(stage_id, rune_id),
        RUNE_UNLOCKED | RUNE_AVAILABLE,
    )?;
    missions::record_unlock(state, tables, stage, day)?;
    refresh(state, tables, now)
}

pub fn refresh(state: &mut PlayerState, tables: &Tables, now: i64) -> RuleResult {
    let day = some_or!(tables.day_at(now).filter(|_| main_entry_cleared(state)), return Ok(()));
    let root = archive_root(state)?;
    let [activity, kind, id] = ACTIVITY_PATH;
    for currency in ["coin", "pt"] {
        state.set_if_missing(&[activity, kind, id, currency], || json!(0))?;
    }
    for field in ["info", "progressInfo"] {
        state.set_if_missing(&[activity, kind, id, "shop", field], || json!({}))?;
    }
    for stage in tables.stages.values() {
        let enemies = [activity, kind, id, "stageEnemy", stage.stage_id.as_str()];
        if !stage.enemy_ids.is_empty() {
            state.set_if_missing(&enemies, || json!(stage.enemy_ids))?;
        }
        let period = tables.period(day, &stage.stage_id).ok();
        let score_period = if stage.kind == StageKind::Permanent {
            tables.period(day.min(LAST_BATTLE_DAY), &stage.stage_id).ok()
        } else {
            period
        };
        let path = stage_path(&stage.stage_id);
        let previous = state.object_row(&path);
        RuleError::internal_if(previous.is_some_and(|row| !row.is_object()), "初代危机合约关卡状态损坏")?;
        let score = score_period
            .map(|period| record_best(&root, &stage.stage_id, period))
            .transpose()?
            .flatten()
            .unwrap_or(0);
        let bits = previous.and_then(|row| row.member("rune"));
        RuleError::internal_if(bits.is_some_and(|row| !row.is_object()), "初代危机合约合约状态损坏")?;
        let mut changes = Vec::new();
        for rune in &stage.runes {
            let (unlocked, available) = match stage.kind {
                StageKind::Daily => {
                    let released = is_released(rune, day);
                    (released, released)
                }
                StageKind::Permanent => (is_unlocked(bits, stage, rune), can_unlock(bits, stage, rune, day)),
            };
            let flags = i64::from(unlocked) * RUNE_UNLOCKED | i64::from(available) * RUNE_AVAILABLE;
            if bits.and_then(|row| row.get_i64(&rune.id)) != Some(flags) {
                changes.push((rune.id.as_str(), flags));
            }
        }
        let seed_bits = bits.is_none() && stage.runes.is_empty();
        let schedule = period.map(|id| {
            if tables.native.is_some() { id.to_string() } else { schedule_id(id) }
        }).unwrap_or_default();
        state.set_value_with_delta_root(&path, &["schedule"], json!(schedule))?;
        state.set_value_with_delta_root(&path, &["available"], json!(if period.is_some() { STAGE_OPEN } else { 0 }))?;
        state.set_value_with_delta_root(&path, &["scores"], json!(score))?;
        if seed_bits {
            state.set_value_with_delta_root(&path, &["rune"], json!({}))?;
        }
        for (id, flags) in changes {
            state.set_value_with_delta_root(&path, &["rune", id], json!(flags))?;
        }
    }
    missions::refresh(state, tables, day)
}

fn schedule_id(period: &str) -> String {
    format!("archive:beta:schedule:{period}")
}

/// 锚定活动日程到服务端选定日期。首轮跨两个自然日，所以 16:00 前可落在次日。
fn projected_day_one(day: u8, now: i64) -> i64 {
    let today = now - (now - CN_RESET_UTC).rem_euclid(DAY_SECONDS);
    let first = today - i64::from(day - 1) * DAY_SECONDS;
    if day == 1 && now < today + DAY_SECONDS / 2 {
        first - DAY_SECONDS
    } else {
        first
    }
}

pub fn info(
    state: &mut PlayerState,
    tables: &Tables,
    now: i64,
    activity_id: &str,
    keys: &[String],
) -> RuleResult<Value> {
    let day = tables.enabled_day(now)?;
    check_entry(state, activity_id)?;
    let day_one = match (tables.day, tables.window) {
        (None, Some(window)) => window.first,
        _ => projected_day_one(day, now),
    };
    let mut data = match &tables.native {
        Some(data) => native::detail(data, day_one - tables.window.expect("native window").first),
        None => archive_detail(tables, day_one),
    };
    if !keys.is_empty() {
        data.as_object_mut().or_internal("初代危机合约详情格式错误")?
            .retain(|name, _| keys.contains(name));
    }
    Ok(data)
}

fn archive_detail(tables: &Tables, day_one: i64) -> Value {
    let stage_common: Vec<_> = tables
        .stages
        .values()
        .map(|stage| {
            json!({
                "stageId": stage.stage_id, "levelId": format!("Obt/Rune/{}", stage.level_id),
                "code": "", "name": stage.name, "loadingPicId": "",
                "description": stage.zone, "picId": stage.level_id,
            })
        })
        .collect();
    let mut schedules = Vec::new();
    let mut releases = Vec::new();
    let mut unlocks = Map::new();
    let mut stage_runes = Vec::new();
    for stage in tables.stages.values() {
        let mut packed = Vec::new();
        let mut purchases = Vec::new();
        for (index, rune) in stage.runes.iter().enumerate() {
            packed.push(json!({
                "id": rune.id, "points": rune.score, "mutexGroupKey": rune.group,
                "description": rune.description, "runes": effects::packed_runes(rune),
            }));
            if stage.kind == StageKind::Permanent {
                releases.push(json!({
                    "runeId": rune.id, "stageId": stage.stage_id,
                    "releaseTime": day_one + i64::from(rune.unlock_day - 1) * DAY_SECONDS
                        + if rune.unlock_day == 1 { DAY_SECONDS / 2 } else { 0 },
                }));
                purchases.push(json!({
                    "runeId": rune.id,
                    "priceItem": currency_bundle(PT_ID, rune.price),
                    "runeName": rune.label, "runeDesc": rune.description,
                    "bgPic": "", "sortId": index, "iconId": rune.key,
                }));
            }
        }
        unlocks.insert(stage.stage_id.clone(), json!(purchases));
        stage_runes.push(json!({"stageId": stage.stage_id, "runes": packed}));
        if stage.kind == StageKind::Permanent {
            schedules.push(schedule(stage, "season", 1, LAST_BATTLE_DAY, 1, day_one));
        }
    }
    for rotation in &tables.rotations {
        let stage = &tables.stages[&rotation.stage_id];
        let first = *rotation.days.iter().min().expect("validated rotation");
        let last = *rotation.days.iter().max().expect("validated rotation");
        schedules.push(schedule(stage, &first.to_string(), first, last, 0, day_one));
    }
    let (mission_data, mission_groups, support_missions) =
        missions::detail(&tables.economy.missions, day_one);
    json!({
        "stageCommonData": stage_common, "runeStageData": schedules,
        "runeUnlockDict": unlocks, "runeReleaseData": releases,
        "missionData": mission_data, "missionGroup": mission_groups,
        "useBenefitMissionDict": support_missions,
        "showRuneMissionList": [missions::RUNE_MISSION_TEMPLATE],
        "shopData": {"shopGoods": shop::detail_goods(tables), "progressGoods": {}},
        "coinItemId": COIN_ID, "ptItemId": PT_ID, "stageRune": stage_runes,
    })
}

fn schedule(stage: &Stage, period: &str, first: u8, last: u8, slot: u8, day_one: i64) -> Value {
    let runes: Vec<_> = stage
        .runes
        .iter()
        .filter(|rune| stage.kind == StageKind::Permanent || is_released(rune, first))
        .map(|rune| &rune.id)
        .collect();
    json!({
        "runeReId": schedule_id(period), "stageId": stage.stage_id, "slotId": slot,
        "startTime": day_one + i64::from(first - 1) * DAY_SECONDS
            + if first == 1 { DAY_SECONDS / 2 } else { 0 },
        "endTime": day_one + i64::from(last) * DAY_SECONDS,
        "runeList": runes, "isAvail": stage.kind == StageKind::Daily, "warningPoint": 0,
    })
}

fn currency_bundle(id: &str, count: i64) -> Value {
    json!({"id": id, "count": count, "type": "ACTIVITY_ITEM"})
}

pub(super) use missions::{advance_battle, BattleProgress};
