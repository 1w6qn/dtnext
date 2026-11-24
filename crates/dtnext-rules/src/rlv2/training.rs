//! 特勤培训：记录局内事实，整局结算后按模式与实际难度累计。
use super::*;
use std::collections::BTreeSet;

const RUN: &[&str] = &["rlv2", "run", "training"];
const RADIAN_EVENT: &str = "radian_kill_enemy_dylbhm";

pub(crate) fn owned_at_start(state: &mut PlayerState, theme: &str) -> bool {
    super::training_effects::owned_at_start(state, theme)
}

fn operator(theme: &str) -> Option<&'static str> {
    match theme {
        "rogue_5" => Some("char_4195_radian"),
        "rogue_6" => Some("char_4230_mcnist"),
        _ => None,
    }
}

pub(super) fn jiyuan_ending(pkg: &Package, stage: &str) -> Option<String> {
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, "rogue_5")?;
    let stages = detail.list("Stages")?;
    let boss = (0..stages.len()).find_map(|i| {
        let row = stages.table(i)?;
        (row.str("Key") == Some(stage))
            .then_some(row)?
            .table("Value")?
            .str("SpecialNodeId")
    })?;
    let endings = detail.list("Endings")?;
    (0..endings.len()).find_map(|i| {
        let row = endings.table(i)?;
        (row.table("Value")?.str("BossIconId") == Some(boss))
            .then(|| row.str("Key").map(str::to_owned))
            .flatten()
    })
}

/// 每名干员的局外事实，按 modes.<mode>.<实际难度> 分桶；缺项视为零。
pub fn training_progress(state: &mut PlayerState, operator_id: &str) -> Value {
    if !matches!(operator_id, "char_4195_radian" | "char_4230_mcnist") {
        return json!({});
    }
    crate::ext::ext_get(state, &["rlv2", "training", operator_id]).unwrap_or_else(|| json!({}))
}

fn normal(current: &Value) -> bool {
    current.pointer("/game/mode").and_then(Value::as_str) == Some("NORMAL") && relevant(current)
}

fn relevant(current: &Value) -> bool {
    current
        .pointer("/game/theme")
        .and_then(Value::as_str)
        .and_then(operator)
        .is_some()
        && current
            .pointer("/game/mode")
            .and_then(Value::as_str)
            .is_some()
}

fn add(target: &mut Value, delta: i64) {
    *target = json!(target.as_i64().unwrap_or(0).saturating_add(delta));
}

fn record(state: &mut PlayerState, key: &[&str], delta: i64) -> Result<(), RuleError> {
    if delta <= 0 {
        return Ok(());
    }
    let path: Vec<_> = RUN.iter().copied().chain(key.iter().copied()).collect();
    let total = crate::ext::ext_get_i64(state, &path)
        .unwrap_or(0)
        .saturating_add(delta);
    crate::ext::ext_set_i64(state, &path, total).map(drop)
}

pub(super) fn pass_zone(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
) -> Result<(), RuleError> {
    if !normal(current) {
        return Ok(());
    }
    let Some(zone_id) = current
        .pointer(&format!("/map/zones/{zone}/id"))
        .and_then(Value::as_str)
    else {
        return Ok(());
    };
    if !zone_id
        .strip_prefix("zone_")
        .is_some_and(|suffix| suffix.as_bytes().first().is_some_and(u8::is_ascii_digit))
    {
        return Ok(());
    }
    // 任务到达物理第 N 层，记已经通过的上一层 ID；不是新游标或网格窗口的索引。
    let zone_id = if zone_id == "zone_4_1" {
        "zone_4"
    } else {
        zone_id
    };
    crate::ext::ext_set_i64(state, &["rlv2", "run", "training", "zones", zone_id], 1).map(drop)
}

pub(super) fn node(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
    index: &str,
    kind: &str,
) -> Result<(), RuleError> {
    if !normal(current) {
        return Ok(());
    }
    let zone = zone.to_string();
    let path = [
        "rlv2",
        "run",
        "training",
        "seenNodes",
        zone.as_str(),
        index,
        kind,
    ];
    if crate::ext::ext_get_i64(state, &path).is_none() {
        crate::ext::ext_set_i64(state, &path, 1)?;
        record(state, &["nodes", kind], 1)?;
    }
    Ok(())
}

