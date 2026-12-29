//! 收藏品解锁资格和图鉴进度，实际入手由结算单独登记。

mod observations;

use crate::{common, content, ending_details, ExplorationCounts};
use dtnext_data::record::key_values;
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

fn families<'a>(detail: &Record<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    key_values(detail.list("DifficultyUpgradeRelicGroups")).filter_map(|(_, group)| {
        let root = group.list("RelicData")?.find_by_i64("EquivalentGrade", 0)?.nonempty_str("RelicId")?;
        Some((root, group))
    })
}

pub(crate) fn unlocked(state: &mut PlayerState, theme: &str, id: &str) -> bool {
    state.get_i64(&["rlv2", "outer", theme, "collect", "relic", id, "state"]).is_some_and(|n| n > 0)
}

pub(crate) fn unavailable<'a>(
    state: &mut PlayerState, detail: &Record<'a>, current: &Value, theme: &str,
) -> BTreeSet<&'a str> {
    let game = &current["game"];
    let start = game["start"].i64_or_zero();
    let challenge = game["mode"] == "CHALLENGE";
    let mut held: BTreeSet<_> = current["inventory"]["relic"].object_values()
        .filter_map(|item| item["id"].as_str()).collect();
    if theme == "rogue_5" {
        // 易与离店后仍保留未购商品，同一件藏品不能同时出现在另一处。
        held.extend(current["module"]["sky"]["zones"].object_values()
            .flat_map(|zone| zone["nodes"].object_values())
            .flat_map(|node| node["shopGoodIds"].array_items())
            .filter_map(Value::as_str));
    }
    let archive = state.object_row(&["rlv2", "outer", theme, "collect", "relic"]);
    let rows = detail.table("ArchiveComp").and_then(|row| row.table("Relic")).and_then(|row| row.list("Relic"));
    let mut locked = BTreeSet::new();
    for (id, row) in key_values(rows) {
        if held.contains(id) || !common::enrollment_open(detail, row.str("EnrollId"), start)
            || !challenge && !archive.as_ref().and_then(|rows| rows.member(id))
                .and_then(|entry| entry.get_i64("state")).is_some_and(|n| n > 0)
        {
            locked.insert(id);
        }
    }
    // 池里只放基础编号，抽中后才按难度换档。持有任一档都要排除整组。
    for (root, group) in families(detail) {
        for id in group.records("RelicData").filter_map(|row| row.nonempty_str("RelicId")) {
            if id != root {
                locked.insert(id);
            }
            if held.contains(id) {
                locked.insert(root);
            }
        }
    }
    locked
}

pub(crate) fn pool(
    state: &mut PlayerState, detail: &Record<'_>, current: &Value, theme: &str,
) -> Vec<String> {
    let locked = unavailable(state, detail, current, theme);
    crate::scene::item_pool(detail, theme, "relic").into_iter()
        .filter(|id| !locked.contains(id.as_str()))
        .filter(|id| theme != "rogue_5" || !crate::rogue_5_mechanics::reserved_for_shop(id))
        .collect()
}

pub(crate) use observations::{note_floor, note_landing, note_roster};

fn totals(theme: &str) -> [&str; 4] {
    ["rlv2", "progress", theme, "authoredRelicFacts"]
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Totals {
    observations: observations::Totals,
    victories: i64,
    small_squad_at_lock: bool,
    scene_visits: BTreeMap<String, i64>,
    passed: BTreeSet<String>,
    largest_squad_capacity: i64,
    cleared_bands: BTreeSet<String>,
    clear_roster: i64,
    clear_gold: i64,
    clear_hope: i64,
    clear_hope_max: i64,
}

fn between<'a>(text: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    text.strip_prefix(prefix)?.strip_suffix(suffix)
}
fn count(text: &str) -> Option<i64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse::<i64>().ok()).flatten().filter(|n| *n > 0)
}

