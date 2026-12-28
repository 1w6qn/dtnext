//! 怪物猎人联动的作战准备、炼金与狩猎图鉴。

mod battle_rules;
use battle_rules::battle;
mod content;
use battle_rules::drops;
pub(crate) use drops::require_battle_drops;
use battle_rules::hunt;

use std::collections::{BTreeMap, BTreeSet};
use rand::{Rng, SeedableRng};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_state as stage_rank;
use dtnext_rules_core::item::{current_ap, grant_ap};
use crate::grant::grant_rewards_with_chars;
use crate::reset::game_day_key;
use crate::PlayerEdit;
use content::{Activity, IDS, RERUN, TYPE};

pub use battle::{check_battle_start, prepare_battle, BattleRewards};
pub(crate) use battle::{
    finish_battle, record_replay, stage_available, stage_item_unlocked, stage_open,
    Battle as MissionBattle,
};
pub(crate) use hunt::record_encounters;

const EXT: &str = "act24side";
pub const MAIN_ENTRY: &str = "main_01-10";
pub const COLLAB_SEQUEL: &str = "act50side";

pub fn is_stage(stage_id: &str) -> bool {
    stage_id.starts_with("act24side_") || stage_id.starts_with("act50side_")
}

pub(crate) fn favor(id: &str) -> &'static [&'static str] {
    if id == COLLAB_SEQUEL {
        &["char_1048_orchd2", "char_1049_catap2", "char_4215_buddy"]
    } else {
        &["char_1029_yato2", "char_1030_noirc2", "char_4077_palico"]
    }
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    for id in IDS {
        if content::window(package, id)
            .is_some_and(|window| window.rewarding(now))
            && entered(state)
        {
            let activity = content::load(package, id)?;
            initialize(state, id, &activity, now)?;
            battle::refresh_replays(state, id)?;
            if id == COLLAB_SEQUEL {
                for (anchor, stage) in [
                    (MAIN_ENTRY, "act50side_st01"),
                    ("act50side_st02", "act50side_ex01"),
                ] {
                    let rank = stage_rank(state, anchor);
                    if rank >= 2
                        && !state.contains(&["dungeon", "stages", stage])
                        && stage_open(package, stage, now) == Some(true)
                    {
                        crate::activities::shared::stages::scan_unlock_chain(state, package, anchor, rank, now)?;
                    }
                }
            }
            crate::activities::missions::refresh_act24side_missions(state, package, id, now)?;
        }
    }
    Ok(())
}

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    stage_rank(state, MAIN_ENTRY) >= 2
}

fn initialize(state: &mut PlayerState, id: &str, activity: &Activity<'_>, now: i64) -> RuleResult {
    for (field, value) in [
        (
            "meal",
            json!({"chance": activity.meal_day_limit, "id": "", "digested": true}),
        ),
        ("alchemy", json!({"price": 0, "item": {}, "gacha": {}})),
        ("tool", json!({})),
        ("favorList", json!(favor(id))),
        (
            "hunt",
            json!({"infoBook": {}, "enemyKillCntStats": {}, "collectRewards": 0}),
        ),
        ("unlockItemMap", json!({})),
        ("globalBan", json!(false)),
    ] {
        let path = ["activity", TYPE, id, field];
        state.set_if_missing_or_null(&path, || value)?;
    }
    for (&tool, data) in &activity.tools {
        let path = ["activity", TYPE, id, "tool", tool];
        let status = state.get_i64(&path);
        if status.unwrap_or_default() == 0 {
            let unlocked = data
                .stage_id
                .is_some_and(|stage| stage_rank(state, stage) >= 2);
            if unlocked || status.is_none() {
                state.set_i64(&path, i64::from(unlocked))?;
            }
        }
    }
    if activity.meal_day_limit == 0 {
        return Ok(());
    }
    let day = game_day_key(now);
    let day_path = ["dnExt", EXT, id, "mealDay"];
    match state.get_i64(&day_path) {
        Some(previous) if day > previous => {
            state.set_i64(
                &["activity", TYPE, id, "meal", "chance"],
                activity.meal_day_limit,
            )?;
            state.set_i64(&day_path, day)?;
        }
        None => {
            state.set_i64(&day_path, day)?;
        }
        _ => {}
    }
    Ok(())
}

