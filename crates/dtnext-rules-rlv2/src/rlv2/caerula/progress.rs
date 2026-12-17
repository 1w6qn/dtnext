//! 水月与深蓝之树的认知塑造、分队与难度资格。
use super::super::*;

pub(crate) const THEME: &str = "rogue_2";
const OUTER: &[&str] = &["rlv2", "outer", THEME];
const DEVELOPMENT: &[&str] = &["rlv2", "run", "caerulaDevelopment"];
pub(crate) const COLLECTION_SAMPLES: i64 = 25;

const SAN_ZONES: &[&str] = &["rlv2", "run", "caerulaSanZones"];
const DICE: &[&str] = &["rlv2", "run", "caerulaDice"];
const MUTATION: &[&str] = &["rlv2", "run", "caerulaMutation"];

pub(in crate::rlv2) fn note_zone(
    state: &mut PlayerState,
    current: &Value,
    zone: i64,
) -> Result<(), RuleError> {
    let mut zones = crate::ext::ext_read::<Vec<Value>>(state, SAN_ZONES)?.unwrap_or_default();
    let id = format!("zone_{zone}");
    if !zones.iter().any(|entry| entry["zoneId"] == id) {
        zones.push(json!({"zoneId":id, "san":super::combat::light(current)}));
        crate::ext::ext_set(state, SAN_ZONES, Value::Array(zones))?;
    }
    Ok(())
}

pub(in crate::rlv2) fn note_roll(state: &mut PlayerState, result: &Value) -> Result<(), RuleError> {
    let (Some(id), Some(roll)) = (result["diceEventId"].as_str(), result["diceRoll"].as_i64()) else {
        return Ok(());
    };
    if !id.is_empty() {
        let mut rolls = crate::ext::ext_read::<Vec<Value>>(state, DICE)?.unwrap_or_default();
        rolls.push(json!({"id":id, "result":roll}));
        crate::ext::ext_set(state, DICE, Value::Array(rolls))?;
    }
    Ok(())
}

pub(in crate::rlv2) fn note_mutation(
    state: &mut PlayerState,
    id: &str,
    gained: Vec<Value>,
) -> Result<(), RuleError> {
    let mut history = crate::ext::ext_get(state, MUTATION).unwrap_or_else(|| json!({"id":id,"chars":[]}));
    let chars = history["chars"].as_array_mut().ok_or_else(|| RuleError::internal("排异记录无效"))?;
    chars.extend(gained);
    crate::ext::ext_set(state, MUTATION, history)?;
    Ok(())
}

pub(in crate::rlv2) fn history(state: &mut PlayerState, end: i64, object: &mut Map<String, Value>) {
    let zones = crate::ext::ext_get(state, SAN_ZONES).unwrap_or_else(|| json!([]));
    let dice = crate::ext::ext_get(state, DICE).unwrap_or_else(|| json!([]));
    let mutation = crate::ext::ext_get(state, MUTATION).unwrap_or_else(|| json!({"id":"","chars":[]}));
    object.insert("san".into(), json!({"end":end,"zone":zones}));
    object.insert("dice".into(), dice);
    object.insert("mutation".into(), mutation);
}

pub(in crate::rlv2) fn note_collectible(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    crate::ext::ext_set(
        state,
        &["rlv2", "run", "caerulaCollectibles", id],
        json!(true),
    )?;
    Ok(())
}

pub(in crate::rlv2) fn note_symbols(state: &mut PlayerState, current: &Value) -> Result<(), RuleError> {
    for id in encountered_symbols(current) {
        crate::ext::ext_set(state, &["rlv2", "run", "caerulaSymbols", id], json!(true))?;
    }
    Ok(())
}

fn encountered_symbols(current: &Value) -> impl Iterator<Item = &str> {
    let variations = current["map"]["zones"]
        .as_object()
        .into_iter()
        .flat_map(|zones| zones.values())
        .filter_map(|zone| zone["variation"].as_array())
        .flatten();
    let char_buffs = current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flat_map(|chars| chars.values())
        .filter_map(|char| char["charBuff"].as_array())
        .flatten();
    variations
        .chain(char_buffs)
        .chain(
            current["buff"]["squadBuff"]
                .as_array()
                .into_iter()
                .flatten(),
        )
        .filter_map(Value::as_str)
}

