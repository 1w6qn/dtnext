//! Unlock only collection eligibility proved by a completed exploration and
//! an unambiguous original-package rule. This never grants a collectible.
use crate::rlv2::{common, ending_details, roguelike_item_type};
use dtnext_data::record::key_values;
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod observations;
pub(in crate::rlv2) use observations::{note_floor, note_landing, note_roster};

const THEME: &str = "rogue_1";
const TOTALS: &[&str] = &["rlv2", "progress", THEME, "authoredRelicFacts"];

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Totals {
    observations: observations::Totals,
    victories: i64,
    scene_visits: BTreeMap<String, i64>,
    passed: BTreeSet<String>,
    largest_squad_capacity: i64,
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

fn authored_clear(outer: &Value, detail: &Record<'_>, band: Option<&str>) -> bool {
    outer["record"]["bandCnt"].object_entries().any(|(id, entries)| {
        band.is_none_or(|required| required == id)
            && entries.object_entries().any(|(ending, n)| {
                n.as_i64().is_some_and(|n| n > 0) && detail.dict_record("Endings", ending).is_some()
            })
    })
}

fn threshold(
    pkg: &Package, detail: &Record<'_>, outer: &Value, facts: &Totals, fresh_clear: bool, text: &str,
) -> Option<(i64, i64)> {
    let one = |yes| Some((i64::from(yes), 1));
    if let Some(goal) = between(text, "在“前瞻性投资系统”中的投资储备余额最高达到过", "").and_then(count) {
        // The original BankRewards names the items and threshold; this uses
        // a previously accepted bank balance, not deposits counted as income.
        let authored = detail.records("BankRewards").any(|row| {
            row.i64("UnlockGoldCnt") == Some(goal) && row.i64("RewardType")
                .and_then(|kind| pkg.enum_name("enum__Torappu_RoguelikeTopicBankRewardType", kind)) == Some("UNLOCK_ITEM")
        });
        if authored {
            let old_record = outer["bank"]["record"].i64_or_zero();
            return Some((old_record, goal));
        }
    }
    if text == "完成游戏结局" {
        return one(fresh_clear || authored_clear(outer, detail, None));
    }
    if let Some(name) = between(text, "选择【", "】完成游戏结局") {
        let mut bands = key_values(detail.list("Items")).filter(|(id, row)| {
            row.str("Name") == Some(name) && roguelike_item_type(pkg, detail, id).as_deref() == Some("BAND")
        });
        let (id, _) = bands.next()?;
        return if bands.next().is_none() { one(authored_clear(outer, detail, Some(id))) } else { None };
    }
    if let Some((floor, name)) = between(text, "通过第", "】").and_then(|tail| tail.split_once("层【")) {
        let digit = match floor {
            "一" => 1, "二" => 2, "三" => 3, "四" => 4, "五" => 5, "六" => 6, _ => return None,
        };
        let id = format!("zone_{digit}");
        if detail.dict_record("Zones", &id)?.str("Name") != Some(name) { return None; }
        return one(facts.passed.contains(&id));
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

pub(super) fn record(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
    outer: &mut Value, brief: &Value, success: bool, now: i64,
) -> RuleResult {
    if !observations::enabled(detail, &current["game"]) { return Ok(()); }

    let steps = crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default();
    let mut facts = crate::ext::ext_read::<Totals>(state, TOTALS)?.unwrap_or_default();
    facts.victories = facts.victories.saturating_add(
        steps.object_values().filter(|row| {
            row["battle"]["state"].as_i64() == Some(3)
                && row["battle"]["stage"].as_str().is_some_and(|id| detail.dict_record("Stages", id).is_some())
        }).count() as i64
    );
    for (title, visits) in ending_details::visited_scenes(state, detail)? {
        let count = facts.scene_visits.entry(title).or_default();
        *count = count.saturating_add(visits);
    }
    facts.passed.extend(ending_details::passed_regions(state)?);
    facts.largest_squad_capacity = facts.largest_squad_capacity.max(current["player"]["property"]["capacity"].i64_or_zero());
    let fresh_clear = success && brief["ending"].as_str().is_some_and(|id| detail.dict_record("Endings", id).is_some());
    if fresh_clear {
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
    observations::accumulate(state, pkg, detail, current, &mut facts.observations, fresh_clear)?;
    crate::ext::ext_write(state, TOTALS, &facts)?;

    let Some(archive) = detail.table("ArchiveComp").and_then(|row| row.table("Relic")) else { return Ok(()); };
    let items: BTreeMap<_, _> = key_values(detail.list("Items")).collect();
    for (id, entry) in key_values(archive.list("Relic")) {
        if outer["collect"]["relic"][id]["state"].i64_or_zero() >= 1
            || !common::enrollment_open(detail, entry.str("EnrollId"), now)
        { continue; }
        let Some(rule) = items.get(id).and_then(|row| row.nonempty_str("UnlockCondDesc")) else { continue; };
        let Some((value, target)) = threshold(pkg, detail, outer, &facts, fresh_clear, rule)
            .or_else(|| facts.observations.threshold(detail, fresh_clear, rule))
        else { continue; };
        let slot = &mut outer["collect"]["relic"][id];
        if value >= target {
            *slot = json!({"state":1,"progress":[]});
        } else if target > 1 && value > 0 {
            // Existing/legacy progress is never lowered by migrations.
            let progress = value.max(slot["progress"][0].i64_or_zero()).min(target);
            *slot = json!({"state":0,"progress":[progress,target]});
        }
    }
    Ok(())
}
