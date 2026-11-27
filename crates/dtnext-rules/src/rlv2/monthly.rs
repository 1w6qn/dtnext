//! 黑流树海更新期委托与实践者报酬。样本共用堆栈上限，任务进度与领取标记独立。

use super::*;
use crate::grant::{grant_rewards_with_chars, RewardBundle};

const THEME: &str = "rogue_6";
const JIYUAN: &str = "rogue_5";
const REFRESH_LIMIT: i64 = 4;

fn detail<'a>(pkg: &'a Package, theme: &str) -> Option<Record<'a>> {
    pkg.record(RLV2_TABLE, RLV2_DETAILS, theme)
}

fn stored_at(pkg: &Package, theme: &str) -> Option<i64> {
    pkg.record(RLV2_TABLE, "Topics", theme)?
        .i64("FullStoredTime")
        .filter(|&t| t > 0)
}

fn update_id<'a>(pkg: &'a Package, detail: &Record<'a>, theme: &str, now: i64) -> Option<&'a str> {
    let start = pkg.record(RLV2_TABLE, "Topics", theme)?.i64("StartTime")?;
    if now < start || stored_at(pkg, theme).is_some_and(|end| now >= end) {
        return None;
    }
    let updates = detail.list("Updates")?;
    (0..updates.len())
        .filter_map(|i| updates.table(i))
        .find(|row| {
            row.i64("TopicUpdateTime").is_some_and(|update| now >= update.max(start))
                && row.i64("TopicEndTime").is_some_and(|end| now < end)
        })?
        .str("UpdateId")
}

fn tasks<'a>(detail: &Record<'a>) -> impl Iterator<Item = Record<'a>> {
    detail
        .list("MonthMission")
        .into_iter()
        .flat_map(|rows| (0..rows.len()).filter_map(move |i| rows.table(i)))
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
            (target > 0 && weight > 0).then_some((id, target, weight))
        })
        .collect();
    let total: i64 = pool.iter().map(|&(_, _, weight)| weight).sum();
    let mut pick = (rng.next_f64() * total as f64) as i64;
    let (id, target, _) = pool.into_iter().find(|&(_, _, weight)| {
        pick -= weight;
        pick < 0
    })?;
    let class = ["NONE", "C", "B", "A"][class as usize];
    Some(json!({"type":class,"mission":{"type":class,"id":id,"target":target,"value":0,"state":0}}))
}