fn unlocked_activity<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    id: &str,
    now: i64,
    rewards_only: bool,
) -> RuleResult<Activity<'a>> {
    let activity = content::load(package, id)?;
    let open = if rewards_only {
        activity.window.rewarding(now)
    } else {
        activity.window.playing(now)
    };
    if !open
        || !entered(state)
        || state
            .get(&["activity", TYPE, id, "globalBan"])
            .is_some_and(|value| value.as_bool() == Some(true))
    {
        return Err(RuleError::bad_request("狩猎活动当前不可用"));
    }
    initialize(state, id, &activity, now)?;
    if id == RERUN {
        battle::refresh_replays(state, id)?;
    }
    Ok(activity)
}

pub struct Eat {
    pub activity_id: String,
    pub meal: String,
}

pub struct MealOutcome {
    pub status: i64,
}

pub fn eat(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Eat,
) -> RuleResult<MealOutcome> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let meal_id = command.meal.as_str();
    let activity = unlocked_activity(state, package, id, now, false)?;
    let meal = activity
        .meals
        .get(meal_id).or_bad_request("未知的套餐")?;
    let chance = state.get_i64_or_zero(&["activity", TYPE, id, "meal", "chance"]);
    let digested = meal_digested(state, id);
    RuleError::reject_if(chance <= 0 || !digested, "当前无法再次用餐")?;
    let gold = state.get_i64_or_zero(&["status", "gold"]);
    if gold < meal.cost {
        return Ok(MealOutcome { status: 1 });
    }
    if current_ap(state, Some(package), now).saturating_add(meal.ap) > 999 {
        return Ok(MealOutcome { status: 2 });
    }
    dtnext_rules_core::item::debit_gold(state, package, now, meal.cost)?;
    grant_ap(state, Some(package), now, meal.ap)?;
    state.set_value(
        &["activity", TYPE, id, "meal"],
        json!({
            "chance": chance - 1, "id": meal_id, "digested": false,
        }),
    )?;
    Ok(MealOutcome { status: 0 })
}

fn meal_digested(state: &mut PlayerState, id: &str) -> bool {
    state
        .get(&["activity", TYPE, id, "meal", "digested"])
        .is_none_or(|value| value.as_bool().unwrap_or(value.as_i64() != Some(0)))
}

pub struct SetTool {
    pub activity_id: String,
    pub tools: Vec<String>,
}

pub fn set_tool(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SetTool,
) -> RuleResult {
    let state = player.state;
    let id = command.activity_id.as_str();
    let tools = command.tools;
    let activity = unlocked_activity(state, package, id, now, false)?;
    let selected: BTreeSet<_> = tools.iter().map(String::as_str).collect();
    if selected.len() != tools.len()
        || selected.len() > activity.tool_limit
        || selected.iter().any(|&tool| {
            !activity.tools.contains_key(tool)
                || state.get_i64_or_zero(&["activity", TYPE, id, "tool", tool])
                    == 0
        })
    {
        return Err(RuleError::bad_request("作战道具未解锁或超出携带上限"));
    }
    for tool in activity.tools.keys() {
        let path = ["activity", TYPE, id, "tool", tool];
        if state.get_i64_or_zero(&path) != 0 {
            state.set_i64(&path, if selected.contains(tool) { 2 } else { 1 })?;
        }
    }
    Ok(())
}

pub struct Alchemy {
    pub activity_id: String,
    pub gacha_box: String,
    pub items: BTreeMap<String, i32>,
}

pub struct HuntRewards {
    pub rewards: Vec<Value>,
}

pub fn alchemy(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Alchemy,
    nonce: String,
) -> RuleResult<HuntRewards> {
    let rewards = player.state.try_update(|state| {
        alchemy_checked(state, package, &command.activity_id, now, &command.gacha_box, &command.items, &nonce)
    })?;
    Ok(HuntRewards { rewards })
}

