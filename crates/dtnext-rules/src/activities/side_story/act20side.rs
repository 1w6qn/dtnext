mod battle_rules;
pub(crate) use battle_rules::battle;
mod competition;
use battle_rules::content;
mod exhibition;

pub(crate) use exhibition::VOTE_EVENT_KIND;
pub use exhibition::{exhibition_profile, receive_exhibition_vote};

use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use rand::{rngs::StdRng, Rng, SeedableRng};
use crate::activities::shared::currency::ShopCoin;
use crate::PlayerEdit;
use crate::activities::shared::sidestory::Archive;
use crate::activities::shared::stages::resolve_stage_at;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::stage::stage_conditions_satisfied;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::activities::missions::{record_act20side, refresh_act20side, Act20sideEvent};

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

pub struct BattleCar {
    pub car: Value,
}

pub fn battle_car(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: BattleCar,
) -> RuleResult {
    let state = player.state;
    if let Some(id) = active_id(package, now) {
        require_workshop(state, package, now, id, false)?;
    } else {
        require_retro_workshop(state, package, now)?;
    }
    let car = validate_car(state, package, &command.car)?;
    state.set_value(&["car", "battleCar"], car)?;
    Ok(())
}

pub struct ExhibitionCar {
    pub activity_id: String,
    pub car: Value,
}

pub fn exhibition_car(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ExhibitionCar,
) -> RuleResult {
    let state = player.state;
    let id = command.activity_id.as_str();
    require_workshop(state, package, now, id, false)?;
    let car = validate_car(state, package, &command.car)?;
    let parts = installed(&car);
    state.set_value(&["car", "exhibitionCar"], car)?;
    state.set_value(&["activity", TYPE, id, "hasJoinedExhibition"], Value::Bool(true))?;
    record_act20side(state, package, now, id, Act20sideEvent::ConfirmExhiCar(&parts))?;
    Ok(())
}

pub enum Act20SideCommand {
    Judge { activity_id: String, candidates: Vec<Value> },
    Pick { activity_id: String, picked: i64 },
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    command: Act20SideCommand,
    seed: u64,
    uid: &str,
) -> RuleResult<Value> {
    let mut rng = StdRng::seed_from_u64(seed);
    match command {
        Act20SideCommand::Judge { activity_id, candidates } => {
            exhibition::judge(state, package, now, &activity_id, &mut rng, candidates)
        }
        Act20SideCommand::Pick { activity_id, picked } => {
            exhibition::pick(state, package, now, &activity_id, picked, &mut rng, uid)
        }
    }
}

enum Act20SideScope {
    Activity(String),
    Retro(String),
}

pub struct CompetitionStart {
    pub activity_id: String,
    pub stage_id: String,
    pub car: Value,
}

pub struct RetroCompetitionStart {
    pub retro_id: String,
    pub stage_id: String,
    pub car: Value,
}

#[derive(Default)]
pub struct CompetitionStarted {
    pub result: i64,
    pub battle_id: String,
    pub ap_fail_return: i64,
    pub is_ap_protect: bool,
    pub in_ap_protect_period: bool,
    pub notify_power_score_not_enough_if_failed: bool,
}

pub fn competition_start(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: CompetitionStart,
    seed: u64,
) -> RuleResult<CompetitionStarted> {
    competition::start(
        player.state, package, now, &Act20SideScope::Activity(command.activity_id),
        &command.stage_id, &command.car, StdRng::seed_from_u64(seed).gen(),
    )
}

pub fn retro_competition_start(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: RetroCompetitionStart,
    seed: u64,
) -> RuleResult<CompetitionStarted> {
    competition::start(
        player.state, package, now, &Act20SideScope::Retro(command.retro_id),
        &command.stage_id, &command.car, StdRng::seed_from_u64(seed).gen(),
    )
}

pub struct CompetitionFinish {
    pub activity_id: String,
    pub data: String,
    pub battle_data: Value,
}

pub struct RetroCompetitionFinish {
    pub retro_id: String,
    pub data: String,
    pub battle_data: Value,
}

#[derive(Default)]
pub struct CompetitionResult {
    pub result: i64,
    pub ap_fail_return: i64,
    pub exp_scale: i64,
    pub gold_scale: i64,
    pub item_return: Option<Value>,
    pub rewards: &'static [Value],
    pub first_rewards: &'static [Value],
    pub unlock_stages: &'static [Value],
    pub unusual_rewards: &'static [Value],
    pub override_rewards: &'static [Value],
    pub additional_rewards: &'static [Value],
    pub diamond_material_rewards: &'static [Value],
    pub furniture_rewards: &'static [Value],
    pub pry_result: &'static [Value],
    pub alert: &'static [Value],
    pub suggest_friend: bool,
    pub extra: Option<Value>,
    pub performance: i64,
    pub expression: i64,
    pub operation: i64,
    pub total: i64,
    pub level: Value,
    pub is_new: bool,
}

