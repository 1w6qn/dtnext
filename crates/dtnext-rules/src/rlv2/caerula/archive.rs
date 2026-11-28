//! 水月与深蓝之树的藏品解锁、局内统计和随机池资格。
use super::super::*;
use std::collections::BTreeMap;

const THEME: &str = "rogue_2";
const TOTALS: &[&str] = &["rlv2", "progress", THEME, "relicTotals"];
const RUN: &[&str] = &["rlv2", "run", "caerulaArchive"];
const EXPANSION: &str = "rogue_2_enroll_2";
const DRIFTER: &str = "enemy_2025_syufo";

type Totals = BTreeMap<String, i64>;

fn run(state: &mut PlayerState) -> Totals {
    crate::ext::ext_get(state, RUN)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn totals(state: &mut PlayerState) -> Totals {
    crate::ext::ext_get(state, TOTALS)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn count(state: &mut PlayerState, key: &str, delta: i64) {
    if delta > 0 {
        run_counter_add(state, &["caerulaArchive", key], delta);
    }
}

fn max(state: &mut PlayerState, key: &str, sample: i64) -> Result<(), RuleError> {
    let path = &["rlv2", "run", "caerulaArchive", key];
    if sample > crate::ext::ext_get_i64(state, path).unwrap_or(0) {
        crate::ext::ext_set_i64(state, path, sample)?;
    }
    Ok(())
}

fn released(detail: &Record<'_>, row: &Record<'_>, now: i64) -> bool {
    row.str("EnrollId")
        .filter(|id| !id.is_empty())
        .is_none_or(|id| enroll_time(detail, id).is_some_and(|start| now >= start))
}

fn enroll_time(detail: &Record<'_>, id: &str) -> Option<i64> {
    scrap::row(detail, "Enrolls", id)?.i64("EnrollTime")
}

fn qualify(id: &str, facts: &Totals, outer: &Value) -> Option<(i64, i64)> {
    let n = |key: &str| facts.get(key).copied().unwrap_or(0);
    let ending = |id: &str| super::super::caerula_story::record_has_clear(&outer["record"], id);
    let cleared = || {
        [
            "ro2_ending_1",
            "ro2_ending_2",
            "ro2_ending_3",
            "ro2_ending_4",
        ]
        .into_iter()
        .any(ending)
    };
    let band = |id: &str| {
        outer["record"]["bandCnt"][id]
            .as_object()
            .is_some_and(|endings| endings.values().any(|v| v.as_i64().unwrap_or(0) > 0))
    };
    let unlocked = |id: &str| buff_unlocked(outer.pointer("/buff/unlocked"), id);
    let yes = |ok: bool| Some((i64::from(ok), 1));
    let (key, target) = match id.strip_prefix("rogue_2_relic_")? {
        "grace_2" => ("maxCoins", 4),
        "grace_4" => ("recruits", 70),
        "grace_6" => ("maxCapacity", 13),
        "grace_11" => ("recruits", 120),
        "grace_12" => ("hopeGained", 50),
        "grace_13" => ("hopeGained", 150),
        "grace_14" => ("clearHope", 8),
        "grace_15" => ("clearHopeMax", 60),
        "grace_19" => ("hpLost", 50),
        "grace_20" | "fight_125" => ("hpLost", 125),
        "grace_28" => ("recruits", 30),
        "grace_33" => ("clearGold", 20),
        "grace_35" => ("upgrades", 15),
        "grace_36" => ("upgrades", 35),
        "grace_45" => ("maxFloor", 1),
        "grace_46" => ("maxFiveStars", 5),
        "grace_47" => ("maxSixStars", 4),
        "grace_48" | "fight_103" => ("clearRoster", 15),
        "grace_51" => ("relicGains", 150),
        "grace_54" | "fight_30" => ("hpLost", 100),
        "grace_57" => ("nonbattle", 40),
        "grace_59" => ("nonbattle", 100),
        "grace_61" => ("wins", 50),
        "grace_62" => ("wins", 100),
        "grace_63" => return yes(unlocked("rogue_2_outbuff_44")),
        "grace_65" => ("maxBattleHpLost", 8),
        "grace_71" => ("ro2_e_3_8", 1),
        "grace_73" => ("ro2_e_4_8", 1),
        "grace_75" => ("ro2_e_5_8", 1),
        "grace_77" | "grace_83" | "grace_84" | "grace_85" | "grace_86" | "fight_45"
        | "fight_46" => return yes(cleared()),
        "grace_87" | "curse_7" | "fight_117" => return yes(ending("ro2_ending_2")),
        "grace_88" | "grace_89" | "grace_90" | "curse_9" | "curse_10" => ("expansionClear", 1),
        "fight_2" => return yes(band("rogue_2_band_1")),
        "fight_5" => return yes(band("rogue_2_band_2")),
        "fight_7" => return yes(band("rogue_2_band_10")),
        "fight_11" => return yes(band("rogue_2_band_4")),
        "fight_14" => ("zone3ZeroGold", 1),
        "fight_17" => ("ro2_ev_1", 1),
        "fight_20" => return yes(band("rogue_2_band_5")),
        "fight_23" => return yes(band("rogue_2_band_6")),
        "fight_26" => return yes(band("rogue_2_band_9")),
        "fight_29" => ("healing", 500_000),
        "fight_31" => ("healing", 250_000),
        "fight_34" => ("maxFloor", 4),
        "fight_37" => ("maxFloor", 2),
        "fight_43" | "fight_44" => ("zone3Position", 3),
        "fight_48" => ("enemy_2028_syevil", 1),
        "fight_49" => ("enemy_2028_syevil", 3),
        "fight_50" => ("enemy_2028_syevil", 6),
        "fight_53" => ("enemy_2031_syboy", 1),
        "fight_54" => ("enemy_2031_syboy", 3),
        "fight_55" => ("enemy_2031_syboy", 6),
        "fight_57" => ("enemy_2026_syudg", 1),
        "fight_58" => ("enemy_2026_syudg", 3),
        "fight_59" => ("enemy_2026_syudg", 6),
        "fight_61" => ("scene_ro2_recruit1_enter", 2),
        "fight_62" => ("scene_ro2_recruit1_enter", 4),
        "fight_63" => ("scene_ro2_recruit1_enter", 6),
        "fight_65" => ("scene_ro2_recruit2_enter", 2),
        "fight_66" => ("scene_ro2_recruit2_enter", 4),
        "fight_67" => ("scene_ro2_recruit2_enter", 6),
        "fight_69" => ("scene_ro2_up2_enter", 2),
        "fight_70" => ("scene_ro2_up2_enter", 6),
        "fight_71" => ("scene_ro2_up2_enter", 4),
        "fight_73" => ("scene_ro2_hp_enter", 2),
        "fight_74" => ("scene_ro2_hp_enter", 4),
        "fight_75" => ("scene_ro2_hp_enter", 6),
        "fight_77" => ("scene_ro2_up1_enter", 2),
        "fight_79" => ("scene_ro2_up1_enter", 4),
        "fight_80" => ("scene_ro2_up1_enter", 6),
        "fight_91" => return yes(band("rogue_2_band_8")),
        "fight_94" => return yes(band("rogue_2_band_7")),
        "fight_96" => ("ro2_b_2", 1),
        "fight_100" => ("SUPPORT", 1),
        "fight_104" => ("MEDIC", 1),
        "fight_108" => ("SPECIAL", 1),
        "fight_114" => ("clearGold", 40),
        "fight_119" => ("shopGold", 100),
        "fight_121" => return yes(outer["bank"]["record"].as_i64().unwrap_or(0) >= 325),
        "fight_124" => ("clearDeployments", 80),
        "fight_128" => ("clearDeployments", 120),
        "fight_132" => ("enemy_2027_syudg2", 1),
        "fight_133" => ("TANK", 1),
        "fight_137" => ("wins", 40),
        "fight_139" => ("enemy_2030_symon2", 1),
        "fight_140" => ("enemy_2024_synut", 500),
        "fight_141" => (DRIFTER, 15),
        "fight_143" => ("ro2_e_2_6", 1),
        "fight_146" => return yes(ending("ro2_ending_3")),
        "fight_147" => return yes(band("rogue_2_band_3")),
        "fight_148" => ("enemy_2032_syboy2", 1),
        "fight_151" => (DRIFTER, 5),
        "fight_152" => ("enemy_2024_synut", 200),
        "fight_155" => ("ro2_e_1_5", 1),
        "fight_158" => return yes(unlocked("rogue_2_outbuff_52")),
        _ => return None,
    };
    let progress = if key == "healing" {
        n(key) / 1000
    } else {
        n(key)
    };
    // 官服档案将单局成就、治疗阈值和投资条件投影为布尔进度。
    if matches!(
        key,
        "maxCoins"
            | "maxCapacity"
            | "maxFiveStars"
            | "maxSixStars"
            | "maxFloor"
            | "maxBattleHpLost"
            | "clearHope"
            | "clearHopeMax"
            | "clearGold"
            | "clearRoster"
            | "clearDeployments"
            | "healing"
    ) {
        Some((i64::from(progress >= target), 1))
    } else {
        Some((progress, target))
    }
}

fn relics<'a>(detail: &Record<'a>) -> Option<dtnext_data::List<'a>> {
    detail.table("ArchiveComp")?.table("Relic")?.list("Relic")
}

