use dtnext_rules_core::prelude::*;
use super::*;

mod authored;
pub(in crate::rlv2) use authored::objective::month_objective;
pub(in crate::rlv2) use authored::{
    dungeon_entered, entered_first_zone, note_gold_spent, note_inventory_gain, note_item_gain,
    note_item_use, note_recruit_hope, record_chaos_change, transit_completed, visit_water_node,
};

const THEME: &str = "rogue_6";
const ROGUE_4: &str = "rogue_4";

fn detail<'a>(pkg: &'a Package, theme: &str) -> Option<Record<'a>> {
    pkg.rogue_detail(theme)
}

/// Month objectives and collection unlocks have independent per-mode flags.
pub(in crate::rlv2) fn mode_tracks_objectives(pkg: &Package, game: &Value) -> bool {
    let Some(detail) = game["theme"].as_str().and_then(|theme| pkg.rogue_detail(theme)) else { return false };
    super::runtime::profile::ModePolicy::for_game(&detail, game).is_some_and(|policy| policy.month_tasks)
}

fn stored_at(pkg: &Package, theme: &str) -> Option<i64> {
    pkg.rogue_topic(theme)?
        .i64("FullStoredTime")
        .filter(|&t| t > 0)
}

pub(super) fn month_available(pkg: &Package, theme: &str, row: &Record<'_>, now: i64) -> bool {
    let Some(topic_start) = pkg.rogue_topic(theme).and_then(|topic| topic.i64("StartTime")) else {
        return false;
    };
    if now < topic_start {
        return false;
    }
    // The first squad omits its zero-valued FlatBuffers StartTime.
    let start = row.i64("StartTime").or_else(|| {
        let field = pkg.class(row.class_name())?.field("StartTime")?;
        (row.pos() != 0 && matches!(field.kind, dtnext_data::schema::Kind::Int(_))).then_some(0)
    });
    start.is_some_and(|start| now >= topic_start.max(start))
        && (stored_at(pkg, theme).is_some_and(|end| now >= end)
            || row.i64("EndTime").is_some_and(|end| now < end))
}

pub(super) fn update_id<'a>(pkg: &'a Package, detail: &Record<'a>, theme: &str, now: i64) -> Option<&'a str> {
    let start = pkg.rogue_topic(theme)?.i64("StartTime")?;
    if now < start || stored_at(pkg, theme).is_some_and(|end| now >= end) {
        return None;
    }
    let updates = detail.list("Updates")?;
    updates.records()
        .find(|row| {
            row.i64("TopicUpdateTime").is_some_and(|update| now >= update.max(start))
                && row.i64("TopicEndTime").is_some_and(|end| now < end)
        })?
        .str("UpdateId")
}

fn tasks<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> {
    detail.records("MonthMission")
}

fn draw_task(
    detail: &Record<'_>,
    class: i64,
    excluded: &[String],
    rng: &mut SeededRng,
) -> Option<Value> {
    let pool: Vec<_> = tasks(detail)
        .filter(|task| task.i64("TaskClass") == Some(class))
        .filter_map(|task| {
            let id = task.str("Id")?;
            if excluded.iter().any(|used| used == id) {
                return None;
            }
            let target = task.list("ParamList")?.str(0)?.parse::<i64>().ok()?;
            let weight = task.i64("InnerClassWeight")?.max(0);
            (target > 0 && weight > 0).then_some((id, target, weight, task.str("Template")?))
        })
        .collect();
    let total: i64 = pool.iter().map(|&(_, _, weight, _)| weight).sum();
    let mut pick = (rng.next_f64() * total as f64) as i64;
    let (id, target, _, template) = pool.into_iter().find(|&(_, _, weight, _)| {
        pick -= weight;
        pick < 0
    })?;
    let class = ["NONE", "C", "B", "A"][class as usize];
    let mut mission = json!({"type":class,"id":id,"target":target,"value":0,"state":0});
    if id.starts_with("rogue_4_") {
        mission["tmpl"] = json!(template);
    }
    Some(json!({"type":class,"mission":mission}))
}

fn initial_missions(detail: &Record<'_>, update: &str, rng: &mut SeededRng) -> RuleResult<Value> {
    let mut list = Vec::new();
    let mut excluded = Vec::new();
    for class in [3, 2, 1, 1] {
        let slot = draw_task(detail, class, &excluded, rng).or_internal("集成战略委托池不足")?;
        excluded.push(
            slot["mission"]["id"].str_or_empty()
                .to_owned(),
        );
        list.push(slot);
    }
    Ok(json!({"updateId":update,"refresh":0,"list":list}))
}

