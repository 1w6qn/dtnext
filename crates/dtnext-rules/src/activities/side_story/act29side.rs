mod answers;
mod stage_content;
use stage_content::content;
use stage_content::drops;

use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use serde::Serialize;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::grant::{grant_activity_potential, grant_rewards_with_chars};
use crate::reset::game_day_key;
use crate::PlayerEdit;
use answers::Answer;
use content::{Activity, FAVOR, InvestigationKind, TYPE};

pub(crate) use content::{ORIGINAL, RERUN, active_id};
pub use drops::stage_belongs;
pub(in crate::activities) use drops::STAGES;
pub(crate) use drops::{
    RETRO, adjust_stage_drops, require_battle_drops, favor_bonus, grant_activity_item, seed_stage_entries,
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
    stage_cleared(state, &activity.unlock_stage)
}

pub(crate) fn on_battle_clear(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &str,
    state_before: i64,
) -> RuleResult<Option<String>> {
    if !stage_belongs(stage) || state_before >= 2 {
        return Ok(None);
    }
    let activity = some_or!(content::active(package, now)?, return Ok(None));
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
            state.get_i64_or_zero(&["activity", TYPE, &activity.id, "majorFinDic", id])
                == 0
        })
        .cloned()
        .unwrap_or_default()
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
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

fn ready(state: &mut PlayerState, package: &Package, now: i64, id: &str) -> RuleResult<Activity> {
    let activity = content::load(package, id)?;
    RuleError::reject_if(!(activity.start..=activity.end).contains(&now) || !unlocked(state, &activity), "循心觅迹尚未开放")?;
    refresh_board(state, package, &activity, now)?;
    Ok(activity)
}

fn refresh_favor_list(state: &mut PlayerState, id: &str) -> RuleResult {
    state.set_value(&["activity", TYPE, id, "favorList"], json!(FAVOR))?;
    Ok(())
}