pub(in crate::rlv2) fn project(state: &mut PlayerState, detail: &Record<'_>, outer: &mut Value, now: i64) {
    if let Some(tools) = detail
        .table("ArchiveComp")
        .and_then(|archive| archive.table("Trap"))
        .and_then(|row| row.list("Trap"))
    {
        for id in (0..tools.len()).filter_map(|i| tools.table(i)?.str("Key")) {
            if outer["collect"]["activeTool"][id].is_null() {
                outer["collect"]["activeTool"][id] = json!({"state":1,"progress":null});
            }
        }
    }
    let Some(rows) = relics(detail) else { return };
    let facts = totals(state);
    for row in (0..rows.len()).filter_map(|index| rows.table(index)) {
        let (Some(id), Some(row)) = (row.str("Key"), row.table("Value")) else {
            continue;
        };
        if !released(detail, &row, now)
            || outer["collect"]["relic"][id]["state"].as_i64().unwrap_or(0) > 0
        {
            continue;
        }
        outer["collect"]["relic"][id] = match qualify(id, &facts, outer) {
            Some((current, target)) if current < target => {
                json!({"state":0,"progress":[current,target]})
            }
            _ if id == "rogue_2_relic_curse_8" => json!({"state":1,"progress":[0,1]}),
            _ => json!({"state":1,"progress":null}),
        };
    }
}