fn settle_archive(
    state: &mut PlayerState,
    detail: &Record<'_>,
    outer: &mut Value,
    current: &Value,
) -> i64 {
    let mut items = std::collections::BTreeSet::new();
    if let Some(Value::Object(rows)) =
        crate::ext::ext_get(state, &["rlv2", "run", "caerulaCollectibles"])
    {
        items.extend(rows.into_iter().map(|(id, _)| id));
    }
    items.extend(
        current["inventory"]["relic"]
            .as_object()
            .into_iter()
            .flat_map(|rows| rows.values())
            .filter_map(|row| row["id"].as_str())
            .map(str::to_owned),
    );
    if let Some(active_tool) = current["inventory"]["trap"]["id"].as_str() {
        items.insert(active_tool.to_owned());
    }
    let Some(archive) = detail.table("ArchiveComp") else {
        return 0;
    };
    let mut collected = 0;
    for (container, field) in [("Relic", "relic"), ("Trap", "activeTool")] {
        let Some(section) = archive.table(container) else {
            continue;
        };
        for id in &items {
            if scrap::row(&section, container, id).is_none() {
                continue;
            }
            let row = &mut outer["collect"][field][id];
            if row["state"].as_i64() != Some(2) {
                *row = json!({"state":2,"progress":null});
                collected += 1;
            }
        }
    }
    let mut symbols: std::collections::BTreeSet<_> =
        encountered_symbols(current).map(str::to_owned).collect();
    if let Some(Value::Object(rows)) =
        crate::ext::ext_get(state, &["rlv2", "run", "caerulaSymbols"])
    {
        symbols.extend(rows.into_iter().map(|(id, _)| id));
    }
    if let Some(section) = archive.table("Buff") {
        for id in symbols {
            if scrap::row(&section, "Buff", &id).is_some() {
                outer["collect"]["buff"][id] = json!({"state":2,"progress":null});
            }
        }
    }
    collected
}

pub fn conditionally_unlocked_band(id: &str) -> bool {
    matches!(
        id,
        "rogue_2_band_2"
            | "rogue_2_band_3"
            | "rogue_2_band_4"
            | "rogue_2_band_5"
            | "rogue_2_band_6"
            | "rogue_2_band_7"
            | "rogue_2_band_8"
            | "rogue_2_band_9"
            | "rogue_2_band_10"
    )
}

fn sync_bands(collect: &mut Value, unlocked: &Value) {
    for (band, node) in [
        (12, 30),
        (13, 35),
        (14, 52),
        (16, 41),
        (17, 46),
        (18, 51),
        (20, 8),
        (21, 16),
        (22, 50),
    ] {
        let band = format!("rogue_2_band_{band}");
        let node = format!("rogue_2_outbuff_{node}");
        if buff_unlocked(Some(unlocked), &node) {
            collect["band"][band] = json!({"state":1,"progress":[0,1]});
        }
    }
}

pub(in crate::rlv2) fn sync_upgraded_bands(
    state: &mut PlayerState,
    unlocked: &Value,
) -> Result<(), RuleError> {
    let path = ["rlv2", "outer", THEME, "collect"];
    let mut collect = state.get(&path).unwrap_or_else(|| json!({}));
    sync_bands(&mut collect, unlocked);
    state.set_value(&path, collect)?;
    Ok(())
}

fn normal_clear(outer: &Value) -> bool {
    outer["record"]["endingCnt"]["NORMAL"]
        .as_object()
        .is_some_and(|endings| {
            endings
                .values()
                .any(|count| count.as_i64().unwrap_or(0) > 0)
        })
}