pub(super) fn nonbattle_node(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
    index: &str,
    kind: i64,
) -> Result<(), RuleError> {
    let theme = current["game"]["theme"].as_str();
    let name = match (theme, kind) {
        (Some("rogue_5"), 32)
            if current
                .pointer(&format!("/module/sky/zones/{zone}"))
                .is_none() =>
        {
            "INCIDENT"
        }
        (Some("rogue_6"), EV_PORTAL) => "PORTAL",
        (Some("rogue_6"), super::shop::RL06_SCRAP_SHOP) => "SCRAP_SHOP",
        (Some("rogue_6"), super::mercenary::NODE) => "EMPLOY",
        _ => return Ok(()),
    };
    node(state, current, zone, index, name)
}

pub(super) fn spent(
    state: &mut PlayerState,
    current: &Value,
    key: &str,
    count: i64,
) -> Result<(), RuleError> {
    if normal(current) {
        record(state, &[key], count)?;
    }
    Ok(())
}

pub(super) fn scraps_gained(
    state: &mut PlayerState,
    current: &Value,
    count: i64,
) -> Result<(), RuleError> {
    if relevant(current) {
        record(state, &["items", "SCRAP"], count)?;
    }
    Ok(())
}

pub(super) fn recruit(
    state: &mut PlayerState,
    current: &Value,
    result: &Value,
    candle: bool,
) -> Result<(), RuleError> {
    let Some(theme) = current.pointer("/game/theme").and_then(Value::as_str) else {
        return Ok(());
    };
    if !relevant(current) {
        return Ok(());
    }
    let Some(char_id) = result["charId"].as_str() else {
        return Ok(());
    };
    if candle && normal(current) {
        candle_acquired(state, char_id)?;
    }
    if Some(char_id) == operator(theme) {
        let upgrade = result["isUpgrade"].as_bool() == Some(true);
        if !upgrade {
            record(state, &["recruits", char_id], 1)?;
        }
        if upgrade || result["upgradePhase"].as_i64().unwrap_or(0) > 0 {
            record(state, &["upgrades", char_id], 1)?;
        }
    }
    Ok(())
}

pub(super) fn candle_acquired(state: &mut PlayerState, char_id: &str) -> Result<(), RuleError> {
    let path = ["rlv2", "run", "training", "candleChars", char_id];
    if crate::ext::ext_get_i64(state, &path).is_none() {
        crate::ext::ext_set_i64(state, &path, 1)?;
        record(state, &["candleTimes"], 1)?;
    }
    Ok(())
}

pub(super) fn candle_buff_for_ticket<'a>(
    pkg: &'a Package,
    theme: &str,
    ticket: &str,
) -> Option<&'a str> {
    if theme != "rogue_5" {
        return None;
    }
    let row = pkg
        .record(RLV2_TABLE, RLV2_MODULES, theme)?
        .table("Candle")?;
    let ids = row.list("CandleTicketIdList")?;
    (0..ids.len())
        .any(|i| ids.str(i) == Some(ticket))
        .then_some(())?;
    row.table("ModuleConsts")?.str("CandleHolderBuffId")
}

pub(super) fn stage_event_count(report: &Value) -> i64 {
    let matches = |key: &str| {
        if key == RADIAN_EVENT {
            return true;
        }
        let Some(rest) = key.strip_prefix("SIMPLE,") else { return false; };
        rest == RADIAN_EVENT || rest.split_once(',').is_some_and(|(_, event)| event == RADIAN_EVENT)
    };
    let event = &report["battleData"]["stats"]["extraBattleInfo"];
    let keyed = event
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| matches(key))
        .filter_map(|(_, count)| count.as_i64());
    let pairs = event
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["Key"].as_str().is_some_and(matches))
        .filter_map(|entry| entry["Value"].as_i64());
    keyed.chain(pairs).max().unwrap_or(0).max(0)
}