pub(in crate::rlv2) fn has_cleared(state: &mut PlayerState, current: &Value) -> bool {
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return true;
    }
    let record = state
        .get(&["rlv2", "outer", THEME, "record"])
        .unwrap_or_default();
    [
        "ro2_ending_1",
        "ro2_ending_2",
        "ro2_ending_3",
        "ro2_ending_4",
    ]
    .into_iter()
    .any(|ending| super::super::caerula_story::record_has_clear(&record, ending))
}

pub(in crate::rlv2) fn pool(
    state: &mut PlayerState,
    detail: &Record<'_>,
    current: &Value,
    kind: &str,
) -> Vec<String> {
    let mut pool = item_pool(detail, THEME, kind);
    if !matches!(kind, "relic" | "boss_relic") {
        return pool;
    }
    let Some(rows) = relics(detail) else {
        return pool;
    };
    let now = current["game"]["start"].as_i64().unwrap_or_default();
    let challenge = current["game"]["mode"].as_str() == Some("CHALLENGE");
    let outer = state.get(&["rlv2", "outer", THEME]).unwrap_or_default();
    let facts = totals(state);
    let eligible: std::collections::BTreeSet<_> = (0..rows.len())
        .filter_map(|index| rows.table(index))
        .filter_map(|entry| Some((entry.str("Key")?, entry.table("Value")?)))
        .filter(|(id, row)| {
            released(detail, row, now)
                && (challenge
                    || outer["collect"]["relic"][*id]["state"]
                        .as_i64()
                        .unwrap_or(0)
                        > 0
                    || qualify(id, &facts, &outer)
                        .is_none_or(|(progress, target)| progress >= target))
        })
        .map(|(id, _)| id)
        .collect();
    pool.retain(|id| {
        eligible.contains(id.as_str())
            && !super::super::blackstream_mechanics::has_relic(current, id)
            && !id.starts_with("rogue_2_relic_curse_")
            && !matches!(
                id.as_str(),
                "rogue_2_relic_grace_21"
                    | "rogue_2_relic_grace_52"
                    | "rogue_2_relic_grace_60"
                    | "rogue_2_relic_grace_68"
                    | "rogue_2_relic_grace_76"
                    | "rogue_2_relic_grace_79"
                    | "rogue_2_relic_grace_80"
                    | "rogue_2_relic_grace_81"
                    | "rogue_2_relic_grace_82"
                    | "rogue_2_relic_fight_38"
                    | "rogue_2_relic_fight_39"
                    | "rogue_2_relic_fight_40"
                    | "rogue_2_relic_fight_41"
                    | "rogue_2_relic_fight_42"
                    | "rogue_2_relic_fight_45"
                    | "rogue_2_relic_fight_46"
                    | "rogue_2_relic_fight_158"
                    | "rogue_2_relic_fight_159"
            )
    });
    pool
}