pub fn competition_finish(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: CompetitionFinish,
) -> RuleResult<serde_json::Result<CompetitionResult>> {
    competition::finish(
        player.state, package, now, &Act20SideScope::Activity(command.activity_id),
        &command.data, &command.battle_data,
    )
}

pub fn retro_competition_finish(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: RetroCompetitionFinish,
) -> RuleResult<serde_json::Result<CompetitionResult>> {
    competition::finish(
        player.state, package, now, &Act20SideScope::Retro(command.retro_id),
        &command.data, &command.battle_data,
    )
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

pub(crate) fn is_competition_stage(package: &Package, stage: &str) -> bool {
    content::car_constants(package)
        .and_then(|row| row.list("SpStageIds"))
        .is_some_and(|rows| content::strings(rows).any(|id| id == stage))
}

crate::activities::shared::sidestory::story_stages! {
    "act20side_", [RERUN, ORIGINAL], Archive::Activity(PERMANENT);
    active: active_id,
    entered: |_| true,
    allowed: |state, _, archived| !archived || retro_unlocked(state),
    favor: battle::FAVORED,
}

pub(crate) fn retro_unlocked(state: &mut PlayerState) -> bool {
    state
        .get(&["retro", "block", PERMANENT, "open"])
        .is_some_and(|v| v.as_bool() == Some(true) || v.as_i64() == Some(1))
}

fn workshop_unlocked(state: &mut PlayerState, package: &Package) -> bool {
    content::car_constants(package)
        .and_then(|row| row.str("CarItemUnlockStageId"))
        .is_some_and(|stage| stage_cleared(state, stage))
}

fn require_workshop(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    rewards: bool,
) -> RuleResult {
    if !content::edition_open(package, id, now, rewards) || !workshop_unlocked(state, package) {
        return Err(RuleError::bad_request("理想城后院工坊尚未开放"));
    }
    initialize(state, package, id)?;
    Ok(())
}

fn require_retro_workshop(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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
) -> RuleResult {
    let gate = content::car_constants(package).and_then(|row| row.str("CarItemUnlockStageId"));
    if gate == Some(stage) && workshop_unlocked(state, package)
        && (active_id(package, now).is_some()
            || content::retro_open(package, now) && retro_unlocked(state))
    {
        crate::system_push::enqueue(state, "unlockCarFactory", json!({}))?;
    }
    Ok(())
}

pub(crate) fn refresh_workshop(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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

fn initialize(state: &mut PlayerState, package: &Package, id: &str) -> RuleResult {
    let path = ["activity", TYPE, id];
    if state.get(&path).is_none_or(|v| v.is_null()) {
        if id == RERUN && state.contains(&["activity", TYPE, ORIGINAL]) {
            if let Some(stages) =
                content::car_constants(package).and_then(|row| row.list("SpStageIds"))
            {
                for stage in content::strings(stages) {
                    if state.contains(&["dungeon", "stages", stage]) {
                        state
                            .seed_dungeon_stage(stage)?;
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
            state.set_if_missing_or_null(&["car", key], empty_car)?;
        }
        state.set_if_missing_or_null(&["car", "accessories"], || json!({}))?;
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

fn validate_car(state: &mut PlayerState, package: &Package, input: &Value) -> RuleResult<Value> {
    let input = input.as_object().or_bad_request("无效的自走车配置")?;
    let mut car = empty_car();
    let mut equipped = BTreeMap::new();
    for (slot, part) in input {
        RuleError::reject_if(!SLOTS.contains(&slot.as_str()), "未知的自走车装备槽")?;
        if part.is_null() || part.as_str() == Some("") {
            continue;
        }
        let id = part.as_str().or_bad_request("无效的自走车装备")?;
        if !content::equipment(package)
            .any(|(key, row)| key == id && content::slots(&row).any(|pos| pos == slot))
        {
            return Err(RuleError::bad_request("自走车装备与槽位不匹配"));
        }
        let count = equipped.entry(id).or_insert(0);
        *count += 1;
        RuleError::reject_if(*count > owned(state, id), "自走车装备数量不足")?;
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
    state.get_i64_or_zero(&["car", "accessories", id, "num"])
        .max(0)
}

fn set_owned(state: &mut PlayerState, id: &str, count: i64) -> RuleResult {
    state.set_value(&["car", "accessories", id], json!({"id": id, "num": count}))?;
    Ok(())
}

fn fill_retro_parts(state: &mut PlayerState, package: &Package) -> RuleResult {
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
            state.set_if_missing_or_null(&["car", key], empty_car)?;
        }
        ext_set_i64(state, &[EXT, "retroStocked"], 1)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    for id in [ORIGINAL, RERUN] {
        if content::edition_open(package, id, now, true)
            && stage_cleared(state, "main_01-10")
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
                        && STAGES.open(package, stage, now) == Some(true)
                        && resolve_stage_at(package, stage, now).is_some_and(|row| {
                            stage_conditions_satisfied(state, &row.unlock_conditions)
                        })
                    {
                        state
                            .seed_dungeon_stage(stage)?;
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
) -> RuleResult<bool> {
    if reward.item_type == PART {
        let package = package.or_internal("缺少自走车装备表")?;
        RuleError::internal_if(!content::equipment(package).any(|(id, _)| id == reward.id), "未知的自走车装备奖励")?;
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
    let package = package.or_internal("缺少理想城活动表")?;
    let shop = content::edition_row(package, id)
        .and_then(|row| row.str("TemplateShopId")).or_internal("缺少理想城活动商店")?;
    initialize(state, package, id)?;
    ShopCoin::new(shop, ["activity", TYPE, id, "actBase", "actCoin"])
        .credit_mirrors(state, reward.count)?;
    let point_path = ["activity", TYPE, id, "actBase", "milestone", "point"];
    let points = state.get_i64_or_zero(&point_path)
        .saturating_add(reward.count);
    state.set_i64(&point_path, points)?;
    Ok(true)
}

pub struct ClaimPacks {
    pub activity_id: String,
}

pub struct CarRewards {
    pub items: Vec<GrantedItem>,
}

pub fn claim_packs(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ClaimPacks,
    seed: u64,
) -> RuleResult<CarRewards> {
    let state = player.state;
    let id = command.activity_id.as_str();
    require_workshop(state, package, now, id, true)?;
    let interval = content::car_constants(package)
        .and_then(|row| row.i64("MileStoneBaseInterval"))
        .filter(|v| *v > 0).or_internal("缺少自走车补充包间隔")?;
    let interval = if id == ORIGINAL {
        interval.saturating_mul(2)
    } else {
        interval
    };
    let point = state.get_i64_or_zero(&["activity", TYPE, id, "actBase", "milestone", "point"]);
    let claimed_path = ["activity", TYPE, id, "actBase", "milestone", "got"];
    let claimed = state.get_i64_or_zero(&claimed_path).max(0);
    let count = (point / interval - claimed).clamp(0, 1000);
    if count == 0 {
        return Ok(CarRewards { items: Vec::new() });
    }
    let pool: Vec<_> = content::equipment(package)
        .filter_map(|(id, row)| content::random_part(&row).then_some(id))
        .collect();
    RuleError::internal_if(pool.is_empty(), "自走车补充包没有可抽取装备")?;
    // PRTS 只记载每包随机获得一件，未公布单件概率。本服两期均对 ObtainInRandom 候选配置等权。
    let weights = crate::battle::drop_patterns::mode_pool(package, "act20side.carPack", id)
        .or_bad_request("未取得本期自走车补充包的装备权重，领取次数未消耗")?;
    RuleError::internal_if(weights.len()!=pool.len() || weights.iter().any(|(_,key,qty)|
        *qty!=1 || !key.as_deref().is_some_and(|s| pool.contains(&s))), "自走车权重与本期原包候选不符")?;
    let mut rng = StdRng::seed_from_u64(seed);
    let rewards = (0..count).map(|_| {
        crate::battle::drop_patterns::draw_mode(weights, &mut rng)
            .map(|(item,n)| RewardBundle::new(item,n,PART)).or_internal("自走车补充包没有有效奖励")
    }).collect::<RuleResult<Vec<_>>>()?;
    let items = crate::grant_rewards(state, Some(package), now, &rewards)?;
    crate::reward_claim::mark(state, &claimed_path, claimed + count, "按累计积分领取自走车补充包")?;
    record_act20side(
        state,
        package,
        now,
        id,
        Act20sideEvent::SeekAccessories(count),
    )?;
    Ok(CarRewards { items })
}

pub struct Recycle {
    pub activity_id: String,
}

pub fn recycle(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Recycle,
) -> RuleResult<CarRewards> {
    let state = player.state;
    let id = command.activity_id.as_str();
    require_workshop(state, package, now, id, true)?;
    let mut gold: i64 = 0;
    for (id, row) in content::equipment(package) {
        let keep = content::slots(&row).count() as i64;
        let amount = owned(state, id);
        if keep > 0 && amount > keep {
            let price = row.i64("Price").filter(|v| *v >= 0).or_internal("缺少自走车装备回收价格")?;
            gold = gold.saturating_add((amount - keep).saturating_mul(price));
            set_owned(state, id, keep)?;
        }
    }
    let items = crate::grant_rewards(
        state,
        Some(package),
        now,
        &[RewardBundle::new("4001", gold, "GOLD")],
    )?;
    Ok(CarRewards { items })
}

fn items_response(items: &[GrantedItem]) -> Value {
    json!({"items": items.iter().map(GrantedItem::to_json).collect::<Vec<_>>()})
}

pub(crate) fn replicate_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    dtnext_rules_core::reward::replicate_furniture(state, package, RERUN, reward)
}

pub(crate) use battle_rules::mission_rules;