fn mission_rng(state: &mut PlayerState, theme: &str, period: &str, address: &str) -> SeededRng {
    let account = state.get(&["status","uid"]).unwrap_or(Value::Null);
    SeededRng::new(seed(0, theme, &format!("monthly|{period}|{account}|{address}")))
}

fn current_period(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    now: i64,
    theme: &str,
    mission: &Value,
) -> RuleResult<Option<Value>> {
    let update = some_or!(update_id(pkg, detail, theme, now), return Ok(None));
    if mission["updateId"].as_str() == Some(update)
        && mission["list"]
            .as_array()
            .is_some_and(|rows| rows.len() == 4)
    {
        return Ok(Some(mission.clone()));
    }
    let mut rng = mission_rng(state, theme, update, "initial");
    initial_missions(detail, update, &mut rng).map(Some)
}

pub(super) fn initialise_missions(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    initialise_theme_missions(state, pkg, THEME, now)
}

pub(super) fn initialise_theme_missions(
    state: &mut PlayerState, pkg: &Package, theme: &str, now: i64,
) -> RuleResult {
    let detail = some_or!(detail(pkg, theme), return Ok(()));
    let path = ["rlv2", "outer", theme, "mission"];
    let mission = state.get(&path).unwrap_or(Value::Null);
    let updated = current_period(state, pkg, &detail, now, theme, &mission)?;
    if let Some(updated) = updated.or_else(|| (theme != ROGUE_4).then(|| json!({"updateId":"","refresh":0,"list":[]}))) {
        if updated != mission {
            state.set_value(&path, updated)?;
        }
    }
    Ok(())
}

pub fn refresh_month_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    index: i64,
) -> RuleResult<bool> {
    if super::runtime::profile::Topic::parse(theme).is_none() || current_theme(state).is_some() {
        return Ok(false);
    }
    if !super::common::topic_open(state, pkg, theme, now) {
        return Ok(false);
    }
    let detail = some_or!(detail(pkg, theme), return Ok(false));
    let path = ["rlv2", "outer", theme, "mission"];
    let original = state.get(&path).unwrap_or(Value::Null);
    let mut mission = some_or!(current_period(state, pkg, &detail, now, theme, &original)?, return Ok(false));
    if original != mission {
        state.set_value(&path, mission)?;
        return Ok(true);
    }
    let period = mission["updateId"].str_or_empty().to_owned();
    let refresh = mission["refresh"].i64_or_zero();
    let rows = some_or!(mission["list"].as_array_mut(), return Ok(false));
    let i = some_or!(usize::try_from(index).ok().filter(|&i| i < rows.len()), return Ok(false));
    let Some(refresh_limit) = pkg.rogue_root()
        .and_then(|root| root.table("Constant"))
        .and_then(|constant| constant.i64("MonthlyTaskManualRefreshLimit"))
        .filter(|&limit| limit > 0)
    else {
        return Ok(false);
    };
    if refresh >= refresh_limit || mission_complete(&rows[i]["mission"], theme) {
        return Ok(false);
    }
    let class = match rows[i]["type"].as_str() {
        Some("A") => 3,
        Some("B") => 2,
        Some("C") => 1,
        _ => return Ok(false),
    };
    let excluded: Vec<_> = rows
        .iter()
        .filter_map(|row| row["mission"]["id"].as_str().map(str::to_owned))
        .collect();
    let mut rng = mission_rng(state, theme, &period, &format!("refresh|{refresh}|{index}"));
    let slot = some_or!(draw_task(&detail, class, &excluded, &mut rng), return Ok(false));
    rows[i] = slot;
    mission["refresh"] = json!(refresh + 1);
    state.set_value(&path, mission)?;
    Ok(true)
}

fn mission_complete(task: &Value, theme: &str) -> bool {
    let status = task["state"].i64_or_zero();
    status == 2 || (theme == ROGUE_4 && status == 1
        && task["value"].as_i64().zip(task["target"].as_i64()).is_some_and(|(value, target)| value >= target))
}

fn run_count(state: &mut PlayerState, key: &str) -> i64 {
    crate::ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
}

const CLEARED_GRID_ZONES: &[&str] = &["rlv2", "run", "monthlyClearedGridZones"];
const HUNT_VICTORIES: &str = "monthlyHuntVictories";

