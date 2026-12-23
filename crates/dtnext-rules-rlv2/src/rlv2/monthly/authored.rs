//! Evidence from accepted exploration acts. No rewards are manufactured from descriptions.
use super::{month_squad, update_id};
use crate::rlv2::{common::run_counter_add, content::RogueTables};
use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

const RUN: &[&str] = &["rlv2", "run"];

fn count(state: &mut PlayerState, keys: &[&str]) -> i64 {
    let mut path = RUN.to_vec();
    path.extend_from_slice(keys);
    crate::ext::ext_get_i64(state, &path).unwrap_or(0)
}

pub(super) fn mission_fact(
    state: &mut PlayerState, theme: &str, record: &Value, template: &str, param: &str,
) -> Option<i64> {
    let total = match (theme, template, param) {
        ("rogue_1", "GainItem", "CAPSULE") => {
            record["capsuleList"].array_items().filter(|row| row.as_str().is_some_and(|v| !v.is_empty())).count() as i64
        }
        ("rogue_1" | "rogue_2", "PassFloorDuringVariation", "") => count(state, &["passedVariantFloors"]),
        ("rogue_1", "GainCerternProfession", list) if !list.is_empty() => list.split(',')
            .map(str::trim).filter(|id| !id.is_empty())
            .fold(0i64, |sum, id| sum.saturating_add(count(state, &["recruitedProfessions", id]))),
        ("rogue_1", "CerternItem", item) if !item.is_empty() => count(state, &["monthlyItemsGained", item]),
        ("rogue_1", "ProtectBox", "") => count(state, &["protectBox"]),
        ("rogue_1", "UsePopulation", "") => count(state, &["monthlyRecruitHopeSpent"]),
        ("rogue_2", "CompleteNodeMission", "") => count(state, &["nodeMissions"]),
        ("rogue_2", "UseItem", kind @ ("DICE_POINT" | "KEY_POINT")) => count(state, &["monthlyItemsUsed", kind]),
        ("rogue_3", "UseTotem", "") => count(state, &["totemsUsed"]),
        ("rogue_3", "LoseChaosBuff", "") => count(state, &["paradigmsWeakened"]),
        _ => return None,
    };
    Some(total.max(0))
}

/// Call after a genuine acquisition. A display or pending offer is not a grant.
pub(in crate::rlv2) fn note_item_gain(state: &mut PlayerState, theme: &str, id: &str, amount: i64) {
    if theme == "rogue_1" && amount > 0 && !id.is_empty() {
        run_counter_add(state, &["monthlyItemsGained", id], amount);
    }
}

pub(super) fn starts_in_active_period(pkg: &Package, game: &Value) -> bool {
    let (Some(theme), Some(start)) = (game["theme"].as_str(), game["start"].as_i64()) else { return false; };
    super::mode_tracks_objectives(pkg, game) && pkg.rogue_detail(theme)
        .is_some_and(|detail| update_id(pkg, &detail, theme, start).is_some())
}

pub(in crate::rlv2) fn visit_water_node(
    state: &mut PlayerState, pkg: &Package, game: &Value, kind: i64,
) {
    if game["theme"] == "rogue_2" && starts_in_active_period(pkg, game) {
        super::visit_node(state, pkg, kind);
    }
}

pub(in crate::rlv2) fn note_recruit_hope(state: &mut PlayerState, pkg: &Package, amount: i64) {
    if amount > 0 && state.get(&["rlv2", "current", "game"])
        .is_some_and(|game| game["theme"] == "rogue_1" && starts_in_active_period(pkg, &game))
    {
        run_counter_add(state, &["monthlyRecruitHopeSpent"], amount);
    }
}

fn debit_or_gain(state: &mut PlayerState, key: &[&str], amount: i64) -> RuleResult {
    let path = [RUN, key].concat();
    let total = crate::ext::ext_get_i64(state, &path).unwrap_or(0).saturating_add(amount);
    crate::ext::ext_set_i64(state, &path, total).map(drop)
}