fn initial_missions(
    detail: &Record<'_>,
    update: &str,
    rng: &mut SeededRng,
) -> Result<Value, RuleError> {
    let mut list = Vec::new();
    let mut excluded = Vec::new();
    for class in [3, 2, 1, 1] {
        let slot = draw_task(detail, class, &excluded, rng)
            .ok_or_else(|| RuleError::internal("黑流树海委托池不足"))?;
        excluded.push(
            slot["mission"]["id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
        list.push(slot);
    }
    Ok(json!({"updateId":update,"refresh":0,"list":list}))
}

fn current_period(
    pkg: &Package,
    detail: &Record<'_>,
    now: i64,
    theme: &str,
    mission: &Value,
) -> Result<Option<Value>, RuleError> {
    let Some(update) = update_id(pkg, detail, theme, now) else {
        return Ok(None);
    };
    if mission["updateId"].as_str() == Some(update)
        && mission["list"]
            .as_array()
            .is_some_and(|rows| rows.len() == 4)
    {
        return Ok(Some(mission.clone()));
    }
    let mut rng = SeededRng::new(seed(now, theme, update));
    initial_missions(detail, update, &mut rng).map(Some)
}

pub(super) fn initialise_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    initialise_theme_missions(state, pkg, THEME, now)
}

pub(super) fn initialise_theme_missions(
    state: &mut PlayerState, pkg: &Package, theme: &str, now: i64,
) -> Result<(), RuleError> {
    let Some(detail) = detail(pkg, theme) else {
        return Ok(());
    };
    let path = ["rlv2", "outer", theme, "mission"];
    let mission = state.get(&path).unwrap_or(Value::Null);
    let updated = current_period(pkg, &detail, now, theme, &mission)?
        .unwrap_or_else(|| json!({"updateId":"","refresh":0,"list":[]}));
    if updated != mission {
        state.set_value(&path, updated)?;
    }
    Ok(())
}

pub fn refresh_month_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    index: i64,
) -> Result<bool, RuleError> {
    if !matches!(theme, THEME | JIYUAN) || current_theme(state).is_some() {
        return Ok(false);
    }
    let Some(detail) = detail(pkg, theme) else {
        return Ok(false);
    };
    let path = ["rlv2", "outer", theme, "mission"];
    let original = state.get(&path).unwrap_or(Value::Null);
    let Some(mut mission) = current_period(pkg, &detail, now, theme, &original)? else {
        return Ok(false);
    };
    if original != mission {
        state.set_value(&path, mission)?;
        return Ok(true);
    }
    let refresh = mission["refresh"].as_i64().unwrap_or(0);
    let Some(rows) = mission["list"].as_array_mut() else {
        return Ok(false);
    };
    let Some(i) = usize::try_from(index).ok().filter(|&i| i < rows.len()) else {
        return Ok(false);
    };
    if refresh >= REFRESH_LIMIT || rows[i]["mission"]["state"].as_i64() == Some(2) {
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
    let mut rng = SeededRng::new(seed(now, theme, &format!("mission|{index}|{refresh}")));
    let Some(slot) = draw_task(&detail, class, &excluded, &mut rng) else {
        return Ok(false);
    };
    rows[i] = slot;
    mission["refresh"] = json!(refresh + 1);
    state.set_value(&path, mission)?;
    Ok(true)
}

fn run_count(state: &mut PlayerState, key: &str) -> i64 {
    crate::ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
}

fn task_progress(state: &mut PlayerState, row: &Record<'_>, won: bool) -> Option<i64> {
    let args = row.list("ParamList")?;
    let parameter = args.str(1).unwrap_or("");
    let keyed = |state: &mut PlayerState, branch: &str| {
        parameter
            .split(',')
            .filter(|s| !s.is_empty())
            .map(|key| crate::ext::ext_get_i64(state, &["rlv2", "run", branch, key]).unwrap_or(0))
            .sum()
    };
    let counter = match row.str("Template")? {
        "KillCerternEnemy" => return Some(keyed(state, "enemyKills")),
        "PassBattleStage" => return Some(keyed(state, "wonStages")),
        "PassNodeSkyType" => return Some(keyed(state, "visitedSkyNodeTypes")),
        "PassNodeType" => return Some(keyed(state, "visitedNodeTypes")),
        "PassEnding" => return Some(i64::from(won)),
        "PassFloor" => return Some(run_count(state, "passedZones") + i64::from(won)),
        "GainItem" if parameter == "RELIC" => "gainedRelics",
        "GainItem" if parameter == "ACTIVE_TOOL" => "activeTools",
        "GainCharacter" => {
            // hiredChars already includes temporary recruits; tempRecruits is their subset.
            return Some(
                run_count(state, "hiredChars")
                    .saturating_add(run_count(state, "assistRecruits")),
            );
        }
        "KillEnemy" => "killEnemy",
        "PassNode" => "visitedNodes",
        "AccelerateCharacter" => "upgradedChars",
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

pub(crate) fn settle_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    start: i64,
    theme: &str,
    outer: &mut Value,
    won: bool,
    available: i64,
) -> Result<i64, RuleError> {
    let Some(detail) = detail(pkg, theme) else {
        return Ok(0);
    };
    let Some(mut mission) = current_period(pkg, &detail, now, theme, &outer["mission"])? else {
        outer["mission"] = json!({"updateId":"","refresh":0,"list":[]});
        return Ok(0);
    };
    let mut earned = 0_i64;
    if available > 0 && update_id(pkg, &detail, theme, start) == mission["updateId"].as_str() {
        let rows: std::collections::BTreeMap<_, _> = tasks(&detail)
            .filter_map(|row| Some((row.str("Id")?, row)))
            .collect();
        for slot in mission["list"].as_array_mut().into_iter().flatten() {
            let task = &mut slot["mission"];
            if task["state"].as_i64() == Some(2) {
                continue;
            }
            let Some(row) = task["id"].as_str().and_then(|id| rows.get(id)) else {
                continue;
            };
            let Some(progress) = task_progress(state, row, won).filter(|&n| n > 0) else {
                continue;
            };
            let target = task["target"].as_i64().unwrap_or(i64::MAX);
            let value = task["value"]
                .as_i64()
                .unwrap_or(0)
                .saturating_add(progress)
                .min(target);
            task["value"] = json!(value);
            if value >= target {
                task["state"] = json!(2);
                earned = earned.saturating_add(row.i64("TokenRewardNum").unwrap_or(0));
            }
        }
    }
    outer["mission"] = mission;
    Ok(earned.min(available))
}

fn month_squad<'a>(detail: &Record<'a>, id: &str) -> Option<Record<'a>> {
    scrap::row(detail, "MonthSquad", id)
}

