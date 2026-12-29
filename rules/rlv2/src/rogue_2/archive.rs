use dtnext_rules_core::{battle_stats, character::char_profession};
use dtnext_rules_core::prelude::*;
use super::super::*;
use std::collections::BTreeMap;

const THEME: &str = "rogue_2";
const TOTALS: &[&str] = &["rlv2", "progress", THEME, "relicTotals"];
const RUN: &[&str] = &["rlv2", "run", "caerulaArchive"];
const EXPANSION: &str = "rogue_2_enroll_2";
const DRIFTER: &str = "enemy_2025_syufo";

type Totals = BTreeMap<String, i64>;

fn metrics(state: &mut PlayerState, path: &[&str]) -> Totals {
    crate::ext::ext_get(state, path)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default()
}

fn count(state: &mut PlayerState, key: &str, delta: i64) {
    if delta > 0 {
        run_counter_add(state, &["caerulaArchive", key], delta);
    }
}

fn max(state: &mut PlayerState, key: &str, sample: i64) -> RuleResult {
    let path = &["rlv2", "run", "caerulaArchive", key];
    if sample > crate::ext::ext_get_i64(state, path).unwrap_or(0) {
        crate::ext::ext_set_i64(state, path, sample)?;
    }
    Ok(())
}

fn is_peak(key: &str) -> bool {
    key.starts_with("max") || key.starts_with("clear")
}

fn qualify(links: &links::Links, id: &str, facts: &Totals, outer: &Value, counts: &ExplorationCounts) -> Option<(i64, i64)> {
    if let Some(owned) = links.relic_owned(id, outer.pointer("/buff/unlocked")) {
        return Some((i64::from(owned), 1));
    }
    let record = &outer["record"];
    let ending = |id: &str| rogue_2_story::record_has_clear(record, counts, id);
    let band = |id: &str| record["bandCnt"][id].object_values().any(|v| v.i64_or_zero() > 0);
    let yes = |ok: bool| Some((i64::from(ok), 1));
    let id = id.strip_prefix("rogue_2_relic_")?;
    match id {
        "grace_77" | "grace_83" | "grace_84" | "grace_85" | "grace_86" | "fight_45"
        | "fight_46" => return yes(rogue_2_story::any_clear(record, counts)),
        "grace_87" | "curse_7" | "curse_8" | "fight_117" => return yes(ending("ro2_ending_2")),
        "fight_2" => return yes(band("rogue_2_band_1")),
        "fight_5" => return yes(band("rogue_2_band_2")),
        "fight_7" => return yes(band("rogue_2_band_10")),
        "fight_11" => return yes(band("rogue_2_band_4")),
        "fight_20" => return yes(band("rogue_2_band_5")),
        "fight_23" => return yes(band("rogue_2_band_6")),
        "fight_26" => return yes(band("rogue_2_band_9")),
        "fight_91" => return yes(band("rogue_2_band_8")),
        "fight_94" => return yes(band("rogue_2_band_7")),
        "fight_121" => return yes(outer["bank"]["record"].i64_or_zero() >= 325),
        "fight_146" => return yes(ending("ro2_ending_3")),
        "fight_147" => return yes(band("rogue_2_band_3")),
        _ => {}
    }
    let (key, target) = metric(id)?;
    let value = facts.get(key).copied().unwrap_or(0);
    // 官服档案将单局成就、治疗阈值和投资条件投影为布尔进度。
    if key == "healing" {
        yes(value / 1000 >= target)
    } else if is_peak(key) {
        yes(value >= target)
    } else {
        Some((value, target))
    }
}

