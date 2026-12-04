pub(crate) mod battle;
mod competition;
mod content;
mod exhibition;

pub(crate) use exhibition::VOTE_EVENT_KIND;
pub use exhibition::{exhibition_profile, receive_exhibition_vote};

use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use rand::{rngs::StdRng, Rng, SeedableRng};
use serde_json::{json, Value};

use crate::battle::{default_stage_state, resolve_stage_at, stage_conditions_satisfied};
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::mission::{record_act20side, refresh_act20side, Act20sideEvent};
use crate::{grant_rewards, GrantedItem, RewardBundle, RuleError};

pub(crate) const ORIGINAL: &str = "act20side";
pub(crate) const RERUN: &str = "act20sre";
pub(crate) const PERMANENT: &str = "permanent_sidestory_16_Summer_Carnival_City";
const TYPE: &str = "TYPE_ACT20SIDE";
const EXT: &str = "act20side";
const PART: &str = "ACT_CART_COMPONENT";
const SLOTS: [&str; 6] = [
    "ROOF",
    "HEADSTOCK",
    "TRUNK_01",
    "TRUNK_02",
    "CAR_OS_01",
    "CAR_OS_02",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act20SideScope {
    Activity(String),
    Retro(String),
}

#[derive(Debug)]
pub enum Act20SideCommand {
    BattleCar {
        car: Value,
    },
    ExhibitionCar {
        activity_id: String,
        car: Value,
    },
    Judge {
        activity_id: String,
        candidates: Vec<Value>,
    },
    Pick {
        activity_id: String,
        picked: i64,
    },
    ClaimPacks {
        activity_id: String,
    },
    Recycle {
        activity_id: String,
    },
    CompetitionStart {
        scope: Act20SideScope,
        stage_id: String,
        car: Value,
    },
    CompetitionFinish {
        scope: Act20SideScope,
        data: String,
        battle_data: Value,
    },
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    command: Act20SideCommand,
    seed: u64,
    uid: &str,
) -> Result<Value, RuleError> {
    let mut rng = StdRng::seed_from_u64(seed);
    match command {
        Act20SideCommand::BattleCar { car } => {
            if let Some(id) = active_id(package, now) {
                require_workshop(state, package, now, id, false)?;
            } else {
                require_retro_workshop(state, package, now)?;
            }
            let car = validate_car(state, package, &car)?;
            state.set_value(&["car", "battleCar"], car)?;
            Ok(json!({}))
        }
        Act20SideCommand::ExhibitionCar { activity_id, car } => {
            require_workshop(state, package, now, &activity_id, false)?;
            let car = validate_car(state, package, &car)?;
            let parts = installed(&car);
            state.set_value(&["car", "exhibitionCar"], car)?;
            state.set_value(
                &["activity", TYPE, &activity_id, "hasJoinedExhibition"],
                Value::Bool(true),
            )?;
            record_act20side(
                state,
                package,
                now,
                &activity_id,
                Act20sideEvent::ConfirmExhiCar(&parts),
            )?;
            Ok(json!({}))
        }
        Act20SideCommand::Judge {
            activity_id,
            candidates,
        } => exhibition::judge(state, package, now, &activity_id, &mut rng, candidates),
        Act20SideCommand::Pick {
            activity_id,
            picked,
        } => exhibition::pick(state, package, now, &activity_id, picked, &mut rng, uid),
        Act20SideCommand::ClaimPacks { activity_id } => {
            claim_packs(state, package, now, &activity_id, &mut rng)
        }
        Act20SideCommand::Recycle { activity_id } => recycle(state, package, now, &activity_id),
        Act20SideCommand::CompetitionStart {
            scope,
            stage_id,
            car,
        } => competition::start(state, package, now, &scope, &stage_id, &car, rng.gen()),
        Act20SideCommand::CompetitionFinish {
            scope,
            data,
            battle_data,
        } => competition::finish(state, package, now, &scope, &data, &battle_data),
    }
}

pub(crate) fn reward_id(package: &Package, now: i64) -> Option<&'static str> {
    [RERUN, ORIGINAL]
        .into_iter()
        .find(|id| content::edition_open(package, id, now, true))
}

pub(crate) fn active_id(package: &Package, now: i64) -> Option<&'static str> {
    [RERUN, ORIGINAL]
        .into_iter()
        .find(|id| content::edition_open(package, id, now, false))
}

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act20side_")
}