pub(super) fn practitioner<'a>(
    pkg: &'a Package,
    detail: &Record<'a>,
    id: &str,
    now: i64,
) -> Option<&'a str> {
    monthly_character(pkg, detail, THEME, id, now)
}

pub(super) fn monthly_character<'a>(
    pkg: &'a Package, detail: &Record<'a>, theme: &str, id: &str, now: i64,
) -> Option<&'a str> {
    let topic = pkg.record(RLV2_TABLE, "Topics", theme)?;
    if now < topic.i64("StartTime")? {
        return None;
    }
    let row = month_squad(detail, id)?;
    if !stored_at(pkg, theme).is_some_and(|end| now >= end)
        && !(row.i64("StartTime").is_some_and(|start| now >= start)
            && row.i64("EndTime").is_some_and(|end| now < end))
    {
        return None;
    }
    row.list("TeamChars")?.table(0)?.str("TeamCharId")
}

fn practitioner_task(char_id: &str) -> (&'static str, &str) {
    // MonthSquad 只提供任务文案；技能型委托绑定技能 ID，不能按任意技能触发判定。
    match char_id {
        "char_4234_pedro" => ("skillTriggers", "skchr_pedro_2"),
        "char_4229_aphris" => ("skillTriggers", "skchr_aphris_3"),
        "char_4105_almond" => ("skillTriggers", "skchr_almond_2"),
        "char_4121_zuole" => ("skillTriggers", "skchr_zuole_3"),
        "char_2023_ling" => ("summonDeployments", "char_2023_ling"),
        "char_2024_chyue" => ("skillTriggers", "skchr_chyue_3"),
        "char_2026_yu" => ("skillTriggers", "skchr_yu_3"),
        _ => ("charDeployments", char_id),
    }
}

pub(crate) fn settle_practitioner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    start: i64,
    theme: &str,
    id: &str,
    outer: &mut Value,
    points: i64,
    cap: i64,
) -> Result<Option<Value>, RuleError> {
    let Some(detail) = detail(pkg, theme) else {
        return Ok(None);
    };
    let Some(row) = month_squad(&detail, id) else {
        return Ok(None);
    };
    let Some(char_id) = monthly_character(pkg, &detail, theme, id, start) else {
        return Ok(None);
    };
    let (kind, target_id) = practitioner_task(char_id);
    let target = if matches!(char_id, "char_2023_ling" | "char_2024_chyue") { 20 } else { 10 };
    let delta = crate::ext::ext_get_i64(state, &["rlv2", "run", kind, target_id]).unwrap_or(0);
    if !outer["monthTeam"].is_object() {
        outer["monthTeam"] = json!({"reward":{},"mission":{}});
    }
    let team = &mut outer["monthTeam"];
    let before = team["reward"][id].as_i64() == Some(1);
    let progress = team["mission"][id][0]
        .as_i64()
        .unwrap_or(0)
        .saturating_add(delta)
        .min(target);
    let complete = before || progress >= target;
    let mut items = Vec::new();
    let mut to = points;
    if !before && complete {
        let rewards = row
            .list("Items")
            .map(|list| RewardBundle::from_list(pkg, list))
            .unwrap_or_default();
        grant_rewards_with_chars(state, pkg, now, &rewards)?;
        items = rewards
            .iter()
            .map(|r| json!({"id":r.id,"count":r.count,"type":r.item_type}))
            .collect();
        team["reward"][id] = json!(1);
        if update_id(pkg, &detail, theme, now).is_some() && row.i64("EndTime").is_some_and(|end| now < end)
        {
            to = points
                .saturating_add(row.i64("TokenRewardNum").unwrap_or(0))
                .min(cap)
                .max(points);
        }
    }
    let process = if theme == JIYUAN { json!([progress, target]) } else { json!([progress]) };
    team["mission"][id] = process.clone();
    Ok(Some(json!({
        "bp":{"cnt":to-points,"from":points,"to":to},"gp":0,"items":items,
        "mission":{"before":before,"complete":complete,"process":process},
    })))
}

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