fn threshold(
    detail: &Record<'_>, outer: &Value, facts: &Totals, text: &str,
) -> Option<(i64, i64)> {
    let one = |yes| Some((i64::from(yes), 1));
    if let Some((key, goal)) = crate::trader::investment_goal(text) {
        return one(outer["bank"][key].i64_or_zero() >= goal);
    }
    if let Some((name, times)) = between(text, "在“印象重建”中固化【", "次")
        .and_then(|tail| tail.split_once("】节点"))
    {
        let kind = match name { "诡意行商" => "BATTLE_SHOP", "去伪存真" => "ALCHEMY", _ => return None };
        let unlocked = outer["collect"]["nodeUpgrade"][kind]["unlockList"].array_items().count();
        return one(unlocked as i64 >= count(times)?);
    }
    if let Some(name) = between(text, "选择【", "】完成游戏结局") {
        let mut bands = key_values(detail.list("Items")).filter(|(_, row)| {
            row.str("Name") == Some(name) && content::item_type_name(row) == Some("BAND")
        });
        let (id, _) = bands.next()?;
        if bands.next().is_some() { return None; }
        return one(facts.cleared_bands.contains(id) || outer["record"]["bandCnt"][id].object_entries().any(|(ending, count)| {
            count.i64_or_zero() > 0 && detail.dict_record("Endings", ending).is_some()
        }));
    }
    if let Some((floor, name)) = between(text, "通过第", "】").and_then(|tail| tail.split_once("层【")) {
        let digit = match floor {
            "一" => 1, "二" => 2, "三" => 3, "四" => 4, "五" => 5, "六" => 6, _ => return None,
        };
        let id = format!("zone_{digit}");
        if detail.dict_record("Zones", &id)?.str("Name") != Some(name) { return None; }
        return one(facts.passed.contains(&id)
            || facts.passed.contains(&format!("{id}_b")) && detail.dict_record("Zones", &format!("{id}_b"))
                .is_some_and(|zone| zone.str("Name") == Some(name)));
    }
    if let Some(target) = between(text, "在多局游戏中累计胜利", "场战斗").and_then(count) {
        return Some((facts.victories, target));
    }
    if let Some((title, times)) = between(text, "在多局游戏中累计进入事件【", "次")
        .and_then(|tail| tail.split_once('】'))
    {
        // A defined scene title can occur in several pages of one encounter.
        // The accepted trace counts the title only once per real visit.
        let exists = detail.records("ChoiceScenes").filter_map(|row| row.table("Value"))
            .any(|row| row.str("Title") == Some(title));
        if exists { return Some((facts.scene_visits.get(title).copied().unwrap_or(0), count(times)?)); }
    }
    for (prefix, suffix, value) in [
        ("在任意时刻拥有不小于", "个可携带干员数", facts.largest_squad_capacity),
        ("拥有不小于", "名干员时完成游戏结局", facts.clear_roster),
        ("剩余不小于", "源石锭时完成游戏结局", facts.clear_gold),
        ("剩余不小于", "点希望时完成游戏结局", facts.clear_hope),
        ("拥有不小于", "点以上希望上限时完成游戏结局", facts.clear_hope_max),
    ] {
        if let Some(target) = between(text, prefix, suffix).and_then(count) {
            return one(value >= target);
        }
    }
    None
}