/// A real main-grid exit (or verified ending) completes a zone once. The
/// legacy score counter also includes travel that is not a completed zone.
pub(in crate::rlv2) fn record_completed_grid_zone(
    state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64,
) -> RuleResult {
    let game = &current["game"];
    let key = zone.to_string();
    let mapped = &current["map"]["zones"][&key];
    if game["theme"] == THEME && (1000..1006).contains(&zone)
        && mapped["index"].as_i64() == Some(zone) && mode_tracks_objectives(pkg, game)
    {
        let path = [CLEARED_GRID_ZONES, &[key.as_str()]].concat();
        crate::ext::ext_set_i64(state, &path, 1)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn note_hunt_victory(
    state: &mut PlayerState, pkg: &Package, game: &Value, stage: &str,
) {
    if game["theme"] == THEME && authored::starts_in_active_period(pkg, game) {
        run_counter_add(state, &[HUNT_VICTORIES, stage], 1);
    }
}

fn task_progress(
    state: &mut PlayerState, row: &Record<'_>, theme: &str, record: &Value, won: bool,
) -> Option<i64> {
    let args = row.list("ParamList")?;
    let parameter = args.str(1).unwrap_or("");
    let keyed = |state: &mut PlayerState, branch: &str| {
        parameter
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|key| crate::ext::ext_get_i64(state, &["rlv2", "run", branch, key]).unwrap_or(0))
            .sum()
    };
    let template = row.str("Template")?;
    if let Some(progress) = authored::mission_fact(state, theme, record, template, parameter) {
        return Some(progress);
    }
    if theme == ROGUE_4 {
        let count = |key| record[key].i64_or_zero();
        match template {
            "PassNodeType" => return Some(parameter.split(',')
                .map(|kind| record["cntArrivedNodeType"][kind].i64_or_zero()).sum()),
            "PassNode" => return Some(count("cntArrivedNode")),
            "BuyItemInStore" => return Some(count("cntShopBuy")),
            _ => {}
        }
    }
    let counter = match template {
        "KillCerternEnemy" | "KillBoss" => return Some(keyed(state, "enemyKills")),
        "UseAlchemy" => return Some(super::rogue_4_progress::run_count(state, "alchemy")),
        "TempUpgrade" => return Some(super::rogue_4_progress::run_count(state, "tempUpgrade")),
        "OpenRoad" => return Some(super::rogue_4_progress::run_count(state, "openRoad")),
        "PassBattleStage" if theme == THEME && row.str("Id") == Some("rogue_6_task_29") => {
            return Some(keyed(state, HUNT_VICTORIES));
        }
        "PassBattleStage" => return Some(keyed(state, "wonStages")),
        "PassNodeSkyType" => return Some(keyed(state, "visitedSkyNodeTypes")),
        "PassNodeType" => return Some(keyed(state, "visitedNodeTypes")),
        "PassEnding" => return Some(i64::from(won)),
        "PassFloor" if theme == THEME => return Some(crate::ext::ext_get(state, CLEARED_GRID_ZONES)
            .map_or(0, |zones| zones.object_values().filter(|fact| fact.as_i64() == Some(1)).count() as i64)),
        "PassFloor" => return Some(run_count(state, "passedZones") + i64::from(won)),
        "GainItem" if parameter == "RELIC" => "gainedRelics",
        "GainItem" if parameter == "ACTIVE_TOOL" => "activeTools",
        "GainCharacter" => "hiredChars",
        "KillEnemy" => "killEnemy",
        "PassNode" => "visitedNodes",
        "AccelerateCharacter" => "upgradeChar",
        "UseGold" => "goldSpent",
        "AccelerateLevel" => "levelUps",
        "BuyItemInStore" => "shopBuy",
        "UsePopulation" => "hopeSpent",
        "FreeGainCharacter" => "tempRecruits",
        "CntBattlePawn" => "deployments",
        "MoveByScrap" => "scrapMoves",
        "SoldItemInStore" if parameter == "SCRAP" => "soldScraps",
        "HelpfulGainCharacter" => "assistRecruits",
        "PerfectBattle" => "perfectBattle",
        "GrowSeed" => "seedsGrown",
        "SaveGold" => "bankPut",
        "CopperDraw" => "copperDraws",
        "CandleCharacter" => "candledChars",
        _ => return None,
    };
    Some(run_count(state, counter))
}

pub(super) fn freeze_mission_period(state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, theme: &str, now: i64) -> RuleResult {
    let period = update_id(pkg, detail, theme, now).unwrap_or("");
    crate::ext::ext_set(state, &["rlv2","run","missionPeriod"], json!(period))?;
    Ok(())
}

fn run_mission_period(state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, theme: &str, start: i64) -> Option<String> {
    match crate::ext::ext_get(state, &["rlv2","run","missionPeriod"]) {
        Some(frozen) => frozen.as_str().filter(|id| !id.is_empty()).map(str::to_owned),
        None => update_id(pkg, detail, theme, start).map(str::to_owned),
    }
}

pub(crate) fn settle_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    start: i64,
    theme: &str,
    outer: &mut Value,
    record: &Value,
    won: bool,
    available: i64,
) -> RuleResult<i64> {
    let detail = some_or!(detail(pkg, theme), return Ok(0));
    let Some(mut mission) = current_period(state, pkg, &detail, now, theme, &outer["mission"])? else {
        if theme != ROGUE_4 {
            outer["mission"] = json!({"updateId":"","refresh":0,"list":[]});
        }
        return Ok(0);
    };
    if won {
        authored::terminal_floor(state, pkg, theme, now)?;
    }
    let mut earned = 0_i64;
    if run_mission_period(state, pkg, &detail, theme, start).as_deref() == mission["updateId"].as_str() {
        let rows: std::collections::BTreeMap<_, _> = tasks(&detail)
            .filter_map(|row| Some((row.str("Id")?, row)))
            .collect();
        for slot in mission["list"].as_array_mut().into_iter().flatten() {
            let task = &mut slot["mission"];
            if mission_complete(task, theme) {
                continue;
            }
            let row = some_or!(task["id"].as_str().and_then(|id| rows.get(id)), continue);
            let progress = some_or!(task_progress(state, row, theme, record, won).filter(|&n| n > 0), continue);
            let target = task["target"].as_i64().unwrap_or(i64::MAX);
            let value = task["value"].i64_or_zero().saturating_add(progress);
            task["value"] = json!(value);
            if value >= target {
                task["state"] = json!(if theme == ROGUE_4 { 1 } else { 2 });
                earned = earned.saturating_add(row.i64_or_zero("TokenRewardNum"));
            }
        }
    }
    outer["mission"] = mission;
    Ok(earned.min(available))
}