pub(in crate::rlv2) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    brief: &Value,
    success: bool,
    now: i64,
) -> Result<(), RuleError> {
    let mut facts = totals(state);
    let mut run = run(state);
    for (metric, counter) in [
        ("recruits", "recruits"),
        ("hopeGained", "hopeGained"),
        ("upgrades", "caerulaUpgrades"),
    ] {
        let value = crate::ext::ext_get_i64(state, &["rlv2", "run", counter]).unwrap_or(0);
        run.insert(metric.into(), value);
    }
    let property = &current["player"]["property"];
    let [five, six] = roster_rarity(pkg, &current["troop"]["chars"]);
    for (key, value) in [
        ("maxCapacity", property["capacity"].as_i64().unwrap_or(0)),
        ("maxFiveStars", five),
        ("maxSixStars", six),
    ] {
        let entry = run.entry(key.into()).or_default();
        *entry = (*entry).max(value);
    }
    if success {
        let deployments = run.get("deployments").copied().unwrap_or(0);
        run.insert("clearDeployments".into(), deployments);
        let end = &brief["endProperty"];
        let capacity = end["populationMax"].as_i64().unwrap_or(0);
        let hope = property["population"]["max"].as_i64().unwrap_or(capacity)
            - property["population"]["cost"].as_i64().unwrap_or(0);
        for (key, value) in [
            ("clearGold", end["gold"].as_i64().unwrap_or(0)),
            ("clearHope", hope),
            ("clearHopeMax", capacity),
            (
                "clearRoster",
                current["troop"]["chars"]
                    .as_object()
                    .map_or(0, |rows| rows.len() as i64),
            ),
        ] {
            run.insert(key.into(), value);
        }
        if enroll_time(detail, EXPANSION).is_some_and(|start| now >= start) {
            run.insert("expansionClear".into(), 1);
        }
    }
    run.remove("deployments");
    for (key, value) in run {
        let maximum = key.starts_with("max") || key.starts_with("clear");
        let entry = facts.entry(key).or_default();
        *entry = if maximum {
            (*entry).max(value)
        } else {
            entry.saturating_add(value)
        };
    }
    crate::ext::ext_set(state, TOTALS, json!(facts))?;
    Ok(())
}

fn character<'a>(pkg: &'a Package, id: &str) -> Option<Record<'a>> {
    pkg.record(
        crate::char_ops::CHARACTER_TABLE,
        crate::char_ops::CHARS_CONTAINER,
        id,
    )
}

fn roster_rarity(pkg: &Package, chars: &Value) -> [i64; 2] {
    let mut result = [0; 2];
    for (_, ch) in chars.as_object().into_iter().flatten() {
        match ch["charId"]
            .as_str()
            .and_then(|id| character(pkg, id))
            .and_then(|row| row.i64("Rarity"))
        {
            Some(4) => result[0] += 1,
            Some(5) => result[1] += 1,
            _ => {}
        }
    }
    result
}

pub(in crate::rlv2) fn record_roster(
    state: &mut PlayerState,
    pkg: &Package,
    chars: &Value,
) -> Result<(), RuleError> {
    let [five, six] = roster_rarity(pkg, chars);
    max(state, "maxFiveStars", five)?;
    max(state, "maxSixStars", six)
}

pub(in crate::rlv2) fn record_capacity(state: &mut PlayerState, property: &Value) -> Result<(), RuleError> {
    max(
        state,
        "maxCapacity",
        property["capacity"].as_i64().unwrap_or(0),
    )
}