pub(crate) fn record(
    state: &mut PlayerState, pkg: &Package, current: &Value, outer: &mut Value,
    brief: &Value, record: &Value, success: bool, now: i64,
) -> RuleResult {
    let theme = current["game"]["theme"].str_or_empty();
    if theme == "rogue_2" { return Ok(()); }
    let detail = &common::theme_detail(pkg, theme)?;
    if !common::can_unlock_item(detail, &current["game"]) { return Ok(()); }

    let previous = crate::ext::ext_read::<Totals>(state, &totals(theme))?.unwrap_or_default();
    let mut facts = previous.clone();
    let steps = crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default();
    facts.small_squad_at_lock |= steps.object_values().any(|row| {
        let battle = &row["battle"];
        battle["stage"].as_str() == Some("ro1_b_7")
            && battle["squadChars"].as_array().is_some_and(|squad| squad.len() <= 8)
    });
    if let Some(wins) = crate::ext::ext_get(state, &["rlv2", "run", "wonStages"]) {
        facts.victories = facts.victories.saturating_add(common::sum_counts(&wins));
    }
    for (title, visits) in ending_details::visited_scenes(state, detail)? {
        let count = facts.scene_visits.entry(title).or_default();
        *count = count.saturating_add(visits);
    }
    facts.passed.extend(ending_details::passed_regions(state)?);
    if let Some(zones) = crate::ext::ext_get(state, &["rlv2", "run", "clearedZones"]) {
        facts.passed.extend(zones.object_entries().filter(|(_, n)| n.i64_or_zero() > 0).map(|(id, _)| id.clone()));
    }
    facts.largest_squad_capacity = facts.largest_squad_capacity.max(common::run_count(state, "maxCapacity"));
    facts.largest_squad_capacity = facts.largest_squad_capacity.max(current["player"]["property"]["capacity"].i64_or_zero());
    let fresh_clear = success && brief["ending"].as_str().is_some_and(|id| detail.dict_record("Endings", id).is_some());
    if fresh_clear {
        if let Some(band) = brief["band"].as_str().filter(|id| !id.is_empty()) {
            facts.cleared_bands.insert(content::normal_band_id(detail, band).to_owned());
        }
        if let Some(id) = brief["endZoneId"].as_str().filter(|id| detail.dict_record("Zones", id).is_some()) {
            facts.passed.insert(id.to_owned());
        }
        let end = &brief["endProperty"];
        facts.clear_gold = facts.clear_gold.max(end["gold"].i64_or_zero());
        facts.clear_hope_max = facts.clear_hope_max.max(end["populationMax"].i64_or_zero());
        facts.clear_hope = facts.clear_hope.max(end["populationMax"].i64_or_zero().saturating_sub(end["populationCost"].i64_or_zero()));
        let roster = current["troop"]["chars"].as_object().map_or(0, |chars| chars.len() as i64);
        facts.clear_roster = facts.clear_roster.max(roster);
    }
    observations::accumulate(state, pkg, detail, current, &mut facts.observations, record, fresh_clear)?;
    crate::ext::ext_write(state, &totals(theme), &facts)?;
    let ending = brief["ending"].as_str().filter(|_| fresh_clear);
    project_facts(state, detail, theme, outer, &facts, &previous, ending, now);
    Ok(())
}

pub(super) fn project(
    state: &mut PlayerState, detail: &Record<'_>, theme: &str, outer: &mut Value, now: i64,
) -> RuleResult {
    let facts = crate::ext::ext_read::<Totals>(state, &totals(theme))?.unwrap_or_default();
    project_facts(state, detail, theme, outer, &facts, &facts, None, now);
    Ok(())
}

// 这些条目在内容包中只写了“？？？”，前置结局取对应主题的 PRTS 图鉴。
fn hidden_ending(id: &str) -> Option<&'static str> {
    Some(match id {
        "rogue_1_relic_q32" | "rogue_1_relic_m19" | "rogue_1_relic_m20" | "rogue_1_relic_m21" => "ro_ending_2",
        "rogue_1_relic_sp07" => "ro_ending_3",
        "rogue_1_relic_n16" => "ro_ending_4",
        "rogue_3_relic_fight_10" => "ro3_ending_1",
        "rogue_3_relic_fight_11" | "rogue_3_relic_boss_2" | "rogue_3_relic_boss_2b" => "ro3_ending_2",
        "rogue_3_relic_legacy_170" => "ro3_ending_3",
        "rogue_3_relic_fight_29" => "ro3_ending_4",
        "rogue_4_relic_fight_16" => "ro4_ending_1",
        "rogue_4_relic_legacy_149" => "ro4_ending_2",
        "rogue_4_relic_fight_5" => "ro4_ending_3",
        "rogue_5_relic_legacy_19" | "rogue_5_relic_fight_4" | "rogue_5_relic_explore_2"
        | "rogue_5_relic_final_1" | "rogue_5_relic_final_2" => "ro5_ending_2",
        "rogue_5_relic_blockg_3" => "ro5_ending_3",
        _ => return None,
    })
}