fn alchemy_checked(
    state:&mut PlayerState, package:&Package, id:&str, now:i64, gacha_box:&str,
    items:&BTreeMap<String,i32>, seed:&str,
) -> RuleResult<Vec<Value>> {
    let activity = unlocked_activity(state, package, id, now, true)?;
    let pool = activity
        .boxes
        .get(gacha_box).or_bad_request("未知的炼金术")?;
    let price_path = ["activity", TYPE, id, "alchemy", "price"];
    let carried = state.get_i64_or_zero(&price_path).max(0);
    let mut total = carried;
    let mut costs = Vec::with_capacity(items.len());
    for (item, &count) in items {
        let count = i64::from(count);
        let price = activity
            .melding_prices
            .get(item.as_str()).filter(|_| count > 0).or_bad_request("无效的炼金素材或数量")?;
        let held = state.get_i64_or_zero(&["activity", TYPE, id, "alchemy", "item", item]);
        RuleError::reject_if(held < count, "炼金素材不足")?;
        total = total.saturating_add(count.saturating_mul(*price));
        costs.push((item, held - count));
    }
    let cap = pool.cost.saturating_mul(pool.limit.saturating_add(1)) - 1;
    let draws = (total / pool.cost).min(pool.limit);
    RuleError::reject_if(draws == 0 || total > cap.max(carried), "炼金值低于门槛或超过单次上限")?;

    let mut stock: Vec<_> = pool
        .goods
        .iter()
        .map(|good| {
            let count = state
                .get_i64_or_zero(&["activity", TYPE, id, "alchemy", "gacha", gacha_box, good.id])
                .max(0);
            (good, count)
        })
        .collect();
    let mut rewards = Vec::new();
    let mut drawn = BTreeSet::new();
    for index in 0..draws as usize {

        let limited: Vec<usize> = stock.iter().enumerate()
            .filter_map(|(i,(g,count))|(g.limited && *count<g.total_count).then_some(i)).collect();
        let unlimited: Vec<usize> = stock.iter().enumerate()
            .filter_map(|(i,(g,_))|(!g.limited).then_some(i)).collect();
        // A reported UNLIMITED result does not certify the player's stock before that draw.
        // When both shelves remain possible the package does not specify their arbitration.
        RuleError::reject_if(!limited.is_empty() && !unlimited.is_empty(),
            "有限品尚未抽完，原包缺少有限与无限奖励的分档概率；未扣炼金素材")?;
        let finite = !limited.is_empty();
        let active = if finite { &limited } else { &unlimited };
        if active.is_empty() { break; }
        let remaining = if finite {
            active.iter().try_fold(0u64,|n,&i|n.checked_add((stock[i].0.total_count-stock[i].1) as u64)).or_internal("炼金库存总数超限")?
        } else {u64::MAX};
        let batch_left=draws as u64-index as u64;
        let selected=if active.len()==1 || (finite && batch_left>=remaining) {
            // The batch returns the full finite multiset; no unknown order is simulated.
            active[0]
        } else {
            RuleError::reject_if(active.iter().any(|&i|stock[i].0.weight<=0 ||
                    (finite && stock[i].0.total_count-stock[i].1!=1)),
                "缺少此炼金奖池在当前库存条件下的抽取权重；未扣炼金素材")?;
            let total=active.iter().try_fold(0u64,|n,&i|n.checked_add(stock[i].0.weight as u64)).or_internal("炼金权重超限")?;
            let mut roll=rand::rngs::StdRng::seed_from_u64(dtnext_rules_core::random::seeded_stage_drop(seed,gacha_box,index)).gen_range(0..total);
            *active.iter().find(|&&i|{let w=stock[i].0.weight as u64;if roll<w{return true}roll-=w;false}).or_internal("炼金权重无效")?
        };
        let (good, count) = &mut stock[selected];
        *count = count.saturating_add(1);
        drawn.insert(selected);
        rewards.push(convert_repeat(state, package, id, &good.reward)?);
    }
    RuleError::reject_if(rewards.is_empty(), "此炼金术的报酬已经领完")?;
    for (item, balance) in costs {
        state.set_i64(&["activity", TYPE, id, "alchemy", "item", item], balance)?;
    }
    state.set_i64(&price_path, total - pool.cost * rewards.len() as i64)?;
    for index in drawn {
        let (good, count) = stock[index];
        state.set_i64(
            &["activity", TYPE, id, "alchemy", "gacha", gacha_box, good.id],
            count,
        )?;
    }
    Ok(grant_rewards_with_chars(state, package, now, &rewards)?.reward_items)
}