fn sync_collect(outer: &mut Value, detail: &Record<'_>, now: i64) {
    let unlocked = outer["buff"]["unlocked"].clone();
    let normal_clear = normal_clear(outer);
    let normal_started =
        normal_clear || outer["collect"]["mode"]["MONTH_TEAM"]["state"].as_i64() == Some(1);
    let highest = best_normal_grade(outer);
    let existing_highest = outer["collect"]["modeGrade"]["NORMAL"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, row)| row["state"].as_i64() == Some(2))
        .filter_map(|(grade, _)| grade.parse::<i64>().ok())
        .max();
    let available = highest
        .map(|grade| grade + 1)
        .into_iter()
        .chain(existing_highest)
        .max()
        .unwrap_or(i64::from(normal_clear));
    let collect = &mut outer["collect"];
    sync_bands(collect, &unlocked);
    for mode in ["EASY", "NORMAL"] {
        collect["mode"][mode] = json!({"state":1,"progress":null});
    }
    for choice in 1..=3 {
        collect["recruitSet"][format!("recruit_group_{choice}")] =
            json!({"state":1,"progress":null});
    }
    let random = &mut collect["recruitSet"]["recruit_group_random"];
    if random.is_null() || normal_started && random["state"].as_i64() != Some(1) {
        *random = json!({"state":i64::from(normal_started),"progress":[0,1]});
    }
    collect["modeGrade"]["EASY"]["0"] = json!({"state":2,"progress":null});
    if let Some(rows) = detail.list("Difficulties") {
        for i in 0..rows.len() {
            let Some(row) = rows
                .table(i)
                .filter(|row| row.i64("ModeDifficulty") == Some(mode_id("NORMAL")))
            else {
                continue;
            };
            let grade = row.i64("Grade").unwrap_or(0);
            let opened = row
                .str("EnrollId")
                .filter(|id| !id.is_empty())
                .is_none_or(|id| {
                    scrap::row(detail, "Enrolls", id)
                        .and_then(|row| row.i64("EnrollTime"))
                        .is_some_and(|time| time <= now)
                });
            if opened {
                let progress = if grade == 0 {
                    Value::Null
                } else {
                    json!([0, 1])
                };
                let state = if grade <= available { 2 } else { 1 };
                collect["modeGrade"]["NORMAL"][grade.to_string()] =
                    json!({"state":state,"progress":progress});
            }
        }
    }
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    detail: &Record<'_>,
    mode: &str,
    grade: i64,
    now: i64,
) -> Result<(), RuleError> {
    let mut outer = state.get(OUTER).unwrap_or_else(|| json!({}));
    sync_collect(&mut outer, detail, now);
    super::super::caerula_archive::project(state, detail, &mut outer, now);
    if mode == "NORMAL"
        && outer["collect"]["modeGrade"][mode][grade.to_string()]["state"].as_i64() != Some(2)
    {
        return Err(RuleError::bad_request("该探索难度尚未解锁"));
    }
    state.set_value(OUTER, outer)?;
    Ok(())
}

pub(in crate::rlv2) fn snapshot(state: &mut PlayerState, unlocked: Option<&Value>) -> Result<(), RuleError> {
    crate::ext::ext_set(
        state,
        DEVELOPMENT,
        unlocked.cloned().unwrap_or_else(|| json!({})),
    )?;
    Ok(())
}

pub(in crate::rlv2) fn run_development(state: &mut PlayerState) -> Option<Value> {
    crate::ext::ext_get(state, DEVELOPMENT)
        .or_else(|| state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]))
}

pub(in crate::rlv2) fn display(pkg: &Package, unlocked: Option<&Value>, id: &str) -> i64 {
    development::theme_display_values(pkg, THEME, unlocked, id).sum()
}

pub(crate) fn sample_efficiency(pkg: &Package, outer: &Value) -> i64 {
    100 + display(pkg, outer.pointer("/buff/unlocked"), "display_grow_point")
}

pub(in crate::rlv2) fn perfect_battle_shield(
    state: &mut PlayerState,
    property: &mut Value,
    earn: &mut Value,
    hp: i64,
) {
    let unlocked = run_development(state);
    if (hp > 10 && buff_unlocked(unlocked.as_ref(), "rogue_2_outbuff_25"))
        || (hp > 8 && buff_unlocked(unlocked.as_ref(), "rogue_2_outbuff_27"))
    {
        increment(&mut property["shield"], 1);
        increment(&mut earn["shield"], 1);
    }
}