fn project_facts(
    state: &mut PlayerState, detail: &Record<'_>, theme: &str, outer: &mut Value, facts: &Totals,
    previous: &Totals, ending: Option<&str>, now: i64,
) {
    let Some(archive) = detail.table("ArchiveComp").and_then(|row| row.table("Relic")) else { return };
    let counts = ExplorationCounts::load(state, theme);
    let clears: BTreeSet<_> = key_values(detail.list("Endings"))
        .filter_map(|(id, _)| (ending == Some(id) || counts.cleared(outer, id)).then_some(id)).collect();
    let items: BTreeMap<_, _> = key_values(detail.list("Items"))
        .filter(|(_, item)| content::item_type_name(item) == Some("RELIC"))
        .collect();
    for (id, entry) in key_values(archive.list("Relic")) {
        if outer["collect"]["relic"][id]["state"].i64_or_zero() >= 1
            || !common::enrollment_open(detail, entry.str("EnrollId"), now)
        { continue; }
        let Some(item) = items.get(id) else { continue };
        let rule = match id {
            "rogue_1_relic_c13" | "rogue_1_relic_c14" | "rogue_1_relic_c15" | "rogue_1_relic_c16" => "完成游戏结局",
            // 官表把第二层误写成第五层的“无瑕花园”。
            "rogue_3_relic_legacy_99" => "通过第二层【密静林地】",
            _ => item.nonempty_str("UnlockCondDesc").unwrap_or_default(),
        };
        let expansion = rule.starts_with("【内容拓展");
        let body = rule.split_once("】后，").filter(|_| expansion).map_or(rule, |(_, text)| text);
        let condition = |totals: &Totals| {
            let met = match body {
                "" => true,
                "？？？" if id == "rogue_1_relic_sp03" => totals.small_squad_at_lock,
                "？？？" => clears.contains(hidden_ending(id)?),
                "完成游戏结局" => !clears.is_empty(),
                _ if expansion && body.replace(char::is_whitespace, "") == "完成一次游戏结局" => {
                    ending.is_some() || outer["record"]["history"].array_items().any(|row| {
                        row["result"].as_i64() == Some(1)
                            && matches!(row["mode"].as_str(), Some("NORMAL" | "HARD"))
                            && row["endTs"].as_i64().is_some_and(|ts| common::enrollment_open(detail, entry.str("EnrollId"), ts))
                    })
                }
                _ => return threshold(detail, outer, totals, body)
                    .or_else(|| totals.observations.threshold(detail, body)),
            };
            Some((i64::from(met), 1))
        };
        let Some((mut value, target)) = condition(facts) else { continue };
        if target > 1 {
            let saved = &outer["collect"]["relic"][id]["progress"];
            let progress = if saved[1].as_i64() == Some(target) { saved[0].i64_or_zero() } else { 0 };
            if let Some((before, _)) = condition(previous) {
                let delta = value.saturating_sub(before).max(0);
                // 拓展条件从开放后开始累计，导入的已有进度只叠加本局增量。
                let accumulated = progress.saturating_add(delta);
                value = if expansion { accumulated } else { value.max(accumulated) };
            }
        }
        outer["collect"]["relic"][id] = if value >= target {
            json!({"state":1,"progress":null})
        } else {
            json!({"state":0,"progress":[value,target]})
        };
    }
    // 难度变体共用解锁资格，是否已入手逐项保存。
    for (root, group) in families(detail) {
        if outer["collect"]["relic"][root]["state"].i64_or_zero() < 1 { continue; }
        for member in group.records("RelicData") {
            let Some(id) = member.nonempty_str("RelicId") else { continue };
            let entry = &mut outer["collect"]["relic"][id];
            if entry["state"].i64_or_zero() < 1 {
                *entry = json!({"state":1,"progress":null});
            }
        }
    }
}