fn metric(id: &str) -> Option<(&'static str, i64)> {
    Some(match id {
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
        "grace_65" => ("maxBattleHpLost", 8),
        "grace_71" => ("ro2_e_3_8", 1),
        "grace_73" => ("ro2_e_4_8", 1),
        "grace_75" => ("ro2_e_5_8", 1),
        "grace_88" | "grace_89" | "grace_90" | "curse_9" | "curse_10" => ("expansionClear", 1),
        "fight_14" => ("zone3ZeroGold", 1),
        "fight_17" => ("ro2_ev_1", 1),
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
        "fight_96" => ("ro2_b_2", 1),
        "fight_100" => ("SUPPORT", 1),
        "fight_104" => ("MEDIC", 1),
        "fight_108" => ("SPECIAL", 1),
        "fight_114" => ("clearGold", 40),
        "fight_119" => ("shopGold", 100),
        "fight_124" => ("clearDeployments", 80),
        "fight_128" => ("clearDeployments", 120),
        "fight_132" => ("enemy_2027_syudg2", 1),
        "fight_133" => ("TANK", 1),
        "fight_137" => ("wins", 40),
        "fight_139" => ("enemy_2030_symon2", 1),
        "fight_140" => ("enemy_2024_synut", 500),
        "fight_141" => (DRIFTER, 15),
        "fight_143" => ("ro2_e_2_6", 1),
        "fight_148" => ("enemy_2032_syboy2", 1),
        "fight_151" => (DRIFTER, 5),
        "fight_152" => ("enemy_2024_synut", 200),
        "fight_155" => ("ro2_e_1_5", 1),
        _ => return None,
    })
}

fn saved_totals(state: &mut PlayerState, relics: &Value) -> Totals {
    let mut facts = metrics(state, TOTALS);
    // 同一计数可对应多件收藏品。导入图鉴中的已知进度与本地累计取大值。
    for (id, row) in relics.object_entries() {
        let progress = &row["progress"];
        let Some(value) = progress[0].as_i64().filter(|n| *n > 0) else { continue };
        let Some((key, target)) = id.strip_prefix("rogue_2_relic_").and_then(metric) else { continue };
        if !is_peak(key) && key != "healing" && progress[1].as_i64() == Some(target) {
            let total = facts.entry(key.to_owned()).or_default();
            *total = (*total).max(value);
        }
    }
    facts
}

pub(super) fn archive_rows<'a>(detail: &Record<'a>, kind: &str) -> Option<dtnext_data::List<'a>> {
    detail.table("ArchiveComp")?.table(kind)?.list(kind)
}

pub(in crate::rlv2) fn project(state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, outer: &mut Value, now: i64) {
    let rows = some_or!(archive_rows(detail, "Relic"), return);
    let links = links::for_package(pkg);
    let mut facts = saved_totals(state, &outer["collect"]["relic"]);
    if outer["record"]["history"].array_items().any(|row| {
        row["result"].as_i64() == Some(1)
            && common::can_unlock_item(detail, row)
            && row["endTs"].as_i64().is_some_and(|ts| common::enrollment_open(detail, Some(EXPANSION), ts))
    }) {
        facts.insert("expansionClear".into(), 1);
    }
    let counts = ExplorationCounts::load(state, THEME);
    for (id, row) in dtnext_data::record::key_values(Some(rows)) {
        if !links.relics.contains(id) || !common::enrollment_open(detail, row.str("EnrollId"), now) {
            continue;
        }
        let slot = &mut outer["collect"]["relic"][id];
        if slot["state"].i64_or_zero() > 0 {
            // 官服图鉴中由认知塑造解锁的藏品在取得后仍保留 [0,1]。
            if slot["state"] == 2 && slot["progress"].is_null() && links.relic_nodes.contains_key(id) {
                slot["progress"] = json!([0, 1]);
            }
            continue;
        }
        outer["collect"]["relic"][id] = match qualify(&links, id, &facts, outer, &counts) {
            Some((current, target)) if current < target => {
                json!({"state":0,"progress":[current,target]})
            }
            _ => json!({"state":1,"progress":null}),
        };
    }
}

pub(in crate::rlv2) fn has_cleared(state: &mut PlayerState, current: &Value) -> bool {
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return true;
    }
    let record = state.get(&["rlv2", "outer", THEME, "record"]).unwrap_or_default();
    rogue_2_story::any_clear(&record, &ExplorationCounts::load(state, THEME))
}