pub(super) fn victory(
    state: &mut PlayerState,
    current: &Value,
    snapshot: &Value,
    kind: i64,
    zone: i64,
    index: &str,
    radian_event: i64,
) -> Result<(), RuleError> {
    if !normal(current) {
        return Ok(());
    }
    let theme = current["game"]["theme"].as_str().unwrap_or_default();
    let stage = snapshot["stage"].as_str().unwrap_or_default();
    if theme == "rogue_5" && matches!(stage, "ro5_b_4" | "ro5_b_4_b") {
        record(
            state,
            &["stageEvents", "ro5_b_4", RADIAN_EVENT],
            radian_event,
        )?;
    }
    let sky = current
        .pointer(&format!("/module/sky/zones/{zone}/nodes/{index}/evtType"))
        .and_then(Value::as_str);
    let resident = theme == "rogue_6" && super::portal::is_wandering_resident(state, zone, index);
    let node = match (sky, kind) {
        (Some("BATTLE"), _) => "BATTLE",
        (Some("BATTLE_HARD"), _) => "BATTLE_HARD",
        (None, _) if theme == "rogue_6" && stage.starts_with("ro6_duel_") => "DUEL",
        (None, 1) if !resident => "BATTLE_NORMAL",
        (None, 2) => "BATTLE_ELITE",
        (None, 4) => "BATTLE_BOSS",
        (None, 134_217_728) if theme == "rogue_6" => "BATTLE_SAVAGE",
        _ => return Ok(()),
    };
    if snapshot["hunt"].as_bool() == Some(true) && snapshot["huntBoss"].as_bool() != Some(true) {
        return Ok(());
    }
    if !resident && snapshot["hunt"].as_bool() != Some(true) {
        self::node(state, current, zone, index, node)?;
    }
    if node == "BATTLE_ELITE" {
        if let Some(id) = operator(theme) {
            if run_value(state, "recruits")[id].as_i64().unwrap_or(0) > 0 {
                record(state, &["eliteWithChar", id], 1)?;
            }
        }
    }
    Ok(())
}

fn run_value(state: &mut PlayerState, name: &str) -> Value {
    crate::ext::ext_get(state, &["rlv2", "run", "training", name]).unwrap_or(Value::Null)
}

fn merge_counts(totals: &mut Value, current: &Value) {
    if let Some(entries) = current.as_object() {
        for (key, value) in entries {
            merge_counts(&mut totals[key], value);
        }
    } else if let Some(value) = current.as_i64().filter(|&n| n > 0) {
        add(totals, value);
    }
}

pub(crate) fn settle(
    state: &mut PlayerState,
    current: &Value,
    brief: &Value,
    won: bool,
) -> Result<(), RuleError> {
    if !relevant(current) {
        return Ok(());
    }
    let theme = current["game"]["theme"].as_str().unwrap_or_default();
    let Some(id) = operator(theme) else {
        return Ok(());
    };
    if !super::training_effects::owned_at_start(state, theme) {
        return Ok(());
    }
    let mode = current["game"]["mode"].as_str().unwrap_or("NORMAL");
    let grade = current["game"]["modeGrade"]
        .as_i64()
        .unwrap_or(0)
        .to_string();
    let path = ["rlv2", "training", id];
    let mut totals = training_progress(state, id);
    let grade = &mut totals["modes"][mode][&grade];
    let run = crate::ext::ext_get(state, RUN).unwrap_or(Value::Null);
    for key in [
        "zones",
        "nodes",
        "recruits",
        "upgrades",
        "items",
        "recycles",
        "eliteWithChar",
        "stageEvents",
        "moveAp",
        "bandits",
        "candleTimes",
        "spZoneSteps",
    ] {
        if !run[key].is_null() {
            merge_counts(&mut grade[key], &run[key]);
        }
    }
    if theme == "rogue_6" {
        let sold = crate::ext::ext_get_i64(state, &["rlv2", "run", "soldScraps"]).unwrap_or(0);
        if sold > 0 {
            add(&mut grade["recycles"]["SCRAP"], sold);
        }
    }
    if won && normal(current) {
        if let Some(ending) = brief["ending"].as_str().filter(|id| !id.is_empty()) {
            let band = brief["band"].as_str().unwrap_or_default();
            let result = &mut grade["endings"][ending]["bands"][band];
            add(&mut result["count"], 1);
            if run["recruits"][id].as_i64().unwrap_or(0) > 0 {
                let character = &mut result["recruited"][id];
                add(&mut character["count"], 1);
                let sp_battles = ["BATTLE", "BATTLE_HARD"]
                    .into_iter()
                    .map(|kind| run["nodes"][kind].as_i64().unwrap_or(0))
                    .sum::<i64>();
                let candle_chars: BTreeSet<_> = current
                    .pointer("/troop/chars")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flat_map(|chars| chars.values())
                    .filter(|ch| {
                        ch["charBuff"].as_array().is_some_and(|buffs| {
                            buffs
                                .iter()
                                .any(|buff| buff.as_str() == Some("rogue_5_candle_1"))
                        })
                    })
                    .filter_map(|ch| ch["charId"].as_str())
                    .collect();
                for (key, count) in [
                    ("maxSpBattles", sp_battles),
                    ("maxCandleChars", candle_chars.len() as i64),
                ] {
                    character[key] = json!(character[key].as_i64().unwrap_or(0).max(count));
                }
            }
        }
    }
    crate::ext::ext_set(state, &path, totals).map(drop)
}