pub struct GetHuntCollectRewards {
    pub activity_id: String,
}

pub fn get_hunt_collect_rewards(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: GetHuntCollectRewards,
) -> RuleResult<HuntRewards> {
    let state = player.state;
    let id = command.activity_id.as_str();
    let activity = unlocked_activity(state, package, id, now, true)?;
    let (Some(reward), false) = (activity.hunt_reward, activity.hunt_entries.is_empty()) else {
        return Ok(HuntRewards { rewards: Vec::new() });
    };
    let claimed = ["activity", TYPE, id, "hunt", "collectRewards"];
    if state.get_i64_or_zero(&claimed) != 0 {
        return Ok(HuntRewards { rewards: Vec::new() });
    }
    if !activity.hunt_entries.keys().all(|key| {
        state.contains(&["activity", TYPE, id, "hunt", "infoBook", key])
    }) {
        return Err(RuleError::bad_request("狩猎图鉴尚未收集完成"));
    }
    let rewards = grant_rewards_with_chars(state, package, now, &[reward])?.reward_items;
    crate::reward_claim::mark(state, &claimed, 1, "集齐狩猎图鉴后领取奖励")?;
    Ok(HuntRewards { rewards })
}

pub(crate) fn grant_activity_item(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<bool> {
    let id = if let Some(index) = reward.id.strip_prefix("act50side_melding_") {
        if !is_melding_index(index) {
            return Ok(false);
        }
        COLLAB_SEQUEL
    } else if let Some(suffix) = reward.id.strip_prefix("act24side_melding_") {
        let (id, index) = suffix
            .strip_suffix("_rep_1")
            .map_or((content::ORIGINAL, suffix), |index| (RERUN, index));
        if !is_melding_index(index) {
            return Ok(false);
        }
        id
    } else if reward.id.starts_with("act50side_monster_clue_")
        || reward.id == "act50side_special_level_unlock"
    {
        let package = package.or_internal("狩猎活动内容包缺失")?;
        let activity = content::load(package, COLLAB_SEQUEL)?;
        if let Some((&enemy, _)) = activity.hunt_entries.iter().find(|(_, item)| **item == reward.id) {
            let path = ["activity", TYPE, COLLAB_SEQUEL, "hunt", "infoBook", enemy];
            if state.get_i64_or_zero(&path) == 0 {
                state.set_i64(&path, 1)?;
                crate::system_push::enqueue(state, "act24sideUnlockHuntInfoBook",
                    json!({"activityId":COLLAB_SEQUEL}))?;
            }
            return Ok(true);
        }
        if activity.stage_unlock_items.values().any(|&item| item == reward.id) {
            state.set_i64(&["activity", TYPE, COLLAB_SEQUEL, "unlockItemMap", &reward.id], 1)?;
            let rank = stage_rank(state, "act50side_08");
            if rank >= 2 {
                crate::activities::shared::stages::scan_unlock_chain(state, package, "act50side_08", rank, now)?;
            }
            return Ok(true);
        }
        return Ok(false);
    } else {
        return Ok(false);
    };
    let held = ["activity", TYPE, id, "alchemy", "item", reward.id.as_str()];
    let gained = ["dnExt", EXT, id, "gained", reward.id.as_str()];
    for path in [held.as_slice(), gained.as_slice()] {
        let current = state.get_i64_or_zero(path);
        state.set_i64(path, current.saturating_add(reward.count))?;
    }
    Ok(true)
}

fn is_melding_index(index: &str) -> bool {
    matches!(index, "1" | "2" | "3" | "4" | "5" | "6")
}

fn convert_repeat(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    reward: &RewardBundle,
) -> RuleResult<RewardBundle> {
    if id != RERUN || reward.item_type != "FURN" {
        return Ok(reward.clone());
    }
    let Some(entries) = package
        .record("replicate_table", "Replications", id)
        .and_then(|row| row.list("ReplicateList"))
    else {
        return Ok(reward.clone());
    };
    let Some((cap, mut token)) = entries.records()
        .find_map(|row| {
            let item = row.table("Item")?;
            if item.str("Id") != Some(reward.id.as_str()) {
                return None;
            }
            Some((
                item.i64("Count")?,
                RewardBundle::from_record(package, row.table("ReplicateTokenItem")?).ok()?,
            ))
        })
    else {
        return Ok(reward.clone());
    };
    let path = ["dnExt", EXT, id, "replicateOwned", reward.id.as_str()];
    let owned = match state.get_i64(&path) {
        Some(owned) => owned,
        None => {
            let owned = state.get_i64_or_zero(&["building", "furniture", &reward.id, "count"]);
            state.set_i64(&path, owned.min(cap))?;
            owned
        }
    };
    if owned <= 0 || token.count <= 0 || token.item_type != "REP_COIN" {
        return Ok(reward.clone());
    }
    state.set_i64(&path, owned.saturating_sub(reward.count))?;
    token.count = token.count.saturating_mul(reward.count);
    Ok(token)
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act24side::{COLLAB_SEQUEL, MissionBattle};

    pub(crate) fn is_edition(id: &str) -> bool {
        matches!(id, "act24side" | "act24sre" | COLLAB_SEQUEL)
    }

    pub(crate) fn refresh_act24side_missions(
        state: &mut PlayerState,
        pkg: &Package,
        id: &str,
        now: i64,
    ) -> RuleResult {
        if !is_edition(id) || !crate::act24side::entered(state) {
            return Ok(());
        }
        stage_records::refresh_rewarding(state, pkg, now, id, |state, meta| update_mission(state, pkg, meta, None))
    }

    pub(crate) fn record_act24side_battle(
        state: &mut PlayerState,
        pkg: &Package,
        battle: &MissionBattle<'_>,
    ) -> RuleResult {
        if !is_edition(battle.id) || !crate::act24side::entered(state) {
            return Ok(());
        }
        // 以开战时的期次计算活动战报，结算发生在关卡关闭边界之后仍算同一期。
        if !crate::activities::shared::window::ActivityPeriod::Play.is_open(pkg, battle.id, battle.started) {
            return Ok(());
        }
        for meta in &unlocked_missions(state, pkg, battle.id) {
            update_mission(state, pkg, meta, Some(battle))?;
        }
        Ok(())
    }

    pub(crate) fn update_mission(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &MissionDef,
        battle: Option<&MissionBattle<'_>>,
    ) -> RuleResult<bool> {
        if !mission_active(state, pkg, meta) {
            return Ok(false);
        }
        let saved = saved_value(state, meta).max(0);
        let (target, value) = match (meta.template.as_str(), param_at(meta, 0)) {
            ("CompleteAnyStage", "0") => (target_of(meta), saved.max(stage_progress(state, meta))),
            ("CompleteStageAct", "1") => {
                let passed = battle.is_some_and(|battle| {
                    stage_matches(param_at(meta, 1), battle.stage)
                        && battle.rank >= int_or(param_at(meta, 3), 2)
                });
                (target_of(meta), saved.saturating_add(i64::from(passed)))
            }
            ("ActivityCoinGain", "0") if param_at(meta, 1) == meta.mission_group => {
                let gained = state.get_i64_or_zero(&[
                    "dnExt", "act24side", &meta.mission_group, "gained", param_at(meta, 3),
                ]);
                (int_or(param_at(meta, 2), 0), saved.max(gained))
            }
            ("CompleteStageCondition", "8") => {
                let reached = battle.is_some_and(|battle| {
                    stage_records::battle_threshold(meta, battle.stage, battle.rank, battle.extra_info, battle.enemy_stats)
                });
                (1, saved.max(i64::from(reached)))
            }
            ("PassActStageAndTargetSimple", "0") if param_at(meta, 1) == COLLAB_SEQUEL => {
                pass_stages_and_ride(state, meta, battle)?
            }
            ("StageWithCondition", "0") if meta.mission_group == COLLAB_SEQUEL => {
                let killed = qualifying_stage(meta, battle).map_or(0, |battle| {
                    killed_count(battle.enemy_stats, param_at(meta, 2))
                });
                (int_or(param_at(meta, 3), 0), saved.saturating_add(killed))
            }
            ("StageWithCondition", "3") if meta.mission_group == COLLAB_SEQUEL => {
                let count = qualifying_stage(meta, battle).map_or(0, |battle| {
                    activity_battle_event_count(
                        battle.extra_info,
                        battle.enemy_stats,
                        param_at(meta, 2),
                        param_at(meta, 3),
                    )
                });
                (int_or(param_at(meta, 4), 0), saved.saturating_add(count))
            }
            ("StageWithCondition", "4") => {
                let count = qualifying_stage(meta, battle)
                    .map_or(0, |battle| simple_count(battle.extra_info, param_at(meta, 2)));
                (int_or(param_at(meta, 3), 0), saved.saturating_add(count))
            }
            _ => return Ok(false),
        };
        if target <= 0 {
            return Ok(false);
        }
        write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
    }

    fn pass_stages_and_ride(
        state: &mut PlayerState,
        meta: &MissionDef,
        battle: Option<&MissionBattle<'_>>,
    ) -> RuleResult<(i64, i64)> {
        let mut target = 0;
        let mut value = 0;
        for stage in param_at(meta, 2)
            .split(';')
            .filter(|stage| !stage.is_empty())
        {
            target += 1;
            let passed = stage_cleared(state, stage)
                || battle.is_some_and(|battle| battle.stage == stage && battle.rank >= 2);
            value += i64::from(passed);
        }
        for unit in param_at(meta, 3).split(';').filter(|unit| !unit.is_empty()) {
            target += 1;
            // 同一种御龙只算一项，跨场次保存已经完成的种类。
            let path = [
                "dnExt",
                "act24side",
                &meta.mission_group,
                "missionRides",
                &meta.id,
                unit,
            ];
            let mut recorded = state.get_i64_or_zero(&path) > 0;
            if !recorded
                && battle.is_some_and(|battle| {
                    battle.rank >= 2
                        && activity_battle_event_count(
                            battle.extra_info,
                            battle.enemy_stats,
                            unit,
                            param_at(meta, 4),
                        ) > 0
                })
            {
                state.set_i64(&path, 1)?;
                recorded = true;
            }
            value += i64::from(recorded);
        }
        Ok((target, value))
    }

    fn qualifying_stage<'a>(
        meta: &MissionDef,
        battle: Option<&'a MissionBattle<'a>>,
    ) -> Option<&'a MissionBattle<'a>> {
        battle.filter(|battle| battle.rank >= 2 && stage_matches(param_at(meta, 1), battle.stage))
    }

    fn killed_count(stats: &Value, enemy: &str) -> i64 {
        stats.array_items()
            .filter(|row| {
                let key = &row["Key"];
                key["enemyId"].as_str() == Some(enemy)
                    && key["counterType"].as_str() == Some("HP_ZERO")
                    && key["isInvalidKilled"].as_bool() != Some(true)
                    && count(&key["isInvalidKilled"]).unwrap_or_default() == 0
            })
            .filter_map(|row| count(&row["Value"]))
            .fold(0, i64::saturating_add)
    }

    fn stage_matches(stages: &str, stage: &str) -> bool {
        stages.split('^').any(|id| id == stage)
    }

    fn count(value: &Value) -> Option<i64> {
        value
            .as_i64()
            .or_else(|| value.as_str()?.parse().ok())
            .filter(|number| *number >= 0)
    }

    fn simple_count(extra: &Value, event: &str) -> i64 {
        extra.object_entries()
            .filter_map(|(key, value)| {
                let (_, stat) = key.strip_prefix("SIMPLE,")?.split_once(',')?;
                if stat != event {
                    return None;
                }
                count(value)
            })
            .fold(0, i64::saturating_add)
    }
}