pub(in crate::rlv2) fn record_squad(state: &mut PlayerState, squad: &Value) -> Result<(), RuleError> {
    let Some(current) = state
        .get(&["rlv2", "current"])
        .filter(|current| current["game"]["theme"].as_str() == Some(THEME))
    else {
        return Ok(());
    };
    let ids = super::super::jiyuan_mechanics::squad_members(squad);
    let chars: Vec<_> = ids.iter()
        .filter_map(|id| current["troop"]["chars"][id]["charId"].as_str())
        .collect();
    crate::ext::ext_set(state, &["rlv2", "battle", "caerulaArchiveSquad"], json!(chars))?;
    if chars.contains(&"char_4066_highmo") {
        crate::ext::ext_set(state, &["rlv2", "battle", "caerulaHighmore"], json!(true))?;
    }
    Ok(())
}

pub(in crate::rlv2) fn opening(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    init: &Record<'_>,
    unlocked: Option<&Value>,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    snapshot(state, unlocked)?;
    let player = &mut current["player"];
    for (kind, property) in [
        ("display_gold", "gold"),
        ("display_squad_capacity", "capacity"),
    ] {
        add_property_i64(player, property, display(pkg, unlocked, kind));
    }
    let hp = display(pkg, unlocked, "display_hp");
    add_hp(player, "current", hp);
    add_hp(player, "max", hp);
    let keys = display(pkg, unlocked, "display_key_point") + init.i64("InitialKey").unwrap_or(0);
    consumable_add(current, "rogue_2_key", keys);
    super::super::caerula_difficulty::opening(state, pkg, current, now)
}

pub(crate) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    current: &Value,
    brief: &Value,
    record: &Value,
    success: bool,
    now: i64,
) -> Result<i64, RuleError> {
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME) else {
        return Ok(0);
    };
    let mode = current["game"]["mode"].as_str().unwrap_or_default();
    let grade = current["game"]["modeGrade"].as_i64().unwrap_or(0);
    let zone = current
        .pointer("/player/cursor/zone")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if matches!(mode, "EASY" | "NORMAL") && zone > 0 {
        let zone = if zone == 7 {
            crate::ext::ext_get(state, &["rlv2", "portal", "hidden", "7"])
                .and_then(|origin| origin["returnZone"].as_i64())
                .unwrap_or(0)
        } else {
            zone
        };
        crate::ext::ext_set_i64(
            state,
            &["rlv2", "progress", THEME, "lastExplorationZone"],
            zone,
        )?;
    }
    if success {
        increment(&mut outer["record"]["modeCnt"][mode], 1);
    }
    let mut new_collectibles = 0;
    if mode == "NORMAL" {
        if zone > 0 {
            outer["collect"]["mode"]["MONTH_TEAM"] = json!({"state":1,"progress":[0,1]});
        }
        if success {
            increment(
                &mut outer["record"]["modeGrade"][mode][grade.to_string()],
                1,
            );
        }
        settle_bands(state, pkg, outer, current, brief, success)?;
        super::super::caerula_archive::settle(state, pkg, &detail, current, brief, success, now)?;
        new_collectibles = settle_archive(state, &detail, outer, current);
    }
    if matches!(mode, "NORMAL" | "MONTH_TEAM") {
        if let Some(Value::Object(wins)) = crate::ext::ext_get(state, &["rlv2", "run", "wonStages"])
        {
            for (stage, count) in wins {
                increment(
                    &mut outer["record"]["stageCnt"][stage],
                    count.as_i64().unwrap_or(0),
                );
            }
        }
        let visited = record["cntArrivedNode"]
            .as_i64()
            .unwrap_or(0)
            .saturating_sub(record["cntArrivedNodeType"]["NONE"].as_i64().unwrap_or(0));
        add_progress(state, "passedNodes", visited)?;
        for key in ["passedZone3", "recruits", "highmoreWins"] {
            let delta = crate::ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0);
            add_progress(state, key, delta)?;
        }
    }
    let commissions = crate::ext::ext_get_i64(state, &["rlv2", "run", "nodeMissions"]).unwrap_or(0);
    add_progress(state, "nodeMissions", commissions)?;
    sync_collect(outer, &detail, now);
    super::super::caerula_archive::project(state, &detail, outer, now);
    Ok(new_collectibles)
}