pub(crate) fn is_competition_stage(package: &Package, stage: &str) -> bool {
    content::car_constants(package)
        .and_then(|row| row.list("SpStageIds"))
        .is_some_and(|rows| content::strings(rows).any(|id| id == stage))
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage) && active_id(package, now).is_none() && content::retro_open(package, now)
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage) {
        return None;
    }
    let Some(id) = active_id(package, now) else {
        return Some(retro_stage(package, stage, now));
    };
    let zone = package
        .record("stage_table", "Stages", stage)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| {
            zone.strip_prefix(RERUN)
                .or_else(|| zone.strip_prefix(ORIGINAL))
        })
        .and_then(|suffix| package.record("zone_table", "ZoneValidInfo", &format!("{id}{suffix}")));
    Some(zone.is_some_and(|row| {
        matches!(
            (row.i64("StartTs"), row.i64("EndTs")),
            (Some(start), Some(end)) if (start..=end).contains(&now)
        )
    }))
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    !retro_stage(package, stage, now) || retro_unlocked(state)
}

pub(crate) fn retro_unlocked(state: &mut PlayerState) -> bool {
    state
        .get(&["retro", "block", PERMANENT, "open"])
        .is_some_and(|v| v.as_bool() == Some(true) || v.as_i64() == Some(1))
}

fn workshop_unlocked(state: &mut PlayerState, package: &Package) -> bool {
    content::car_constants(package)
        .and_then(|row| row.str("CarItemUnlockStageId"))
        .is_some_and(|stage| {
            state
                .get_i64(&["dungeon", "stages", stage, "state"])
                .unwrap_or_default()
                >= 2
        })
}

fn require_workshop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    rewards: bool,
) -> Result<(), RuleError> {
    if !content::edition_open(package, id, now, rewards) || !workshop_unlocked(state, package) {
        return Err(RuleError::bad_request("理想城后院工坊尚未开放"));
    }
    initialize(state, package, id)?;
    Ok(())
}

fn require_retro_workshop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !content::retro_open(package, now)
        || !retro_unlocked(state)
        || !workshop_unlocked(state, package)
    {
        return Err(RuleError::bad_request("理想城别传工坊尚未开放"));
    }
    fill_retro_parts(state, package)
}

pub(crate) fn notify_workshop_unlock(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> Result<(), RuleError> {
    let gate = content::car_constants(package).and_then(|row| row.str("CarItemUnlockStageId"));
    if gate == Some(stage) && workshop_unlocked(state, package)
        && (active_id(package, now).is_some()
            || content::retro_open(package, now) && retro_unlocked(state))
    {
        crate::system_push::enqueue(state, "unlockCarFactory", json!({}))?;
    }
    Ok(())
}

pub(crate) fn refresh_workshop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if let Some(id) = active_id(package, now) {
        initialize(state, package, id)?;
    } else if content::retro_open(package, now)
        && retro_unlocked(state)
        && workshop_unlocked(state, package)
    {
        fill_retro_parts(state, package)?;
    }
    Ok(())
}

fn initialize(state: &mut PlayerState, package: &Package, id: &str) -> Result<(), RuleError> {
    let path = ["activity", TYPE, id];
    if state.get(&path).is_none_or(|v| v.is_null()) {
        if id == RERUN && state.contains(&["activity", TYPE, ORIGINAL]) {
            if let Some(stages) =
                content::car_constants(package).and_then(|row| row.list("SpStageIds"))
            {
                for stage in content::strings(stages) {
                    if state.contains(&["dungeon", "stages", stage]) {
                        state
                            .set_value(&["dungeon", "stages", stage], default_stage_state(stage))?;
                    }
                }
            }
        }
        let balance = content::edition_row(package, id)
            .and_then(|row| row.str("TemplateShopId"))
            .and_then(|shop| state.get_i64(&["tshop", shop, "coin"]))
            .unwrap_or_default();
        state.set_value(
            &path,
            json!({
                "actBase": {"actCoin": balance, "milestone": {"point": 0, "got": 0}},
                "dailyJudgeTimes": exhibition::DAILY_VOTES,
                "entertainmentCompetition": {},
                "hotValue": {"hotVal": 0, "dailyHotVal": 0},
                "hasJoinedExhibition": false,
                "campaignCnt": 0,
                "favorList": battle::FAVORED,
            }),
        )?;
    }
    if workshop_unlocked(state, package) {
        for key in ["battleCar", "exhibitionCar"] {
            if state.get(&["car", key]).is_none_or(|value| value.is_null()) {
                state.set_value(&["car", key], empty_car())?;
            }
        }
        if state
            .get(&["car", "accessories"])
            .is_none_or(|value| value.is_null())
        {
            state.set_value(&["car", "accessories"], json!({}))?;
        }
    }
    Ok(())
}