pub(in crate::rlv2) fn ordinary_relic(detail: &Record<'_>, id: &str) -> bool {
    !rogue_2_story::quest_relic(detail, id)
        && !id.starts_with("rogue_2_relic_curse_")
        && !matches!(id.strip_prefix("rogue_2_relic_"),
            Some("grace_21" | "grace_52" | "grace_60" | "grace_68" | "grace_76"
                | "grace_79" | "grace_80" | "grace_81" | "grace_82"
                | "fight_38" | "fight_39" | "fight_40" | "fight_41" | "fight_42"
                | "fight_45" | "fight_46" | "fight_158" | "fight_159")
        )
}

pub(in crate::rlv2) fn settle(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &Value,
    brief: &Value,
    success: bool,
    now: i64,
) -> RuleResult {
    if !common::can_unlock_item(detail, &current["game"]) {
        return Ok(());
    }
    let saved = state.get(&["rlv2", "outer", THEME, "collect", "relic"]).unwrap_or_default();
    let mut facts = saved_totals(state, &saved);
    let mut run = metrics(state, RUN);
    for (metric, counter) in [
        ("recruits", "hiredChars"),
        ("hopeGained", "hopeGained"),
        ("upgrades", "upgradeChar"),
        ("relicGains", "gainedRelics"),
    ] {
        let value = common::run_count(state, counter);
        run.insert(metric.into(), value);
    }
    let property = &current["player"]["property"];
    let chars = &current["troop"]["chars"];
    let [five, six] = roster_counts(pkg, chars, "Rarity", [4, 5]);
    for (key, value) in [
        ("maxCapacity", property["capacity"].i64_or_zero()),
        ("maxFiveStars", five),
        ("maxSixStars", six),
    ] {
        let entry = run.entry(key.into()).or_default();
        *entry = (*entry).max(value);
    }
    if success {
        run.insert("clearDeployments".into(), common::run_count(state, "deployments"));
        let end = &brief["endProperty"];
        let capacity = end["populationMax"].i64_or_zero();
        let hope = property["population"]["max"].as_i64().unwrap_or(capacity)
            - property["population"]["cost"].i64_or_zero();
        for (key, value) in [
            ("clearGold", end["gold"].i64_or_zero()),
            ("clearHope", hope),
            ("clearHopeMax", capacity),
            ("clearRoster", chars.as_object().map_or(0, |rows| rows.len() as i64)),
        ] {
            run.insert(key.into(), value);
        }
        if common::enrollment_open(detail, Some(EXPANSION), brief["endTs"].as_i64().unwrap_or(now)) {
            run.insert("expansionClear".into(), 1);
        }
    }
    for (key, value) in run {
        let maximum = is_peak(&key);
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

fn roster_counts(pkg: &Package, chars: &Value, field: &str, values: [i64; 2]) -> [i64; 2] {
    let mut result = [0; 2];
    for value in chars.object_values()
        .filter_map(|ch| pkg.character_or_patch(common::member_form_id(ch)?)?.i64(field))
    {
        if let Some(index) = values.iter().position(|&v| value == v) {
            result[index] += 1;
        }
    }
    result
}

pub(in crate::rlv2) fn record_roster(
    state: &mut PlayerState,
    pkg: &Package,
    chars: &Value,
) -> RuleResult {
    let [five, six] = roster_counts(pkg, chars, "Rarity", [4, 5]);
    max(state, "maxFiveStars", five)?;
    max(state, "maxSixStars", six)
}

pub(in crate::rlv2) fn record_capacity(state: &mut PlayerState, property: &Value) -> RuleResult {
    max(
        state,
        "maxCapacity",
        property["capacity"].i64_or_zero(),
    )
}

pub(in crate::rlv2) fn floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &Value,
    zone: i64,
) -> RuleResult {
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
    let positions = roster_counts(pkg, &current["troop"]["chars"], "Position", [1, 2]);
    if positions.into_iter().any(|count| count >= 6) {
        max(state, "zone3Position", 1)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn node(state: &mut PlayerState, pkg: &Package, kind: i64, scene: &Value) -> RuleResult {
    if common::non_battle_node(pkg, kind) {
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
    current: &Value,
    choice: &str,
    event: &str,
) -> RuleResult<Option<&'static str>> {
    if !matches!(choice, "choice_ro2_ent1_1" | "choice_ro2_ent1_9") {
        return Ok(None);
    }
    let path = &["rlv2", "run", "caerulaPrinterCoins"];
    let coins = crate::ext::ext_get_i64(state, path)
        .unwrap_or(0)
        .saturating_add(1);
    crate::ext::ext_set_i64(state, path, coins)?;
    max(state, "maxCoins", coins)?;
    let mut rng = SeededRng::new(random::keyed(state, current, "caerula-printer", &format!("{event}|{coins}")));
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
) -> RuleResult {
    if !outcome.played_out() {
        return Ok(());
    }
    lose_hp(state, loss);
    max(state, "maxBattleHpLost", loss)?;
    count(state, "healing", outcome.rogue_2().map_or(0, |f| f.healing));
    count(state, DRIFTER, outcome.rogue_2().map_or(0, |f| f.drifter_escapes));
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
    if victory {
        count(state, "wins", 1);
        if loss == 0 && (outcome.hp_left.is_some() || outcome.perfect())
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
        let roles: Vec<_> = snapshot["caerulaArchiveSquad"].array_items()
            .filter_map(|id| char_profession(pkg, id.as_str()?))
            .collect();
        for role in ["SUPPORT", "MEDIC", "SPECIAL", "TANK"] {
            if common::count_professions(&roles, &[role]) >= 3 {
                count(state, role, 1);
            }
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn drifter_escapes(report: &Value) -> i64 {
    battle_stats::enemy_total(&report["battleData"]["stats"]["enemyStats"], "REACH_EXIT", |id| id == DRIFTER)
}

pub(in crate::rlv2) mod links {
    use crate::rlv2::buffs::View;
    use dtnext_data::record::key_values;
    use dtnext_rules_core::prelude::*;
    use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

    #[derive(Default)]
    pub(in crate::rlv2) struct Links {
        pub(super) relics: BTreeSet<String>,
        pub(super) relic_nodes: BTreeMap<String, Option<String>>,
    }

    pub(in crate::rlv2) fn for_package(pkg: &Package) -> Arc<Links> {
        pkg.cached_projection(|| {
            let mut links = Links::default();
            if let Some(detail) = pkg.rogue_detail("rogue_2") {
                let nodes = crate::rlv2::development::theme_developments(pkg, "rogue_2");
                let mut unique = BTreeMap::new();
                for (id, node) in key_values(nodes) {
                    if let Some(name) = node.nonempty_str("BuffName") {
                        unique
                            .entry(name)
                            .and_modify(|v| *v = None)
                            .or_insert(Some(id));
                    }
                }
                for (id, item) in key_values(detail.list("Items")) {
                    if crate::rlv2::content::item_type_name(&item) != Some("RELIC") {
                        continue;
                    }
                    links.relics.insert(id.to_owned());
                    let Some(name) = item
                        .str("UnlockCondDesc")
                        .and_then(|v| v.strip_prefix("认知塑造中解锁【"))
                        .and_then(|v| v.strip_suffix('】'))
                    else {
                        continue;
                    };
                    links.relic_nodes.insert(
                        id.to_owned(),
                        unique.get(name).copied().flatten().map(str::to_owned),
                    );
                }
            }
            links
        })
    }

    impl Links {
        pub(in crate::rlv2) fn relic_owned(&self, id: &str, unlocked: Option<&Value>) -> Option<bool> {
            self.relic_nodes.get(id).map(|node| {
                node.as_ref().is_some_and(|id| {
                    View::new("rogue_2")
                        .with_unlocked(unlocked)
                        .has_development(id)
                })
            })
        }
    }
}