pub(in crate::rlv2) fn floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &Value,
    zone: i64,
) -> Result<(), RuleError> {
    if !(1..=6).contains(&zone) {
        return Ok(());
    }
    max(state, "maxFloor", zone)?;
    if zone != 3 {
        return Ok(());
    }
    if player["property"]["gold"].as_i64() == Some(0) {
        count(state, "zone3ZeroGold", 1);
    }
    let mut positions = [0; 2];
    for (_, ch) in current["troop"]["chars"].as_object().into_iter().flatten() {
        match ch["charId"]
            .as_str()
            .and_then(|id| character(pkg, id))
            .and_then(|row| row.i64("Position"))
        {
            Some(1) => positions[0] += 1,
            Some(2) => positions[1] += 1,
            _ => {}
        }
    }
    if positions.into_iter().any(|count| count >= 6) {
        max(state, "zone3Position", 1)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn node(state: &mut PlayerState, kind: i64, scene: &Value) -> Result<(), RuleError> {
    if kind != 0 && kind & 7 == 0 {
        count(state, "nonbattle", 1);
    }
    if let Some(
        id @ ("scene_ro2_recruit1_enter"
        | "scene_ro2_recruit2_enter"
        | "scene_ro2_up1_enter"
        | "scene_ro2_up2_enter"
        | "scene_ro2_hp_enter"),
    ) = scene["id"].as_str()
    {
        count(state, id, 1);
    }
    if scene["id"].as_str() == Some("scene_ro2_ent1_enter") {
        crate::ext::ext_set_i64(state, &["rlv2", "run", "caerulaPrinterCoins"], 0)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn printer_roll(
    state: &mut PlayerState,
    choice: &str,
    event: &str,
    now: i64,
) -> Result<Option<&'static str>, RuleError> {
    if !matches!(choice, "choice_ro2_ent1_1" | "choice_ro2_ent1_9") {
        return Ok(None);
    }
    let path = &["rlv2", "run", "caerulaPrinterCoins"];
    let coins = crate::ext::ext_get_i64(state, path)
        .unwrap_or(0)
        .saturating_add(1);
    crate::ext::ext_set_i64(state, path, coins)?;
    max(state, "maxCoins", coins)?;
    let mut rng = SeededRng::new(seed(now, THEME, &format!("printer|{event}|{coins}")));
    let results = [
        "scene_ro2_ent1_2",
        "scene_ro2_ent1_3",
        "scene_ro2_ent1_4",
        "scene_ro2_ent1_5",
        "scene_ro2_ent1_6",
        "scene_ro2_ent1_7",
    ];
    let len = if coins < 4 {
        results.len() - 1
    } else {
        results.len()
    };
    Ok(Some(results[rng_below(&mut rng, len)]))
}

pub(in crate::rlv2) fn shop_spend(state: &mut PlayerState, gold: i64) {
    count(state, "shopGold", gold);
}

pub(in crate::rlv2) fn gain_relic(state: &mut PlayerState) {
    count(state, "relicGains", 1);
}

pub(in crate::rlv2) fn lose_hp(state: &mut PlayerState, hp: i64) {
    count(state, "hpLost", hp);
}

pub(in crate::rlv2) fn battle(
    state: &mut PlayerState,
    pkg: &Package,
    snapshot: &Value,
    outcome: &BattleOutcome,
    stage: &str,
    victory: bool,
    loss: i64,
) -> Result<(), RuleError> {
    if outcome.give_up || outcome.interrupt {
        return Ok(());
    }
    lose_hp(state, loss);
    max(state, "maxBattleHpLost", loss)?;
    count(state, "healing", outcome.caerula_healing);
    count(state, DRIFTER, outcome.caerula_drifter_escapes);
    for id in [
        "enemy_2028_syevil",
        "enemy_2031_syboy",
        "enemy_2026_syudg",
        "enemy_2027_syudg2",
        "enemy_2030_symon2",
        "enemy_2032_syboy2",
        "enemy_2024_synut",
    ] {
        count(state, id, outcome.enemy_kills.get(id).copied().unwrap_or(0));
    }
    let deployed = outcome
        .deployments
        .iter()
        .filter(|(id, _)| {
            character(pkg, id).is_some_and(|row| row.i64("Profession").unwrap_or(0) != 0)
        })
        .map(|(_, count)| *count)
        .fold(0_i64, i64::saturating_add);
    count(state, "deployments", deployed);
    if victory {
        count(state, "wins", 1);
        if loss == 0
            && matches!(
                stage,
                "ro2_e_3_8"
                    | "ro2_e_4_8"
                    | "ro2_e_5_8"
                    | "ro2_e_2_6"
                    | "ro2_e_1_5"
                    | "ro2_ev_1"
                    | "ro2_b_2"
            )
        {
            count(state, stage, 1);
        }
        let mut roles = BTreeMap::<String, i64>::new();
        for id in snapshot["caerulaArchiveSquad"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(role) = crate::quest::char_profession(pkg, id) {
                *roles.entry(role).or_default() += 1;
            }
        }
        for role in ["SUPPORT", "MEDIC", "SPECIAL", "TANK"] {
            if roles.get(role).is_some_and(|&n| n >= 3) {
                count(state, role, 1);
            }
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn drifter_escapes(report: &Value) -> i64 {
    report["battleData"]["stats"]["enemyStats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| {
            entry["Key"]["enemyId"].as_str() == Some(DRIFTER)
                && (entry["Key"]["counterType"].as_i64() == Some(2)
                    || entry["Key"]["counterType"].as_str() == Some("REACH_EXIT"))
        })
        .filter_map(|entry| entry["Value"].as_i64().filter(|&n| n > 0))
        .fold(0_i64, i64::saturating_add)
}