fn empty_car() -> Value {
    Value::Object(
        SLOTS
            .into_iter()
            .map(|key| (key.to_owned(), Value::Null))
            .collect(),
    )
}

fn validate_car(
    state: &mut PlayerState,
    package: &Package,
    input: &Value,
) -> Result<Value, RuleError> {
    let input = input
        .as_object()
        .ok_or_else(|| RuleError::bad_request("无效的自走车配置"))?;
    let mut car = empty_car();
    let mut equipped = BTreeMap::new();
    for (slot, part) in input {
        if !SLOTS.contains(&slot.as_str()) {
            return Err(RuleError::bad_request("未知的自走车装备槽"));
        }
        if part.is_null() || part.as_str() == Some("") {
            continue;
        }
        let id = part
            .as_str()
            .ok_or_else(|| RuleError::bad_request("无效的自走车装备"))?;
        if !content::equipment(package)
            .any(|(key, row)| key == id && content::slots(&row).any(|pos| pos == slot))
        {
            return Err(RuleError::bad_request("自走车装备与槽位不匹配"));
        }
        let count = equipped.entry(id).or_insert(0);
        *count += 1;
        if *count > owned(state, id) {
            return Err(RuleError::bad_request("自走车装备数量不足"));
        }
        car[slot] = part.clone();
    }
    Ok(car)
}