fn refresh_board(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity,
    now: i64,
) -> RuleResult {
    let id = &activity.id;
    refresh_favor_list(state, id)?;
    let next = next_major(state, activity);
    let shop = format!("shop_{id}");
    let coin = state.get_i64_or_zero(&["tshop", &shop, "coin"]);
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
    let valid_slots = state.object_snapshot(&slot_path).filter(|slots| {
        slots.len() == DAILY_SLOTS.len() && slots.entries().all(|(_, row)| {
            row.get_str("npc").is_some_and(|npc| activity.daily.iter().any(|id| id == npc.as_ref()))
        })
    });
    if previous.is_none() {
        let visible_count = valid_slots.as_ref().map_or(0, |slots| {
            slots.entries().filter(|(_, row)| row.get_bool("hasRecv") == Some(true)).count() as i64
        });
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
        let keys: Vec<_> = valid_slots.as_ref()
            .map(|slots| slots.entries().map(|(key, _)| key).collect())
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

fn daily_selection(state: &mut PlayerState, activity: &Activity, day: i64) -> RuleResult<Vec<String>> {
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
    RuleError::internal_if(chosen.len() != DAILY_SLOTS.len(), "循心觅迹例行查访配置不完整")?;
    Ok(chosen)
}

fn add_token(state: &mut PlayerState, id: &str, count: i64) -> RuleResult {
    let path = ["activity", TYPE, id, "accessToken"];
    let current = state.get_i64_or_zero(&path);
    state.set_i64(&path, current.saturating_add(count))?;
    Ok(())
}

pub struct Syncthesize {
    pub act_id: String,
    pub fragments: Vec<String>,
    pub orche_id: Option<String>,
}

pub struct Melody {
    pub melody_id: String,
}

pub fn syncthesize(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: Syncthesize,
) -> RuleResult<Melody> {
    let state = player.state;
    let act_id = command.act_id.as_str();
    let fragments = command.fragments.as_slice();
    let orche_id = command.orche_id.as_deref().unwrap_or_default();
    let activity = ready(state, package, now, act_id)?;
    RuleError::reject_if(fragments.len() != 3, "联结术式需要三枚情绪节符")?;
    let mut sorted = fragments.to_vec();
    sorted.sort_unstable();
    let recipe = activity
        .recipes
        .values().find(|recipe| recipe.fragments == sorted).or_bad_request("未知的情绪节符组合")?;
    let product = if orche_id.is_empty() {
        &recipe.unarranged_product
    } else {
        recipe
            .products
            .get(orche_id).or_bad_request("未知的欲念之途")?
    };
    let mut costs = BTreeMap::<_, i64>::new();
    for fragment in fragments {
        *costs.entry(fragment).or_default() += 1;
    }
    let mut balances = Vec::new();
    for (fragment, cost) in costs {
        let count = state.get_i64_or_zero(&["activity", TYPE, act_id, "fragmentBag", fragment]);
        RuleError::reject_if(count < cost, "情绪节符不足")?;
        balances.push((fragment, count - cost));
    }
    let count = state.object_rows(&["activity", TYPE, act_id, "melodyNax"])
        .into_iter().flatten()
        .filter_map(|(_, count)| count.as_i64())
        .fold(0_i64, i64::saturating_add);
    let rare_at = if act_id == RERUN { 15 } else { 30 };
    let rare_path = ["activity", TYPE, act_id, "rareMelodyMade"];
    let make_rare = count >= rare_at - 1 && state.object_row(&rare_path).and_then(|row| row.as_bool()) != Some(true);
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
        let current = state.get_i64_or_zero(&path);
        state.set_i64(&path, current.saturating_add(1))?;
    }
    if make_rare {
        state.set_value(&rare_path, json!(true))?;
    }
    settle_activity_medals(state, package, now, ActivityScope::Tuning)?;
    Ok(Melody { melody_id: product.clone() })
}

pub struct StartMajorInvest {
    pub act_id: String,
}

pub fn start_major_invest(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: StartMajorInvest,
) -> RuleResult {
    let state = player.state;
    let act_id = command.act_id.as_str();
    let activity = ready(state, package, now, act_id)?;
    let path = ["activity", TYPE, act_id, "majorNPC"];
    if state.object_row(&path).is_some_and(|row| {
        row.get_bool("isOpen") == Some(true)
            && row.member("npc").and_then(|npc| npc.get_bool("hasRecv")) != Some(true)
    }) {
        return Ok(());
    }
    let next = next_major(state, &activity);
    RuleError::reject_if(next.is_empty(), "密令查访已全部完成")?;
    if state.get_i64_or_zero(&["activity", TYPE, act_id, "accessToken"])
        < 1
    {
        return Err(RuleError::bad_request("授权密令不足"));
    }
    add_token(state, act_id, -1)?;
    state.set_value(&path, json!({"isOpen": true, "npc": npc(&next)}))?;
    Ok(())
}

pub struct CommitMelody {
    pub act_id: String,
    pub melody_id: String,
    pub npc: String,
}

pub fn commit_melody(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: CommitMelody,
) -> RuleResult<InvestOutcome> {
    let state = player.state;
    let act_id = command.act_id.as_str();
    let melody_id = command.melody_id.as_str();
    let npc_id = command.npc.as_str();
    let activity = ready(state, package, now, act_id)?;
    let investigation = activity
        .investigations
        .get(npc_id).or_bad_request("未知的查访对象")?;
    let board = ["activity", TYPE, act_id];
    let mut path = board.to_vec();
    let daily_slot;
    let mut completed_daily = false;
    match investigation.kind {
        InvestigationKind::Daily => {
            let slots = state.object_row(&["activity", TYPE, act_id, "dailyNPC", "slot"])
                .or_bad_request("查访对象不在今日名单")?;
            let is_target = |visit: dtnext_state::ObjectRow<'_>| {
                visit.get_str("npc").as_deref() == Some(npc_id)
            };
            daily_slot = slots.entries().find_map(|(slot, visit)| is_target(visit).then(|| slot.to_owned()))
                .or_bad_request("查访对象不在今日名单")?;
            completed_daily = slots.field_count() == Some(DAILY_SLOTS.len())
                && slots.entries().all(|(_, visit)| is_target(visit) || visit.get_bool("hasRecv") == Some(true));
            path.extend(["dailyNPC", "slot", daily_slot.as_str()]);
        }
        InvestigationKind::Major => {
            if state.object_row(&["activity", TYPE, act_id, "majorNPC"])
                .and_then(|row| row.get_bool("isOpen")) != Some(true)
            {
                return Err(RuleError::bad_request("密令查访尚未开启"));
            }
            path.extend(["majorNPC", "npc"]);
        }
        InvestigationKind::Rare => {
            if state.object_row(&["activity", TYPE, act_id, "hidenNPC"])
                .and_then(|row| row.get_bool("needShow")) != Some(true)
            {
                return Err(RuleError::bad_request("突发事态尚未开启"));
            }
            path.extend(["hidenNPC", "npc"]);
        }
    }
    let tries = state.object_row(&path)
        .filter(|row| row.get_str("npc").as_deref() == Some(npc_id) && row.get_bool("hasRecv") != Some(true))
        .or_bad_request("查访尚未开启或已经完成")?
        .get_i64_or_zero("tryTimes");
    let bag = ["activity", TYPE, act_id, "melodyBag", melody_id];
    let owned = state.get_i64_or_zero(&bag);
    let melody = activity
        .products
        .get(melody_id).filter(|_| owned > 0).or_bad_request("术法集谱中没有这份心扉之乐")?;
    let target =
        answers::answer(npc_id).or_internal("循心觅迹查访答案缺失")?;
    let mut out = InvestOutcome {
        try_times: tries,
        ..Default::default()
    };

    let hidden = ["activity", TYPE, act_id, "hidenNPC"];
    if melody_id == activity.rare_product
        && investigation.kind != InvestigationKind::Rare
        && state.object_row(&hidden)
            .and_then(|row| row.member("npc")?.get_str("npc"))
            .is_none_or(|npc| npc.is_empty())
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
            vec![grant_activity_potential(state, package, now, reward)?]
        } else {
            grant_rewards_with_chars(state, package, now, std::slice::from_ref(reward))?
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
            if completed_daily {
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
        settle_activity_medals(state, package, now, ActivityScope::Tuning)?;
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
    let forms: BTreeSet<_> = state.object_rows(&["activity", TYPE, act_id, "melodyNax"])?
        .filter(|(_, count)| count.as_i64().is_some_and(|count| count > 0))
        .filter_map(|(id, _)| activity.products.get(id.as_ref())?.recipe_id.as_deref())
        .collect();
    Some(forms.len() as i64)
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act29side::{active_id, daily_completed, ORIGINAL, RERUN};

    const DAILY: &str = "Act29SideCompleteDailyInvest";

    pub(crate) fn act29side_reward_edition(pkg: &Package, now: i64) -> Option<&'static str> {
        crate::activities::shared::window::edition_at(pkg, now, true, [ORIGINAL, RERUN])
    }

    pub(crate) fn is_edition(id: &str) -> bool {
        matches!(id, ORIGINAL | RERUN)
    }

    fn unlocked(state: &mut PlayerState) -> bool {
        stage_cleared(state, "main_01-10")
    }

    pub(crate) fn claim_open(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> bool {
        act29side_reward_edition(pkg, now) == Some(id) && unlocked(state)
    }

    pub(crate) fn refresh_act29side_missions(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
    ) -> RuleResult {
        let id = some_or!(act29side_reward_edition(pkg, now), return Ok(()));
        if !unlocked(state) {
            return Ok(());
        }
        let (group, missions) = some_or!(activity_missions(pkg, id), return Ok(()));
        for meta in &missions {
            refresh_claim(state, pkg, now, meta, &group)?;
        }
        ensure_group_marker(state, id)?;
        complete_rewardless_activity_group(state, id, &group)
    }

    pub(crate) fn refresh_claim(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        meta: &MissionDef,
        group: &GroupDef,
    ) -> RuleResult<bool> {
        if !unlocked(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
            return Ok(false);
        }
        update(state, pkg, meta, None)
    }

    pub(crate) fn saved_tuning_completions(state: &mut PlayerState, pkg: &Package, id: &str) -> i64 {
        activity_missions(pkg, id)
            .into_iter()
            .flat_map(|(_, missions)| missions)
            .filter(|meta| meta.template == DAILY)
            .map(|meta| {
                if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED {
                    int_or(param_at(&meta, 1), 0)
                } else {
                    saved_value(state, &meta).max(0)
                }
            })
            .max()
            .unwrap_or(0)
    }

    pub(crate) fn refresh_tuning_missions(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> RuleResult {
        if let Some((group, missions)) = activity_missions(pkg, id) {
            for meta in missions.iter().filter(|meta| meta.template == DAILY) {
                refresh_claim(state, pkg, now, meta, &group)?;
            }
        }
        Ok(())
    }

    pub(crate) fn record_act29side_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage: &str,
        rank: i64,
        extra_info: &Value,
    ) -> RuleResult {
        if rank < 2 || !unlocked(state) {
            return Ok(());
        }
        let id = some_or!(active_id(pkg, started_at), return Ok(()));
        for meta in &unlocked_missions(state, pkg, id) {
            if meta.count_end_ts < 0 || started_at <= meta.count_end_ts {
                update(state, pkg, meta, Some((stage, rank, extra_info)))?;
            }
        }
        Ok(())
    }

    fn update(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &MissionDef,
        battle: Option<(&str, i64, &Value)>,
    ) -> RuleResult<bool> {
        if !mission_active(state, pkg, meta) {
            return Ok(false);
        }
        let param = |index| param_at(meta, index);
        let saved = saved_value(state, meta).max(0);
        let (target, value) = match (meta.template.as_str(), param(0)) {
            (DAILY, "0") => (
                int_or(param(1), 0),
                saved.max(daily_completed(state, &meta.mission_group)),
            ),
            ("CompleteAnyStage" | "CompleteStageAct", _) => {
                let clear = battle.map(|(stage, rank, _)| (stage, rank));
                let value = some_or!(stage_records::edition_progress(state, meta, saved, clear), return Ok(false));
                let target = if meta.template == "CompleteAnyStage" { 1 } else { target_of(meta) };
                (target, value)
            }
            ("CompleteStageCondition", "8" | "10" | "11") => {
                let reached = battle.is_some_and(|(stage, rank, info)| {
                    param(2).split('^').any(|id| id == stage)
                        && param(1).parse::<i64>().is_ok_and(|gate| rank >= gate)
                        && activity_stage_condition(meta, info)
                });
                (1, saved.max(i64::from(reached)))
            }
            _ => return Ok(false),
        };
        if target <= 0 {
            return Ok(false);
        }
        write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
    }
}