fn month_squad<'a>(detail: &Record<'a>, id: &str) -> Option<Record<'a>> {
    detail.dict_record("MonthSquad", id)
}

pub(super) fn narrator<'a>(
    pkg: &'a Package, detail: &Record<'a>, id: &str, now: i64,
) -> Option<&'a str> {
    monthly_character(pkg, detail, ROGUE_4, id, now)
}

pub(super) fn monthly_character<'a>(
    pkg: &'a Package, detail: &Record<'a>, theme: &str, id: &str, now: i64,
) -> Option<&'a str> {
    monthly_member(pkg, detail, theme, id, now).map(|member| member.id)
}

pub(super) fn monthly_member<'a>(
    pkg: &'a Package, detail: &Record<'a>, theme: &str, id: &str, now: i64,
) -> Option<super::starting_character::Member<'a>> {
    let row = month_squad(detail, id)?;
    if !month_available(pkg, theme, &row, now) {
        return None;
    }
    super::starting_character::Member::from_month(row.list("TeamChars")?.table(0)?)
}

pub(in crate::rlv2) fn build_character(
    pkg: &Package, theme: &str, member: super::starting_character::Member<'_>,
) -> RuleResult<Value> {
    super::starting_character::build(pkg, theme, member, 1, "MONTHLY", true)
}

pub(super) fn practitioner_progress(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>,
    start: i64, theme: &str, id: &str, outer: &mut Value,
) -> Option<(i64, i64)> {
    let task = month_objective(pkg, detail, theme, id, start)?;
    let target = task.goal;
    let delta = task.run_progress(state);
    if !outer["monthTeam"].is_object() {
        outer["monthTeam"] = json!({"reward":{},"mission":{}});
    }
    let team = &mut outer["monthTeam"];
    let previous = team["mission"][id][0].i64_or_zero();
    let progress = if theme == ROGUE_4 {
        if team["reward"][id].as_i64() == Some(1) { previous }
        else { previous.saturating_add(delta.max(0)) }
    } else {
        previous.saturating_add(delta).min(target)
    };
    Some((progress, target))
}

pub(super) use authored::project_chat;

pub(super) fn visit_node(state: &mut PlayerState, pkg: &Package, kind: i64) {
    if kind == 0 || kind == 268_435_456 {
        return;
    }
    run_counter_add(state, &["visitedNodes"], 1);
    if kind != 134_217_728 {
        if let Some(name) = pkg.enum_name("enum__Torappu_RoguelikeEventType", kind) {
            run_counter_add(state, &["visitedNodeTypes", name], 1);
        }
    }
}
