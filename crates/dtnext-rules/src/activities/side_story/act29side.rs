//! 循心觅迹的术法、查访和活动进度。

mod answers;
mod content;
mod drops;

use crate::activities::shared::medals::{ActivityMedals, ActivityScope};
use std::collections::{BTreeMap, BTreeSet};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::Serialize;
use serde_json::{Value, json};

use crate::RuleError;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::activities::shared::rewards::ActivityRewards;
use crate::rewards::RewardGrants;
use crate::reset::game_day_key;

use answers::Answer;
use content::{Activity, FAVOR, InvestigationKind, TYPE};

pub(crate) use content::{ORIGINAL, RERUN, active_id};
pub use drops::stage_belongs;
pub(crate) use drops::{
    RETRO, adjust_stage_drops, favor_bonus, grant_activity_item, player_stage_open, retro_stage,
    seed_stage_entries, stage_open,
};

pub(crate) const MEDAL_FORMS: &str = "Act29SideSyncthesizeMelody";
pub(crate) const MEDAL_DAILY: &str = "Act29SideInvestigateDailyNPC";
const EXT: &str = "act29side";
const DAILY_SLOTS: [&str; 3] = ["0", "1", "2"];
const TUTORIAL: [&str; 3] = ["invest_65", "invest_64", "invest_66"];

#[derive(Default)]
pub struct InvestOutcome {
    pub is_correct: bool,
    pub items: Vec<Value>,
    pub last_major_npc: String,
    pub try_times: i64,
    pub open_rare: bool,
    pub daily_answer: Option<DailyAnswer>,
    pub answer: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyAnswer {
    pub group_id: &'static str,
    pub orche_id: &'static str,
}

fn unlocked(state: &mut PlayerState, activity: &Activity) -> bool {
    state
        .get_i64(&["dungeon", "stages", &activity.unlock_stage, "state"])
        .unwrap_or(0)
        >= 2
}

pub(crate) fn on_battle_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    state_before: i64,
) -> Result<Option<String>, RuleError> {
    if !stage_belongs(stage) || state_before >= 2 {
        return Ok(None);
    }
    let Some(activity) = content::active(package, now)? else {
        return Ok(None);
    };
    if stage != activity.unlock_stage || !unlocked(state, &activity) {
        return Ok(None);
    }
    refresh_board(state, package, &activity, now)?;
    crate::activities::missions::refresh_tuning_missions(state, package, now, &activity.id)?;
    Ok(Some(activity.id))
}

fn npc(id: &str) -> Value {
    json!({"npc": id, "tryTimes": 0, "hasRecv": false})
}

fn next_major(state: &mut PlayerState, activity: &Activity) -> String {
    activity
        .major
        .iter()
        .find(|id| {
            state
                .get_i64(&["activity", TYPE, &activity.id, "majorFinDic", id])
                .unwrap_or(0)
                == 0
        })
        .cloned()
        .unwrap_or_default()
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    seed_stage_entries(state, package, now)?;
    if let Some(activity) = content::active(package, now)? {
        if unlocked(state, &activity) {
            refresh_board(state, package, &activity, now)?;
            let hidden = ["activity", TYPE, &activity.id, "hidenNPC"];
            if state
                .get(&hidden)
                .is_some_and(|row| row["npc"]["hasRecv"] == true)
            {
                state.set_value(
                    &["activity", TYPE, &activity.id, "hidenNPC", "needShow"],
                    json!(false),
                )?;
            }
        } else if state.contains(&["dungeon", "stages", "act29side_st01"]) {
            refresh_favor_list(state, &activity.id)?;
        }
    }
    crate::activities::missions::refresh_act29side_missions(state, package, now)
}