pub(crate) fn installed(car: &Value) -> Vec<String> {
    SLOTS
        .into_iter()
        .filter_map(|slot| {
            car[slot]
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
        .collect()
}

fn owned(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get_i64(&["car", "accessories", id, "num"])
        .unwrap_or_default()
        .max(0)
}

fn set_owned(state: &mut PlayerState, id: &str, count: i64) -> Result<(), RuleError> {
    state.set_value(&["car", "accessories", id], json!({"id": id, "num": count}))?;
    Ok(())
}

fn fill_retro_parts(state: &mut PlayerState, package: &Package) -> Result<(), RuleError> {
    if ext_get_i64(state, &[EXT, "retroStocked"]) == Some(1) {
        return Ok(());
    }
    let mut found = false;
    for (id, part) in content::equipment(package) {
        found = true;
        if owned(state, id) == 0 {
            set_owned(state, id, content::slots(&part).count() as i64)?;
        }
    }
    if found {
        for key in ["battleCar", "exhibitionCar"] {
            if state.get(&["car", key]).is_none_or(|value| value.is_null()) {
                state.set_value(&["car", key], empty_car())?;
            }
        }
        ext_set_i64(state, &[EXT, "retroStocked"], 1)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    for id in [ORIGINAL, RERUN] {
        if content::edition_open(package, id, now, true)
            && state
                .get_i64(&["dungeon", "stages", "main_01-10", "state"])
                .unwrap_or_default()
                >= 2
        {
            initialize(state, package, id)?;
            if content::edition_open(package, id, now, false) {
                exhibition::refresh_day(state, id, now)?;
                for stage in [
                    "act20side_st01",
                    "act20side_ex01",
                    "act20side_s01",
                    "act20side_mo01",
                ] {
                    if !state.contains(&["dungeon", "stages", stage])
                        && stage_open(package, stage, now) == Some(true)
                        && resolve_stage_at(package, stage, now).is_some_and(|row| {
                            stage_conditions_satisfied(state, &row.unlock_conditions)
                        })
                    {
                        state
                            .set_value(&["dungeon", "stages", stage], default_stage_state(stage))?;
                    }
                }
            }
            refresh_act20side(state, package, now, id)?;
        }
    }
    if content::retro_open(package, now)
        && retro_unlocked(state)
        && workshop_unlocked(state, package)
    {
        fill_retro_parts(state, package)?;
    }
    Ok(())
}

pub(crate) fn coin(id: &str) -> Option<&'static str> {
    match id {
        ORIGINAL => Some("act20side_token_book"),
        RERUN => Some("act20side_token_book_rep_1"),
        _ => None,
    }
}

pub(crate) fn grant_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    if reward.item_type == PART {
        let package = package.ok_or_else(|| RuleError::internal("缺少自走车装备表"))?;
        if !content::equipment(package).any(|(id, _)| id == reward.id) {
            return Err(RuleError::internal("未知的自走车装备奖励"));
        }
        let before = owned(state, &reward.id);
        set_owned(state, &reward.id, before.saturating_add(reward.count))?;
        if before == 0 {
            if let Some(activity_id) = [RERUN, ORIGINAL]
                .into_iter()
                .find(|id| content::edition_open(package, id, now, true))
            {
                refresh_act20side(state, package, now, activity_id)?;
                crate::medal_progress::record_car_accessory(state, package, now, &reward.id)?;
            }
        }
        return Ok(true);
    }
    let Some(id) = [ORIGINAL, RERUN]
        .into_iter()
        .find(|&id| coin(id) == Some(reward.id.as_str()))
    else {
        return Ok(false);
    };
    let package = package.ok_or_else(|| RuleError::internal("缺少理想城活动表"))?;
    let shop = content::edition_row(package, id)
        .and_then(|row| row.str("TemplateShopId"))
        .ok_or_else(|| RuleError::internal("缺少理想城活动商店"))?;
    initialize(state, package, id)?;
    let balance_path = ["activity", TYPE, id, "actBase", "actCoin"];
    let balance = state
        .get_i64(&["tshop", shop, "coin"])
        .or_else(|| state.get_i64(&balance_path))
        .unwrap_or_default()
        .saturating_add(reward.count);
    state.set_i64(&["tshop", shop, "coin"], balance)?;
    state.set_i64(&balance_path, balance)?;
    let point_path = ["activity", TYPE, id, "actBase", "milestone", "point"];
    let points = state
        .get_i64(&point_path)
        .unwrap_or_default()
        .saturating_add(reward.count);
    state.set_i64(&point_path, points)?;
    Ok(true)
}

fn claim_packs(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    rng: &mut StdRng,
) -> Result<Value, RuleError> {
    require_workshop(state, package, now, id, true)?;
    let interval = content::car_constants(package)
        .and_then(|row| row.i64("MileStoneBaseInterval"))
        .filter(|v| *v > 0)
        .ok_or_else(|| RuleError::internal("缺少自走车补充包间隔"))?;
    let interval = if id == ORIGINAL {
        interval.saturating_mul(2)
    } else {
        interval
    };
    let point = state
        .get_i64(&["activity", TYPE, id, "actBase", "milestone", "point"])
        .unwrap_or_default();
    let claimed_path = ["activity", TYPE, id, "actBase", "milestone", "got"];
    let claimed = state.get_i64(&claimed_path).unwrap_or_default().max(0);
    let count = (point / interval - claimed).clamp(0, 1000);
    if count == 0 {
        return Ok(json!({"items": []}));
    }
    let pool: Vec<_> = content::equipment(package)
        .filter_map(|(id, row)| content::random_part(&row).then_some(id))
        .collect();
    if pool.is_empty() {
        return Err(RuleError::internal("自走车补充包没有可抽取装备"));
    }
    let rewards: Vec<_> = (0..count)
        .map(|_| RewardBundle::new(pool[rng.gen_range(0..pool.len())], 1, PART))
        .collect();
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    state.set_i64(&claimed_path, claimed + count)?;
    record_act20side(
        state,
        package,
        now,
        id,
        Act20sideEvent::SeekAccessories(count),
    )?;
    Ok(items_response(&items))
}

fn recycle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<Value, RuleError> {
    require_workshop(state, package, now, id, true)?;
    let mut gold: i64 = 0;
    for (id, row) in content::equipment(package) {
        let keep = content::slots(&row).count() as i64;
        let amount = owned(state, id);
        if keep > 0 && amount > keep {
            let price = row
                .i64("Price")
                .filter(|v| *v >= 0)
                .ok_or_else(|| RuleError::internal("缺少自走车装备回收价格"))?;
            gold = gold.saturating_add((amount - keep).saturating_mul(price));
            set_owned(state, id, keep)?;
        }
    }
    let items = grant_rewards(
        state,
        Some(package),
        now,
        &[RewardBundle::new("4001", gold, "GOLD")],
    )?;
    Ok(items_response(&items))
}

fn items_response(items: &[GrantedItem]) -> Value {
    json!({"items": items.iter().map(GrantedItem::to_json).collect::<Vec<_>>()})
}

pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> Result<Vec<RewardBundle>, RuleError> {
    crate::grant::replicate_furniture(state, package, RERUN, reward)
}