pub(in crate::rlv2) fn note_gold_spent(
    state: &mut PlayerState, pkg: &Package, game: &Value, amount: i64,
) -> RuleResult {
    if amount > 0 && matches!(game["theme"].as_str(), Some("rogue_2" | "rogue_3"))
        && starts_in_active_period(pkg, game)
    {
        debit_or_gain(state, &["goldSpent"], amount)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn note_inventory_gain(
    state: &mut PlayerState, pkg: &Package, game: &Value, kind: &str, amount: i64,
) -> RuleResult {
    let key = match kind {
        "RELIC" => "gainedRelics",
        "ACTIVE_TOOL" => "activeTools",
        _ => return Ok(()),
    };
    if amount > 0 && matches!(game["theme"].as_str(), Some("rogue_2" | "rogue_3"))
        && starts_in_active_period(pkg, game)
    {
        debit_or_gain(state, &[key], amount)?;
    }
    Ok(())
}

/// Call after a real debit, never for a free roll or an offered option.
pub(in crate::rlv2) fn note_item_use(
    state: &mut PlayerState, pkg: &Package, game: &Value, kind: &str, amount: i64,
) -> RuleResult {
    if amount > 0 && game["theme"] == "rogue_2" && matches!(kind, "DICE_POINT" | "KEY_POINT")
        && starts_in_active_period(pkg, game)
    {
        debit_or_gain(state, &["monthlyItemsUsed", kind], amount)?;
    }
    Ok(())
}

fn is_active_objective(pkg: &Package, current: &Value, now: i64) -> bool {
    let game = &current["game"];
    if !super::mode_tracks_objectives(pkg, game) { return false; }
    let (Some(theme), Some(start)) = (game["theme"].as_str(), game["start"].as_i64()) else { return false; };
    let Some(detail) = pkg.rogue_detail(theme) else { return false; };
    let Some(window) = update_id(pkg, &detail, theme, now) else { return false; };
    update_id(pkg, &detail, theme, start) == Some(window)
}

fn mark_variant_floor(state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64, now: i64) -> RuleResult {
    let Some(theme @ ("rogue_1" | "rogue_2")) = current["game"]["theme"].as_str() else { return Ok(()); };
    if zone <= 0 || !is_active_objective(pkg, current, now) { return Ok(()); }
    let zone_id = zone.to_string();
    let Some(detail) = pkg.rogue_detail(theme) else { return Ok(()); };
    let variant_present = current["map"]["zones"][&zone_id]["variation"].array_items()
        .filter_map(Value::as_str)
        .any(|id| detail.dict_record("VariationData", id).is_some() || detail.dict_record("Variation", id).is_some());
    if !variant_present { return Ok(()); }
    let path = ["rlv2", "run", "passedVariantFloor", &zone_id];
    if crate::ext::ext_get_i64(state, &path) != Some(1) {
        crate::ext::ext_set_i64(state, &path, 1)?;
        run_counter_add(state, &["passedVariantFloors"], 1);
    }
    Ok(())
}

pub(super) fn terminal_floor(state: &mut PlayerState, pkg: &Package, theme: &str, now: i64) -> RuleResult {
    if !matches!(theme, "rogue_1" | "rogue_2") { return Ok(()); }
    let Some(current) = state.get(&["rlv2", "current"]) else { return Ok(()); };
    if let Some(zone) = current["player"]["cursor"]["zone"].as_i64() {
        mark_variant_floor(state, pkg, &current, zone, now)?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ChatPhase { Transiting, Dungeon }
fn chat_phase(pkg: &Package, theme: &str) -> Option<ChatPhase> {
    let raw = pkg.rogue_topic(theme)?.table("Config")?.i64("MonthChatTrigType")?;
    match pkg.enum_name("enum__Torappu_RoguelikeMonthChatTrigType", raw)? {
        "TRANSITING" => Some(ChatPhase::Transiting),
        "DUNGEON" => Some(ChatPhase::Dungeon),
        _ => None,
    }
}
fn chat_row<'p>(detail: &Record<'p>, chat: &str) -> Option<Record<'p>> {
    detail.table("ArchiveComp")?.table("Chat")?.dict_record("Chat", chat)
}

/// Record only a stage accepted by the engine, or a real transition after the target area was installed.
fn note_chat(
    state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64, phase: ChatPhase, now: i64,
) -> RuleResult {
    let game = &current["game"];
    if game["mode"] != "MONTH_TEAM" || zone <= 0 { return Ok(()); }
    let (Some(theme), Some(team), Some(start)) = (game["theme"].as_str(), game["predefined"].as_str(), game["start"].as_i64()) else { return Ok(()); };
    if now < start || chat_phase(pkg, theme) != Some(phase) { return Ok(()); }
    let Some(zone_id) = current["map"]["zones"][zone.to_string()]["id"].as_str() else { return Ok(()); };
    let Some(detail) = pkg.rogue_detail(theme) else { return Ok(()); };
    if super::monthly_character(pkg, &detail, theme, team, start).is_none() { return Ok(()); }
    let Some(month) = month_squad(&detail, team) else { return Ok(()); };
    let Some(chat) = month.nonempty_str("ChatId") else { return Ok(()); };
    let Some(book) = chat_row(&detail, chat) else { return Ok(()); };
    if !book.records("ChatItemList").any(|r| r.str("ChatZoneId") == Some(zone_id)) { return Ok(()); }
    if !crate::ext::ext_set_i64(state, &["rlv2", "run", "monthlyChat", chat, zone_id], 1)? { return Ok(()); }

    // Both the live accepted trigger and old-run settlement use the same
    // projection, so neither can advance dialogue by merely generating a floor.
    let path = ["rlv2", "outer", theme, "collect"];
    let previous = state.get(&path).unwrap_or_default();
    let mut collect = json!({"collect":previous});
    project_chat(state, pkg, theme, &detail, &month, current, &mut collect);
    for field in ["chat", "chatV2"] {
        if collect["collect"][field][chat] != previous[field][chat] {
            state.set_value(&["rlv2", "outer", theme, "collect", field, chat], &collect["collect"][field][chat])?;
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn entered_first_zone(
    state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64, now: i64,
) -> RuleResult {
    crate::rlv2::ending_details::note_region(state, pkg, current, None, zone)?;
    note_chat(state, pkg, current, zone, ChatPhase::Transiting, now)
}

pub(in crate::rlv2) fn transit_completed(
    state: &mut PlayerState, pkg: &Package, current: &Value, source_zone: i64,
    destination_zone: i64, now: i64,
) -> RuleResult {
    if source_zone == destination_zone { return Ok(()); }
    crate::rlv2::ending_details::note_region(state, pkg, current, Some(source_zone), destination_zone)?;
    mark_variant_floor(state, pkg, current, source_zone, now)?;
    note_chat(state, pkg, current, destination_zone, ChatPhase::Transiting, now)
}

pub(in crate::rlv2) fn dungeon_entered(
    state: &mut PlayerState, pkg: &Package, current: &Value, source_zone: i64, now: i64,
) -> RuleResult {
    note_chat(state, pkg, current, source_zone, ChatPhase::Dungeon, now)
}

/// Match the genuine active transition or the accepted dungeon. For an already
/// ongoing old run without those markers, a settled battle trace proves dungeon
/// entry; a generated or merely visited floor does not.
pub(in crate::rlv2) fn project_chat(
    state: &mut PlayerState, pkg: &Package, theme: &str, detail: &Record<'_>, month: &Record<'_>,
    current: &Value, outer: &mut Value,
) {
    let (Some(chat), Some(phase)) = (month.nonempty_str("ChatId"), chat_phase(pkg, theme)) else { return; };
    let Some(book) = chat_row(detail, chat) else { return; };
    let marked = crate::ext::ext_get(state, &["rlv2", "run", "monthlyChat", chat]).unwrap_or_default();
    let steps = crate::ext::ext_get(state, &["rlv2", "run", "steps"]).unwrap_or_default();
    let player = &current["player"];
    let zones_by_index = &current["map"]["zones"];
    let mut observed = BTreeSet::new();
    let zone_id = |index: i64| zones_by_index[index.to_string()]["id"].as_str();
    for (position, entry) in player["trace"].array_items().enumerate() {
        let battle = &steps[position.to_string()]["battle"];
        let recorded_battle =
            matches!(battle["state"].as_i64(), Some(2 | 3)) && battle["stage"].as_str().is_some_and(|id| !id.is_empty());
        if phase == ChatPhase::Transiting || recorded_battle {
            if let Some(id) = entry["zone"].as_i64().and_then(zone_id) {
                observed.insert(id);
            }
        }
    }
    // TRANSITING has an authored floor-1 line. The active cursor only exists
    // in a real entered area; the initial preparation cursor is zone 0.
    if phase == ChatPhase::Transiting {
        if let Some(id) = player["cursor"]["zone"].as_i64().and_then(zone_id) {
            observed.insert(id);
        }
    }
    let mut progress = 0;
    let use_zone_list = theme == "rogue_4" || outer["collect"]["chatV2"].is_object();
    let mut zones = outer["collect"]["chatV2"][chat].as_array().cloned().unwrap_or_default();
    let mut authored: Vec<_> = book.records("ChatItemList").collect();
    authored.sort_by_key(|row| row.i64_or_zero("Floor"));
    for (index, row) in authored.into_iter().enumerate() {
        let Some(id) = row.nonempty_str("ChatZoneId") else { continue; };
        if marked[id].i64_or_zero() != 1 && !observed.contains(id) { continue; }
        // The established R5 scalar counts authored dialogue segments, not
        // floor numbers. R2/R3 use the native Floor value; keep old values monotone.
        let marker = if theme == "rogue_5" { index as i64 + 1 } else { row.i64_or_zero("Floor") };
        progress = progress.max(marker);
        if use_zone_list && !zones.iter().any(|zone| zone.as_str() == Some(id)) { zones.push(json!(id)); }
    }
    if progress > 0 {
        let prev = outer["collect"]["chat"][chat].i64_or_zero();
        outer["collect"]["chat"][chat] = json!(prev.max(progress));
    }
    if use_zone_list && !zones.is_empty() { outer["collect"]["chatV2"][chat] = json!(zones); }
}

fn chaos_family<'p>(data: &Record<'p>, id: &'p str) -> Option<(&'p str, i64)> {
    let mut at = id;
    let mut seen = BTreeSet::new();
    let mut strength = 1;
    loop {
        if !seen.insert(at) { return None; }
        let row = data.dict_record("ChaosDatas", at)?;
        let Some(previous) = row.nonempty_str("PrevChaosId") else { return Some((at, strength)); };
        if data.dict_record("ChaosDatas", previous)?.nonempty_str("NextChaosId") != Some(at) { return None; }
        at = previous;
        strength += 1;
    }
}

/// Compare consecutive confirmed paradigm collections. One weakened/removed root counts once,
/// not each level or each callback; gaining a different root is not weakening.
pub(in crate::rlv2) fn record_chaos_change(
    state: &mut PlayerState, pkg: &Package, current: &Value, now: i64,
) -> RuleResult {
    if current["game"]["theme"] != "rogue_3" || !is_active_objective(pkg, current, now) { return Ok(()); }
    let Some(data) = pkg.rogue_module("rogue_3").and_then(|m| m.table("Chaos")) else { return Ok(()); };
    let Some(rows) = current["module"]["chaos"]["chaosList"].as_array() else { return Ok(()); };
    let Some(present) = rows.iter().map(|entry| {
        let (root, level) = chaos_family(&data, entry.as_str()?)?;
        Some((root.to_owned(), level))
    }).collect::<Option<BTreeMap<_, _>>>() else { return Ok(()); };
    let path = ["rlv2", "run", "monthlyChaosSnapshot"];
    let last = crate::ext::ext_read::<BTreeMap<String, i64>>(state, &path)?;
    if last.as_ref() == Some(&present) { return Ok(()); }
    if let Some(last) = last {
        let lost = last.into_iter().filter(|(root, level)| present.get(root).copied().unwrap_or(0) < *level).count();
        run_counter_add(state, &["paradigmsWeakened"], lost as i64);
    }
    crate::ext::ext_set(state, &path, json!(present)).map(|_| ())
}

pub(in crate::rlv2) mod objective {
    //! Authored monthly-team objectives over already accepted battle facts.
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::BattleOutcome;
    use std::collections::BTreeSet;

    #[derive(Clone)]
    enum Metric<'p> {
        Operator { base: &'p str, form: Option<&'p str> },
        Skill(&'p str),
        Summons { owner: &'p str, tokens: Vec<&'p str> },
    }

    pub(in crate::rlv2) struct Objective<'p> {
        pub goal: i64,
        metric: Metric<'p>,
    }

    fn quoted(value: &str) -> &str {
        value.trim().trim_matches(['“', '”', '"']).trim()
    }

    fn quantity(text: &str) -> Option<(i64, &str)> {
        let end = text.bytes().take_while(u8::is_ascii_digit).count();
        let amount = text[..end].parse::<i64>().ok().filter(|n| *n > 0)?;
        Some((amount, &text[end..]))
    }

    fn character_record<'p>(pkg: &'p Package, id: &str) -> Option<Record<'p>> {
        pkg.record("character_table", "Characters", id)
    }

    fn required_skill<'p>(pkg: &'p Package, unit: &Record<'p>, name: &str) -> Option<&'p str> {
        let matches = unit.records("Skills").filter_map(|row| {
            let id = row.nonempty_str("SkillId")?;
            let skill = pkg.record("skill_table", "Skills", id)?;
            (skill.nonempty_str("SkillId") == Some(id) && skill.records("Levels")
                .any(|level| level.nonempty_str("Name").is_some_and(|label| quoted(label) == quoted(name))))
                .then_some(id)
        }).collect::<BTreeSet<_>>();
        (matches.len() == 1).then(|| matches.into_iter().next()).flatten()
    }

    fn authored_tokens<'p>(unit: &Record<'p>) -> BTreeSet<&'p str> {
        unit.records("DisplayTokenDict").filter_map(|row| {
            if row.bool("Value") != Some(true) { return None; }
            row.nonempty_str("Key")
        }).collect()
    }

    impl<'p> Objective<'p> {
        fn from_row(pkg: &'p Package, row: &Record<'p>) -> Option<Self> {
            let member = row.list("TeamChars")?.table(0)?;
            let base = member.nonempty_str("TeamCharId")?;
            let form = member.nonempty_str("TeamTmplId");
            let character = character_record(pkg, base)?;
            let form_row = form.and_then(|id| character_record(pkg, id));
            let subject = character.nonempty_str("Name")?;
            let actual = form_row.as_ref().unwrap_or(&character);
            let text = row.nonempty_str("TaskDes")?.trim();
            let (goal, metric) = if let Some(text) = text.strip_prefix("累计开启") {
                let (goal, tail) = quantity(text)?;
                let name = tail.strip_prefix("次")?.strip_prefix(subject)?.strip_prefix("的")?;
                (goal, Metric::Skill(required_skill(pkg, actual, name)?))
            } else if let Some(text) = text.strip_prefix("累计使用") {
                let (goal, tail) = quantity(text)?;
                if tail.strip_prefix("个")?.strip_suffix("的召唤物")? != subject { return None; }
                let tokens = authored_tokens(actual).into_iter().collect::<Vec<_>>();
                if tokens.is_empty() { return None; }
                (goal, Metric::Summons { owner: base, tokens })
            } else {
                let (goal, tail) = quantity(text.strip_prefix("累计部署")?)?;
                let name = tail.strip_prefix("次")?;
                if name == subject || actual.nonempty_str("Name") == Some(name) {
                    (goal, Metric::Operator { base, form })
                } else {
                    let candidates = authored_tokens(actual);
                    let tokens = if name.strip_suffix("的战术点") == Some(subject) {
                        candidates.into_iter().collect::<Vec<_>>()
                    } else {
                        candidates.into_iter().filter(|id| {
                            character_record(pkg, id)
                                .and_then(|row| row.nonempty_str("Name")) == Some(name)
                        }).collect()
                    };
                    if tokens.len() != 1 { return None; }
                    (goal, Metric::Summons { owner: base, tokens })
                }
            };
            Some(Self { goal, metric })
        }

        pub(in crate::rlv2) fn for_battle(&self, outcome: &BattleOutcome) -> i64 {
            let deployed = |id: &str| outcome.deployments.get(id).copied().unwrap_or(0).max(0);
            match &self.metric {
                Metric::Operator { base, form } => {
                    // Older reports name a form by its base char; a payload
                    // with both aliases never counts the same deployment twice.
                    deployed(base).max(form.map_or(0, deployed))
                }
                Metric::Skill(id) => outcome.skill_triggers.get(*id).copied().unwrap_or(0).max(0),
                Metric::Summons { tokens, .. } => tokens.iter().map(|id| deployed(id)).fold(0, i64::saturating_add),
            }
        }

        pub(in crate::rlv2) fn run_progress(&self, state: &mut PlayerState) -> i64 {
            let read = |state: &mut PlayerState, branch, id| {
                crate::ext::ext_get_i64(state, &["rlv2", "run", branch, id]).unwrap_or(0).max(0)
            };
            match &self.metric {
                Metric::Operator { base, form } => {
                    let direct = read(state, "charDeployments", base);
                    direct.max(form.map_or(0, |id| read(state, "charDeployments", id)))
                }
                Metric::Skill(id) => read(state, "skillTriggers", id),
                Metric::Summons { owner, tokens } => {
                    let exact = tokens.iter().map(|token| read(state, "charDeployments", token))
                        .fold(0i64, i64::saturating_add);
                    // Reuse the typed legacy per-owner summon record, not a second
                    // sum of the same reports, when resuming an already ongoing run.
                    exact.max(read(state, "summonDeployments", owner))
                }
            }
        }
    }

    pub(in crate::rlv2) fn month_objective<'p>(
        pkg: &'p Package, detail: &Record<'p>, theme: &str, id: &str, started: i64,
    ) -> Option<Objective<'p>> {
        let row = crate::rlv2::monthly::month_squad(detail, id)?;
        if !crate::rlv2::monthly::month_available(pkg, theme, &row, started) { return None; }
        Objective::from_row(pkg, &row)
    }
}