fn ready(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<Activity, RuleError> {
    let activity = content::load(package, id)?;
    if !(activity.start..=activity.end).contains(&now) || !unlocked(state, &activity) {
        return Err(RuleError::bad_request("循心觅迹尚未开放"));
    }
    refresh_board(state, package, &activity, now)?;
    Ok(activity)
}

fn refresh_favor_list(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    state.set_value(&["activity", TYPE, id, "favorList"], json!(FAVOR))?;
    Ok(())
}

fn refresh_board(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
) -> Result<(), RuleError> {
    let id = &activity.id;
    refresh_favor_list(state, id)?;
    let next = next_major(state, activity);
    let shop = format!("shop_{id}");
    let coin = state.get_i64(&["tshop", &shop, "coin"]).unwrap_or(0);
    for (field, default) in [
        ("actCoin", json!(coin)),
        ("accessToken", json!(0)),
        ("rareMelodyMade", json!(false)),
        ("majorNPC", json!({"isOpen": false, "npc": npc(&next)})),
        ("hidenNPC", json!({"needShow": false, "npc": npc("")})),
        (
            "fragmentBag",
            json!(
                activity
                    .fragments
                    .iter()
                    .map(|id| (id, 0))
                    .collect::<BTreeMap<_, _>>()
            ),
        ),
        ("melodyBag", json!({})),
        ("melodyNax", json!({})),
        ("majorFinDic", json!({})),
    ] {
        let path = ["activity", TYPE, id, field];
        state.set_if_missing_or_null(&path, || default)?;
    }
    let day = game_day_key(now);
    let previous = ext_get_i64(state, &[EXT, id, "day"]);
    if previous.is_some_and(|previous| previous >= day) {
        return Ok(());
    }
    let slot_path = ["activity", TYPE, id, "dailyNPC", "slot"];
    let saved = state.get(&slot_path);
    let valid_slots = saved.as_ref().and_then(Value::as_object).filter(|slots| {
        slots.len() == DAILY_SLOTS.len()
            && slots.values().all(|row| {
                row["npc"]
                    .as_str()
                    .is_some_and(|id| activity.daily.iter().any(|npc| npc == id))
            })
    });
    if previous.is_none() {
        let visible_count = valid_slots
            .into_iter()
            .flat_map(|slots| slots.values())
            .filter(|visit| visit["hasRecv"] == true)
            .count() as i64;
        let saved_count = crate::activities::missions::saved_tuning_completions(state, package, id);
        let total = saved_count.max(visible_count);
        if total > daily_completed(state, id) {
            ext_set_i64(state, &[EXT, id, "dailyCompleted"], total)?;
        }
    }
    if previous.is_some() || valid_slots.is_none() {
        let chosen = if previous.is_none() {
            TUTORIAL.iter().map(|id| (*id).to_owned()).collect()
        } else {
            daily_selection(state, activity, day)?
        };
        let keys: Vec<_> = valid_slots
            .map(|slots| slots.keys().map(String::as_str).collect())
            .unwrap_or_else(|| DAILY_SLOTS.to_vec());
        let slots: BTreeMap<_, _> = keys
            .into_iter()
            .zip(chosen.iter().map(|id| npc(id)))
            .collect();
        state.set_value(&["activity", TYPE, id, "dailyNPC"], json!({"slot": slots}))?;
        let earned = day - previous.unwrap_or(day - 1).max(game_day_key(activity.start) - 1);
        add_token(state, id, earned)?;
        if earned > 0 {
            crate::system_push::enqueue(state, "act29sideUnlockToken", json!({"actId":id}))?;
        }
    }
    ext_set_i64(state, &[EXT, id, "day"], day)?;
    Ok(())
}

fn daily_selection(
    state: &mut PlayerState,
    activity: &Activity,
    day: i64,
) -> Result<Vec<String>, RuleError> {
    let uid = state.get_str(&["status", "uid"]).unwrap_or_default();
    let mut seed = uid
        .bytes()
        .chain(activity.id.bytes())
        .fold(day as u64, |seed, byte| {
            (seed ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    let mut pool: Vec<_> = activity
        .daily
        .iter()
        .filter(|id| !TUTORIAL.contains(&id.as_str()) && answers::answer(id).is_some())
        .collect();
    let mut chosen = Vec::new();
    while chosen.len() < DAILY_SLOTS.len() && !pool.is_empty() {
        let index = (crate::random::next_u64(&mut seed) % pool.len() as u64) as usize;
        let id = pool[index];
        let story = &activity.investigations[id].story_id;
        chosen.push(id.clone());
        pool.retain(|other| &activity.investigations[*other].story_id != story);
    }
    if chosen.len() != DAILY_SLOTS.len() {
        return Err(RuleError::internal("循心觅迹例行查访配置不完整"));
    }
    Ok(chosen)
}

fn add_token(state: &mut PlayerState, id: &str, count: i64) -> Result<(), RuleError> {
    let path = ["activity", TYPE, id, "accessToken"];
    let current = state.get_i64(&path).unwrap_or_default();
    state.set_i64(&path, current.saturating_add(count))?;
    Ok(())
}

pub fn synthesise(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    act_id: &str,
    fragments: &[String],
    orche_id: &str,
) -> Result<String, RuleError> {
    let activity = ready(state, package, now, act_id)?;
    if fragments.len() != 3 {
        return Err(RuleError::bad_request("联结术式需要三枚情绪节符"));
    }
    let mut sorted = fragments.to_vec();
    sorted.sort_unstable();
    let recipe = activity
        .recipes
        .values()
        .find(|recipe| recipe.fragments == sorted)
        .ok_or_else(|| RuleError::bad_request("未知的情绪节符组合"))?;
    let product = if orche_id.is_empty() {
        &recipe.unarranged_product
    } else {
        recipe
            .products
            .get(orche_id)
            .ok_or_else(|| RuleError::bad_request("未知的欲念之途"))?
    };
    let mut costs = BTreeMap::<_, i64>::new();
    for fragment in fragments {
        *costs.entry(fragment).or_default() += 1;
    }
    let mut balances = Vec::new();
    for (fragment, cost) in costs {
        let count = state
            .get_i64(&["activity", TYPE, act_id, "fragmentBag", fragment])
            .unwrap_or(0);
        if count < cost {
            return Err(RuleError::bad_request("情绪节符不足"));
        }
        balances.push((fragment, count - cost));
    }
    let history = state
        .get(&["activity", TYPE, act_id, "melodyNax"])
        .unwrap_or_default();
    let count = history
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, count)| count.as_i64())
        .fold(0_i64, i64::saturating_add);
    let rare_at = if act_id == RERUN { 15 } else { 30 };
    let rare_path = ["activity", TYPE, act_id, "rareMelodyMade"];
    let make_rare = count >= rare_at - 1 && state.get(&rare_path) != Some(Value::Bool(true));
    let product = if make_rare {
        &activity.rare_product
    } else {
        product
    };
    for (fragment, remaining) in balances {
        state.set_i64(
            &["activity", TYPE, act_id, "fragmentBag", fragment],
            remaining,
        )?;
    }
    for field in ["melodyBag", "melodyNax"] {
        let path = ["activity", TYPE, act_id, field, product];
        let current = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, current.saturating_add(1))?;
    }
    if make_rare {
        state.set_value(&rare_path, json!(true))?;
    }
    state.settle_activity_medals(package, now, ActivityScope::Tuning)?;
    Ok(product.clone())
}

pub fn start_major(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    act_id: &str,
) -> Result<(), RuleError> {
    let activity = ready(state, package, now, act_id)?;
    let path = ["activity", TYPE, act_id, "majorNPC"];
    if state
        .get(&path)
        .is_some_and(|row| row["isOpen"] == true && row["npc"]["hasRecv"] != true)
    {
        return Ok(());
    }
    let next = next_major(state, &activity);
    if next.is_empty() {
        return Err(RuleError::bad_request("密令查访已全部完成"));
    }
    if state
        .get_i64(&["activity", TYPE, act_id, "accessToken"])
        .unwrap_or(0)
        < 1
    {
        return Err(RuleError::bad_request("授权密令不足"));
    }
    add_token(state, act_id, -1)?;
    state.set_value(&path, json!({"isOpen": true, "npc": npc(&next)}))?;
    Ok(())
}

pub fn commit_melody(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    act_id: &str,
    melody_id: &str,
    npc_id: &str,
) -> Result<InvestOutcome, RuleError> {
    let activity = ready(state, package, now, act_id)?;
    let investigation = activity
        .investigations
        .get(npc_id)
        .ok_or_else(|| RuleError::bad_request("未知的查访对象"))?;
    let board = ["activity", TYPE, act_id];
    let mut path = board.to_vec();
    let daily_visits = state.get(&["activity", TYPE, act_id, "dailyNPC", "slot"]);
    match investigation.kind {
        InvestigationKind::Daily => {
            let slot = daily_visits
                .as_ref()
                .and_then(Value::as_object)
                .and_then(|slots| {
                    slots
                        .iter()
                        .find(|(_, visit)| visit["npc"].as_str() == Some(npc_id))
                })
                .map(|(slot, _)| slot.as_str())
                .ok_or_else(|| RuleError::bad_request("查访对象不在今日名单"))?;
            path.extend(["dailyNPC", "slot", slot]);
        }
        InvestigationKind::Major => {
            if state.get(&["activity", TYPE, act_id, "majorNPC", "isOpen"])
                != Some(Value::Bool(true))
            {
                return Err(RuleError::bad_request("密令查访尚未开启"));
            }
            path.extend(["majorNPC", "npc"]);
        }
        InvestigationKind::Rare => {
            if state.get(&["activity", TYPE, act_id, "hidenNPC", "needShow"])
                != Some(Value::Bool(true))
            {
                return Err(RuleError::bad_request("突发事态尚未开启"));
            }
            path.extend(["hidenNPC", "npc"]);
        }
    }
    let progress = state
        .get(&path)
        .filter(|row| row["npc"].as_str() == Some(npc_id) && row["hasRecv"] != true)
        .ok_or_else(|| RuleError::bad_request("查访尚未开启或已经完成"))?;
    let bag = ["activity", TYPE, act_id, "melodyBag", melody_id];
    let owned = state.get_i64(&bag).unwrap_or(0);
    let melody = activity
        .products
        .get(melody_id)
        .filter(|_| owned > 0)
        .ok_or_else(|| RuleError::bad_request("术法集谱中没有这份心扉之乐"))?;
    let target =
        answers::answer(npc_id).ok_or_else(|| RuleError::internal("循心觅迹查访答案缺失"))?;
    let tries = progress["tryTimes"].as_i64().unwrap_or(0);
    let mut out = InvestOutcome {
        try_times: tries,
        ..Default::default()
    };

    let hidden = ["activity", TYPE, act_id, "hidenNPC"];
    if melody_id == activity.rare_product
        && investigation.kind != InvestigationKind::Rare
        && state
            .get(&hidden)
            .is_none_or(|row| row["npc"]["npc"].as_str().unwrap_or_default().is_empty())
    {
        state.set_value(
            &hidden,
            json!({"needShow": true, "npc": npc(&activity.rare[0])}),
        )?;
        out.open_rare = true;
        return Ok(out);
    }

    out.is_correct = match target {
        Answer::Daily { group, orche } => {
            melody.group_id == group && melody.orchestration.as_deref() == Some(orche)
        }
        Answer::Major { product } | Answer::Rare { product } => melody_id == product,
    };
    if !out.is_correct {
        out.try_times = tries.saturating_add(1);
        path.push("tryTimes");
        state.set_i64(&path, out.try_times)?;
        if out.try_times >= activity.wrong_tips_trigger {
            match target {
                Answer::Daily { group, orche } => {
                    out.daily_answer = Some(DailyAnswer {
                        group_id: group,
                        orche_id: orche,
                    })
                }
                Answer::Major { product } | Answer::Rare { product } => {
                    out.answer = Some(product.to_owned())
                }
            }
        }
        return Ok(out);
    }

    if let Some(reward) = &investigation.reward {
        out.items = if reward.item_type == "ACTIVITY_POTENTIAL" {
            vec![state.grant_activity_potential(package, now, reward)?]
        } else {
            state.grant_rewards_with_chars(package, now, std::slice::from_ref(reward))?
                .reward_items
        };
    }
    state.set_i64(&bag, owned - 1)?;
    path.push("hasRecv");
    state.set_value(&path, json!(true))?;
    match investigation.kind {
        InvestigationKind::Daily => {
            let total = daily_completed(state, act_id).saturating_add(1);
            ext_set_i64(state, &[EXT, act_id, "dailyCompleted"], total)?;
            if daily_visits
                .as_ref()
                .and_then(Value::as_object)
                .is_some_and(|slots| {
                    slots.len() == DAILY_SLOTS.len()
                        && slots.values().all(|visit| {
                            visit["npc"].as_str() == Some(npc_id) || visit["hasRecv"] == true
                        })
                })
            {
                add_token(state, act_id, 1)?;
            }
            crate::activities::missions::refresh_tuning_missions(state, package, now, act_id)?;
        }
        InvestigationKind::Major => {
            state.set_i64(&["activity", TYPE, act_id, "majorFinDic", npc_id], 1)?;
            out.last_major_npc = npc_id.to_owned();
            let next = next_major(state, &activity);
            state.set_value(
                &["activity", TYPE, act_id, "majorNPC"],
                json!({"isOpen": false, "npc": npc(&next)}),
            )?;
        }
        InvestigationKind::Rare => {}
    }
    if investigation.kind != InvestigationKind::Rare {
        state.settle_activity_medals(package, now, ActivityScope::Tuning)?;
    }
    Ok(out)
}

pub(crate) fn daily_completed(state: &mut PlayerState, id: &str) -> i64 {
    ext_get_i64(state, &[EXT, id, "dailyCompleted"]).unwrap_or_default()
}

pub(crate) fn discovered_forms(
    state: &mut PlayerState,
    package: &Package,
    act_id: &str,
) -> Option<i64> {
    let activity = content::load(package, act_id).ok()?;
    let history = state.get(&["activity", TYPE, act_id, "melodyNax"])?;
    let forms: BTreeSet<_> = history
        .as_object()?
        .iter()
        .filter(|(_, count)| count.as_i64().is_some_and(|count| count > 0))
        .filter_map(|(id, _)| activity.products.get(id)?.recipe_id.as_deref())
        .collect();
    Some(forms.len() as i64)
}