fn add_progress(state: &mut PlayerState, key: &str, delta: i64) -> Result<(), RuleError> {
    if delta > 0 {
        let total = progress(state, key).saturating_add(delta);
        crate::ext::ext_set_i64(state, &["rlv2", "progress", THEME, key], total)?;
    }
    Ok(())
}

pub fn progress(state: &mut PlayerState, key: &str) -> i64 {
    crate::ext::ext_get_i64(state, &["rlv2", "progress", THEME, key]).unwrap_or(0)
}

pub(in crate::rlv2) fn support_available(state: &mut PlayerState, record: &Value) -> bool {
    crate::ext::ext_get_i64(state, &["rlv2", "progress", THEME, "lastExplorationZone"])
        .map_or_else(|| has_reached_zone3(record), |zone| zone >= 3)
}

pub fn best_normal_grade(outer: &Value) -> Option<i64> {
    let grade_count = outer["record"]["modeGrade"]["NORMAL"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, count)| count.as_i64().unwrap_or(0) > 0)
        .filter_map(|(grade, _)| grade.parse::<i64>().ok())
        .max();
    let band_grade = outer["record"]["bandGrade"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(_, endings)| endings.as_object())
        .flat_map(|endings| endings.values())
        .filter_map(Value::as_i64)
        .max();
    grade_count.into_iter().chain(band_grade).max()
}

fn increment(value: &mut Value, delta: i64) {
    *value = json!(value.as_i64().unwrap_or(0).saturating_add(delta));
}

fn settle_bands(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    current: &Value,
    brief: &Value,
    success: bool,
) -> Result<(), RuleError> {
    let read = |state: &mut PlayerState, key| {
        crate::ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0)
    };
    let band = &mut outer["collect"]["band"];
    let open = |band: &mut Value, id, ready| {
        let row = &mut band[format!("rogue_2_band_{id}")];
        if ready && row["state"].as_i64() != Some(1) {
            *row = json!({"state":1,"progress":null});
        }
    };
    open(band, 2, read(state, "passedZone3") > 0);
    for (id, key, target) in [(3, "goldEarned", 200), (9, "expEarned", 1000)] {
        let delta = read(state, key);
        let path = ["rlv2", "progress", THEME, key];
        let total = crate::ext::ext_get_i64(state, &path)
            .unwrap_or(0)
            .saturating_add(delta);
        crate::ext::ext_set_i64(state, &path, total)?;
        open(&mut outer["collect"]["band"], id, total >= target);
    }
    if !success {
        return Ok(());
    }
    let band = &mut outer["collect"]["band"];
    let hp = brief
        .pointer("/endProperty/hp")
        .and_then(Value::as_i64)
        .or_else(|| {
            current
                .pointer("/player/property/hp/current")
                .and_then(Value::as_i64)
        })
        .unwrap_or(0);
    open(band, 4, hp >= 10);
    let chars = current["troop"]["chars"]
        .as_object()
        .into_iter()
        .flat_map(|chars| chars.values());
    let professions: Vec<_> = chars
        .filter_map(|char| char["charId"].as_str())
        .filter_map(|id| dtnext_rules_core::character::char_profession(pkg, id))
        .collect();
    for (band_id, pair) in [
        (5, ["PIONEER", "WARRIOR"]),
        (6, ["TANK", "SUPPORT"]),
        (7, ["MEDIC", "SNIPER"]),
        (8, ["CASTER", "SPECIAL"]),
    ] {
        open(
            band,
            band_id,
            professions
                .iter()
                .filter(|profession| pair.contains(&profession.as_str()))
                .count()
                >= 5,
        );
    }
    open(band, 10, professions.len() >= 20);
    Ok(())
}
