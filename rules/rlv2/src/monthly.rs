use dtnext_rules_core::prelude::*;
use super::*;

mod authored;
pub(in crate::rlv2) use authored::objective::month_objective;
pub(in crate::rlv2) use authored::{
    dungeon_entered, entered_first_zone, note_gold_spent, note_item_gain,
    note_item_use, record_chaos_change, transit_completed, visit_water_node,
};

const THEME: &str = "rogue_6";
const ROGUE_4: &str = "rogue_4";

fn detail<'a>(pkg: &'a Package, theme: &str) -> Option<Record<'a>> {
    pkg.rogue_detail(theme)
}

/// Month objectives and collection unlocks have independent per-mode flags.
pub(in crate::rlv2) fn mode_tracks_objectives(pkg: &Package, game: &Value) -> bool {
    let (Some(theme), Some(mode), Some(grade)) = (
        game["theme"].as_str(), game["mode"].as_str(), game["modeGrade"].as_i64(),
    ) else { return false; };
    let Some(mode) = super::runtime::profile::Mode::parse(mode) else { return false; };
    pkg.rogue_detail(theme)
        .and_then(|detail| common::difficulty(&detail, mode.id(), grade))
        .is_some_and(|row| row.bool("DoMonthTask") == Some(true))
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
    if stored_at(pkg, theme).is_some_and(|end| now >= end) {
        return true;
    }
    row.i64("StartTime").is_some_and(|start| now >= topic_start.max(start))
        && row.i64("EndTime").is_some_and(|end| now < end)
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
            (target > 0 && weight > 0).then_some(((id, target, task.str("Template")?), weight))
        })
        .collect();
    let total: i64 = pool.iter().map(|&(_, weight)| weight).sum();
    let pick = (rng.next_f64() * total as f64) as i64;
    let (id, target, template) = crate::random::weighted_at(pick, pool)?;
    let class = ["NONE", "C", "B", "A"][class as usize];
    let mission = json!({"type":class,"tmpl":template,"id":id,"target":target,"value":0,"state":0});
    Some(json!({"type":class,"mission":mission}))
}

fn initial_missions(pkg: &Package, detail: &Record<'_>, update: &str, rng: &mut SeededRng) -> RuleResult<Value> {
    let refresh = pkg.rogue_root().and_then(|root| root.table("Constant"))
        .or_internal("缺少集成战略常量")?.require_i64("MonthlyTaskManualRefreshLimit")?;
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
    Ok(json!({"updateId":update,"refresh":refresh,"list":list}))
}

fn mission_seed(state: &mut PlayerState, theme: &str, update: &str, key: &str) -> u64 {
    let uid = state.get(&["status", "uid"]).unwrap_or_default();
    seed(0, "monthly", &format!("{uid}|{theme}|{update}|{key}"))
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
    let mut rng = SeededRng::new(mission_seed(state, theme, update, "initial"));
    initial_missions(pkg, detail, update, &mut rng).map(Some)
}

fn inactive_missions() -> Value {
    json!({"updateId":"","refresh":0,"list":[]})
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
    let updated = current_period(state, pkg, &detail, now, theme, &mission)?.unwrap_or_else(inactive_missions);
    if updated != mission {
        state.set_value(&path, updated)?;
    }
    initialise_month_squads(state, pkg, &detail, theme, now)
}

fn initialise_month_squads<'a>(
    state: &mut PlayerState, pkg: &'a Package, detail: &Record<'a>, theme: &str, now: i64,
) -> RuleResult {
    let start = pkg.rogue_topic(theme).or_internal("缺少集成战略主题")?.require_i64("StartTime")?;
    if now < start {
        return Ok(());
    }
    let path = ["rlv2", "outer", theme, "monthTeam"];
    let previous = state.get(&path).unwrap_or_default();
    let mut team = previous.clone();
    for field in ["mission", "reward"] {
        if team[field].is_null() {
            team[field] = json!({});
        }
    }
    let mut valid = Vec::new();
    for (id, row) in dtnext_data::record::key_values(detail.list("MonthSquad")) {
        if row.require_i64("StartTime")? > now {
            continue;
        }
        if month_available(pkg, theme, &row, now) {
            valid.push(id);
        }
        let chat = row.require_str("ChatId")?;
        state.set_if_missing(&["rlv2", "outer", theme, "collect", "chat", chat], || json!(0))?;
        state.set_if_missing(&["rlv2", "outer", theme, "collect", "chatV2", chat], || json!([]))?;
        if row.nonempty_str("TaskDes").is_some() && team["mission"][id][1].is_null() {
            let task = authored::objective::Objective::from_row(pkg, &row).or_internal("月度小队任务配置无效")?;
            let progress = team["mission"][id][0].i64_or_zero();
            team["mission"][id] = json!([progress, task.goal]);
        }
    }
    team["valid"] = json!(valid);
    if team != previous {
        state.set_value(&path, team)?;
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
    let cap = super::sample_cap(pkg, theme, now).or_internal("里程碑上限配置无效")?;
    if state.get_i64_or_zero(&["rlv2", "outer", theme, "bp", "point"]) >= cap {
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
    let refresh = mission["refresh"].i64_or_zero();
    let update = mission["updateId"].str_or_empty().to_owned();
    let rows = some_or!(mission["list"].as_array_mut(), return Ok(false));
    let i = some_or!(usize::try_from(index).ok().filter(|&i| i < rows.len()), return Ok(false));
    if refresh <= 0 || mission_complete(&rows[i]["mission"]) {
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
    let mut rng = SeededRng::new(mission_seed(state, theme, &update, &format!("{index}|{refresh}")));
    let slot = some_or!(draw_task(&detail, class, &excluded, &mut rng), return Ok(false));
    rows[i] = slot;
    mission["refresh"] = json!(refresh - 1);
    state.set_value(&path, mission)?;
    Ok(true)
}

fn mission_complete(task: &Value) -> bool {
    task["state"].i64_or_zero() != 0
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
        common::run_counts(state, branch, parameter.split(',').filter(|s| !s.is_empty())).sum()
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
        "PassFloor" => return Some(common::run_count(state, "passedZones") + i64::from(won)),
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
    Some(common::run_count(state, counter))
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
        outer["mission"] = inactive_missions();
        return Ok(0);
    };
    if won {
        authored::terminal_floor(state, pkg, theme, now)?;
    }
    let mut earned = 0_i64;
    if available > 0 && update_id(pkg, &detail, theme, start) == mission["updateId"].as_str() {
        let rows: std::collections::BTreeMap<_, _> = tasks(&detail)
            .filter_map(|row| Some((row.str("Id")?, row)))
            .collect();
        for slot in mission["list"].as_array_mut().into_iter().flatten() {
            let task = &mut slot["mission"];
            if mission_complete(task) {
                continue;
            }
            let row = some_or!(task["id"].as_str().and_then(|id| rows.get(id)), continue);
            let progress = some_or!(task_progress(state, row, theme, record, won).filter(|&n| n > 0), continue);
            let target = task["target"].as_i64().unwrap_or(i64::MAX);
            let value = task["value"].i64_or_zero().saturating_add(progress);
            task["value"] = json!(value);
            if value >= target {
                task["state"] = json!(1);
                earned = earned.saturating_add(row.require_i64("TokenRewardNum")?);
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
