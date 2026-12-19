use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::{Arc, Weak};

use dtnext_data::Package;
use dtnext_state::{ObjectStamp, PartitionStamp, PlayerState};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::{chess_pool, data::is_legacy_activity, legacy, simulation, AutoChessData};
use crate::RuleError;

pub fn active_version(data: &AutoChessData, now: i64) -> Result<(&str, &str), RuleError> {
    data.active_version(now)
        .ok_or_else(|| RuleError::bad_request("当前没有开放的卫戍协议序列"))
}

pub(super) fn state_path<'a>(activity: &'a str, fields: &[&'a str]) -> Vec<&'a str> {
    let mut path = if is_legacy_activity(activity) {
        vec!["activity", "AUTOCHESS_SEASON", activity]
    } else {
        vec!["autochessPerm", "seasons", activity]
    };
    path.extend_from_slice(fields);
    path
}

pub fn set_team(state: &mut PlayerState, activity: &str, team: Value) -> Result<(), RuleError> {
    if !is_legacy_activity(activity) {
        state.set_value(&["autochessPerm", "seasons", activity, "team"], team)?;
    }
    Ok(())
}

pub fn clear_departed_team(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    let activity = super::data::ACTIVITY_ID;
    // 旧连接的离队通知可能晚于玩家加入下一支队伍。
    if !id.is_empty() && state.get(&state_path(activity, &["team", "teamId"]))
        .is_some_and(|current| current == id)
    {
        clear_stale_team(state, activity)?;
    }
    Ok(())
}

/// The cooperative journal is authoritative for multiplayer team membership.
pub fn clear_stale_team(state: &mut PlayerState, activity: &str) -> Result<(), RuleError> {
    if !is_legacy_activity(activity) && !simulation::has_run(state, activity)
        && state.get(&["autochessPerm", "seasons", activity, "team"]).is_some_and(|team|
            ["teamId", "serverAddress", "serverToken"].iter()
                .any(|key| team[*key].as_str().is_some_and(|value| !value.is_empty())))
    {
        set_team(state, activity, json!({"teamId":"", "serverAddress":"", "serverToken":""}))?;
    }
    Ok(())
}

pub(in crate::multiplayer) fn has_entry_clear(state: &mut PlayerState) -> bool {
    // 通关包括 PASS（二星）和 COMPLETE（三星）。
    state.get_i64(&["dungeon", "stages", "main_01-10", "state"])
        .is_some_and(|rank| rank > dtnext_rules_core::stage::FAIL_STATE)
}

pub fn check_entry(state: &mut PlayerState, activity: &str) -> Result<(), RuleError> {
    if !has_entry_clear(state) {
        return Err(RuleError::bad_request("卫戍协议需要通关主线 1-10"));
    }
    let ban_path = if is_legacy_activity(activity) {
        state_path(activity, &["globalBan"])
    } else {
        vec!["autochessPerm", "globalBan"]
    };
    if state.get(&ban_path).is_some_and(|ban| ban == true || ban == 1) {
        return Err(RuleError::bad_request("卫戍协议当前受限"));
    }
    Ok(())
}

fn object<'a>(parent: &'a mut Map<String, Value>, name: &str) -> Result<&'a mut Map<String, Value>, RuleError> {
    parent.entry(name.to_string()).or_insert_with(|| json!({})).as_object_mut()
        .ok_or_else(|| RuleError::internal(format!("invalid AutoChess {name}")))
}

fn mode_kind<'a>(package: &'a Package, row: &'a Value) -> &'a str {
    row.get("modeType").and_then(|value| {
        value.as_str().or_else(|| package.enum_name(super::data::MODE_TYPE_ENUM, value.as_i64()?))
    }).unwrap_or("")
}

pub(super) fn regulation_solo_level(package: &Package, id: &str, row: &Value) -> Option<u8> {
    // Numbered regulation modes are a distinct native mode family ("funny"
    // also has type SINGLE/difficulty 1, but uses a different progression).
    let digits = id.strip_prefix("mode_single_")?;
    if digits.starts_with('0') || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let level: u8 = digits.parse().ok()?;
    (mode_kind(package, row) == "SINGLE" && row["difficulty"].as_i64() == Some(i64::from(level)))
        .then_some(level)
}

fn regulation_bonus_path(activity: &str) -> [&str; 4] {
    ["dnExt", "autochess", "hiddenCoreUnlockLevel", activity]
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegulationRules {
    cooperative: Vec<RegulationCoopGate>,
    challenge: RegulationChallenge,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegulationCoopGate {
    difficulty: u8,
    previous_wins: i64,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RegulationChallenge {
    hidden_from_level: u8,
    max_unlock_level: u8,
    minimum_remaining_hp: Option<i64>,
}

impl RegulationRules {
    fn decode(bytes: &[u8]) -> Result<Self, RuleError> {
        let rules: Self = dtnext_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("invalid stronghold-regulation rule data: {err}")))?;
        let mut seen = BTreeSet::new();
        if rules.cooperative.iter().any(|gate|
            gate.difficulty <= 1 || gate.previous_wins <= 0 || !seen.insert(gate.difficulty))
            || rules.challenge.hidden_from_level == 0
            || rules.challenge.hidden_from_level >= rules.challenge.max_unlock_level
            || rules.challenge.minimum_remaining_hp.is_some_and(|hp| hp <= 0)
        {
            return Err(RuleError::internal("invalid stronghold-regulation tier or challenge advancement"));
        }
        Ok(rules)
    }

    fn load(package: &Package) -> Result<Arc<Self>, RuleError> {
        const AUDITED: &[u8] = include_bytes!("../../../../../data/rule-data/stronghold-regulation.json");
        package.cached_projection(|| {
            Self::decode(package.rule_data("stronghold-regulation").unwrap_or(AUDITED)).map(Arc::new)
        }).as_ref().clone()
    }
}

/// Store a progression watermark, not an extra clear in the native mode counters.
pub(super) fn record_challenge_bonus(
    state: &mut PlayerState, package: &Package, activity: &str, level: u8,
    hidden_victory: bool, hp: i64, initial_hp: i64,
) -> Result<(), RuleError> {
    let rules = RegulationRules::load(package)?;
    let challenge = &rules.challenge;
    // 官服未公布生命门槛，未配置绝对值时按本局策略的初始生命判定。
    let minimum = challenge.minimum_remaining_hp.unwrap_or(initial_hp);
    let bonus = u8::from(hidden_victory && level >= challenge.hidden_from_level)
        + u8::from(minimum > 0 && hp >= minimum);
    let next = level.saturating_add(1);
    if bonus == 0 || next >= challenge.max_unlock_level {
        return Ok(());
    }
    let ceiling = next.saturating_add(bonus).min(challenge.max_unlock_level);
    let path = regulation_bonus_path(activity);
    if state.get_i64(&path).unwrap_or_default() < i64::from(ceiling) {
        state.set_value(&path, json!(ceiling))?;
    }
    Ok(())
}

fn mode_wins(modes: &Map<String, Value>, id: &str) -> i64 {
    modes.get(id).and_then(|mode| mode["completeCnt"].as_i64()).unwrap_or(0)
}

struct RegulationModeUnlocks<'a> {
    cooperative_ids: BTreeSet<&'a str>,
    cooperative_unlocked: BTreeSet<&'a str>,
    solo_ceiling: u8,
}

impl<'a> RegulationModeUnlocks<'a> {
    fn from_progress(
        modes: &Map<String, Value>, package: &Package, rows: &'a Map<String, Value>,
        rules: &RegulationRules, bonus_unlock_level: Option<u8>,
    ) -> Self {
        let unlocked = |id: &str| modes.get(id).is_some_and(|mode| mode["unlock"] == true);
        let solo: BTreeMap<_, _> = rows.iter().filter_map(|(id, row)| {
            regulation_solo_level(package, id, row).map(|level| (level, id.as_str()))
        }).collect();
        let max_solo = solo.last_key_value().map(|(level, _)| *level).unwrap_or(0);
        let mut solo_ceiling = bonus_unlock_level
            .filter(|level| (3..=rules.challenge.max_unlock_level).contains(level))
            .unwrap_or(1).min(max_solo);

        for (level, id) in &solo {
            if unlocked(id) {
                solo_ceiling = solo_ceiling.max(*level);
            }
            if mode_wins(modes, id) > 0 {
                let next = solo.range((Excluded(*level), Unbounded)).next()
                    .map(|(next, _)| *next).unwrap_or(*level);
                solo_ceiling = solo_ceiling.max(next);
            }
        }

        // Native unlockDiffierentModeId is an outgoing edge. A SOLO source
        // opens MULTI at that level; a MULTI source opens SOLO through the
        // target level. No amount of progress in a target is itself an edge
        // back into the source (important for the final cooperative tier).
        let cooperative: BTreeMap<_, _> = rows.iter().filter_map(|(id, row)| {
            let difficulty = row["difficulty"].as_u64().and_then(|d| u8::try_from(d).ok())?;
            (mode_kind(package, row) == "MULTI").then_some((id.as_str(), (difficulty, row)))
        }).collect();
        let native_link = |from: &str| rows[from]["unlockDiffierentModeId"].as_str();
        let mut cooperative_unlocked = BTreeSet::new();

        for (&id, &(difficulty, row)) in &cooperative {
            let solo_can_open = solo.values().any(|source| native_link(source) == Some(id));
            // Only co-op modes explicitly linked IN from solo known to have
            // imports without unlock status qualify for legacy repair. An
            // explicit invitation lock and a top tier with no link never do.
            let imported_win = solo_can_open && modes.get(id).is_some_and(|mode| {
                mode.get("unlock").is_none() && mode_wins(modes, id) > 0
            });
            let wins_qualify = rules.cooperative.iter().find(|gate| gate.difficulty == difficulty)
                .is_some_and(|gate| cooperative.iter().any(|(&prev, &(prev_diff, prev_row))| {
                    prev_diff.checked_add(1) == Some(difficulty)
                        && prev_row.get("groupList") == row.get("groupList")
                        && mode_wins(modes, prev) >= gate.previous_wins
                }));
            if difficulty <= 1 || unlocked(id) || imported_win || wins_qualify {
                cooperative_unlocked.insert(id);
            }
        }

        // Monotonic resolution to a fixed point (only a finite number of known
        // native mode IDs can be added). Integer thresholds are loaded only for
        // the prior-win edge, for which the game package has text but no typed value.
        loop {
            let before = (solo_ceiling, cooperative_unlocked.len());
            for (&level, &id) in &solo {
                if level <= solo_ceiling {
                    if let Some(target) = native_link(id).filter(|target| cooperative.contains_key(target)) {
                        cooperative_unlocked.insert(target);
                    }
                }
            }
            for id in &cooperative_unlocked {
                let target = native_link(id);
                if let Some((level, _)) = solo.iter().find(|(_, solo)| Some(**solo) == target) {
                    solo_ceiling = solo_ceiling.max(*level);
                }
            }
            if before == (solo_ceiling, cooperative_unlocked.len()) {
                break;
            }
        }
        Self { cooperative_ids: cooperative.into_keys().collect(), cooperative_unlocked, solo_ceiling }
    }

    fn unlocked(&self, package: &Package, id: &str, row: &Value) -> Option<bool> {
        if self.cooperative_ids.contains(id) {
            Some(self.cooperative_unlocked.contains(id))
        } else {
            regulation_solo_level(package, id, row).map(|level| level <= self.solo_ceiling)
        }
    }
}


fn refresh_modes(
    modes: &mut Map<String, Value>, package: &Package, rows: &Map<String, Value>,
    now: i64, period: &str, regulation: bool, bonus_unlock_level: Option<u8>,
) -> Result<(), RuleError> {
    let completed = modes.clone();
    let regulation = if regulation {
        let rules = RegulationRules::load(package)?;
        Some(RegulationModeUnlocks::from_progress(&completed, package, rows, &rules, bonus_unlock_level))
    } else {
        None
    };
    for (id, row) in rows {
        let kind = mode_kind(package, row);
        let difficulty = row.get("difficulty").and_then(Value::as_i64).unwrap_or(1);
        let progressed = regulation.as_ref().and_then(|unlock| unlock.unlocked(package, id, row))
            .unwrap_or_else(|| {
                let previous_complete = rows.iter().any(|(other_id, other)| {
                    mode_kind(package, other) == kind
                        && other.get("groupList") == row.get("groupList")
                        && other.get("difficulty").and_then(Value::as_i64).unwrap_or(1) >= difficulty - 1
                        && mode_wins(&completed, other_id) > 0
                });
                let cross_complete = row.get("unlockDiffierentModeId").and_then(Value::as_str)
                    .is_some_and(|other| mode_wins(&completed, other) > 0);
                previous_complete || cross_complete
            });
        let mode = modes.entry(id.clone()).or_insert_with(|| json!({"unlock": false, "completeCnt": 0}));
        let mode = mode.as_object_mut().ok_or_else(|| RuleError::internal("invalid AutoChess mode"))?;
        let unlocked = mode.get("unlock").and_then(Value::as_bool).unwrap_or(false)
            || difficulty <= 1 || progressed;
        let started = row.get("startTime").and_then(Value::as_i64).unwrap_or(i64::MAX) <= now;
        mode.insert("unlock".into(), json!(unlocked));
        mode.entry("completeCnt".to_string()).or_insert(json!(0));
        mode.insert("open".into(), json!(started && match period {
            "SEASON" => true,
            "OFFSEASON" => kind == "SINGLE" || kind == "LOCAL",
            _ => false,
        }));
    }
    Ok(())
}

// V3_1 exposes localized unlock descriptions but no structured unlock
// targets. Keep the interpreted targets keyed by stable strategy ID.
#[derive(Clone, Copy)]
enum BandRequirement {
    AnyWins,
    MultiWins,
    ModeWin(&'static str),
    Spending,
    Sales,
    Refreshes,
    Upgrades,
    Equipment,
    Recruits(&'static str),
    Layers(&'static str),
    WinningLineup(&'static str),
}

fn regulation_band_requirement(id: &str) -> Option<(i64, BandRequirement)> {
    use BandRequirement::*;
    Some(match id {
        "band_weakness" => (1, AnyWins),
        "band_lmlee" => (2, AnyWins),
        "band_fang" | "band_amedic" => (3, AnyWins),
        "band_mech" | "band_treasure" => (5, AnyWins),
        "band_upgrade" | "band_breakaway" => (8, AnyWins),
        "band_damaztic" => (10, AnyWins),
        "band_fund" => (1, ModeWin("mode_multi_funny")),
        "band_gain" | "band_prepfin" => (1, ModeWin("mode_multi_hard")),
        "band_mess" => (1, ModeWin("mode_multi_normal")),
        "band_protect" => (5, MultiWins),
        "band_random" => (10, MultiWins),
        "band_cannot" => (100, Spending),
        "band_ducklord" => (200, Spending),
        "band_rich" => (1000, Spending),
        "band_substitute" => (50, Sales),
        "band_sell" => (100, Sales),
        "band_support" => (100, Refreshes),
        "band_high" => (200, Refreshes),
        "band_equipment" => (50, Equipment),
        "band_pudd" => (100, Equipment),
        "band_closeout" => (30, Upgrades),
        "band_yan2" => (50, Recruits("yanShip")),
        "band_sargon" => (50, Recruits("sargonShip")),
        "band_kazimier" => (50, Recruits("kazimierzShip")),
        "band_kjerag2" => (50, Recruits("kjeragShip")),
        "band_siracusa" => (50, Recruits("siracusaShip")),
        "band_victoria" => (200, Layers("victoriaShip")),
        "band_egir" => (200, Layers("egirShip")),
        "band_pith" => (1, WinningLineup("maniShip")),
        "band_limit" => (3, WinningLineup("deputShip")),
        "band_bonus" => (2, WinningLineup("miraShip")),
        "band_clementia" => (5, WinningLineup("egirShip")),
        "band_yan" => (6, WinningLineup("yanShip")),
        "band_pepe" => (6, WinningLineup("sargonShip")),
        "band_harold" => (6, WinningLineup("victoriaShip")),
        "band_mlynar" => (6, WinningLineup("kazimierzShip")),
        "band_kjerag" => (6, WinningLineup("kjeragShip")),
        "band_bond" => (6, WinningLineup("siracusaShip")),
        "band_lethania" => (6, WinningLineup("lethaniaShip")),
        "band_ursus" => (6, WinningLineup("ursusShip")),
        "band_iberia" => (6, WinningLineup("iberiaShip")),
        _ => return None,
    })
}

/// The same threshold used by normal strategy progress. This does not
/// write a win, a completed match, a shop balance or a reward receipt.
pub(crate) fn regulation_band_progress_target(id: &str) -> Option<i64> {
    regulation_band_requirement(id).map(|(target, _)| target)
}

/// Produces a native sync-only view. The original keeps the actual
/// match and reward records, including observed strategy progress.
pub fn managed_band_progress_wire_view(
    state: &mut PlayerState, package: &Package, now: i64,
) -> Option<PlayerState> {
    if !crate::is_managed_maxed_sandbox(state) {
        return None;
    }
    let source = ["dnExt", "versionTest", "advanced", "stronghold", &package.content_hash];
    if !state.contains(&source) {
        return None;
    }
    let data = package.cached_projection(|| AutoChessData::load(package));
    let data = data.as_ref().as_ref().filter(|data| !data.is_legacy())?;
    let (activity, version) = data.active_version(now)?;
    if state.contains(&["dnExt", "autochess", "runs", activity])
        || state.get_str(&["autochessPerm", "seasons", activity, "versionId"]).as_deref() != Some(version)
    {
        return None;
    }
    let active = data.season(activity, version)?.get("bandDataListDict")?.as_object()?;
    let preset = state.get(&[source[0], source[1], source[2], source[3], source[4], activity, version])?;
    let mut result = state.fork();
    let mut changed = false;
    for (id, entry) in preset.as_object()? {
        if !active.contains_key(id) || entry["kind"] != "managedPreviewFloor"
            || state.get_i64(&["autochessPerm", "band", id]).unwrap_or(0) < 1
        {
            continue;
        }
        let Some(target) = regulation_band_progress_target(id).filter(|&n|
            n > 0 && entry["target"].as_i64() == Some(n)) else { continue };
        let path = ["autochessPerm", "seasons", activity, "band", id, "progress"];
        let Some(progress) = state.get(&path).filter(Value::is_object) else { continue };
        if progress["value"].as_i64().is_some_and(|v| v >= 0 && v < target)
            && progress["target"].as_i64() == Some(target)
        {
            changed |= result.set_i64(&[path[0], path[1], path[2], path[3], path[4], path[5], "value"], target).ok()?;
        }
    }
    changed.then_some(result)
}

fn wins(modes: &Value, condition: BandRequirement) -> i64 {
    let stored = |row: &Value| row["completeCnt"].as_i64().unwrap_or_default().max(0);
    match condition {
        BandRequirement::ModeWin(mode) => stored(&modes[mode]),
        BandRequirement::AnyWins | BandRequirement::MultiWins => modes.as_object()
            .into_iter().flatten()
            .filter(|(id, _)| id.starts_with("mode_multi_")
                || matches!(condition, BandRequirement::AnyWins) && id.starts_with("mode_single_"))
            .map(|(_, row)| stored(row))
            .fold(0, i64::saturating_add),
        _ => 0,
    }
}

pub(super) fn record_regulation_bands(
    state: &mut PlayerState, activity: &str, season: &Value, economy: &super::economy::Economy,
    cleared: bool,
) -> Result<(), RuleError> {
    use BandRequirement::*;
    let Some(counters) = economy.title_counters() else { return Ok(()) };
    let catalogue = season["bandDataListDict"].as_object()
        .ok_or_else(|| RuleError::internal("missing AutoChess band catalogue"))?;
    let mut lineup = BTreeMap::new();
    if cleared {
        for unit in economy.characters.values().filter(|u| economy.is_deployed(u.inst_id)) {
            for bond in economy.character_bond_ids(season, unit) {
                *lineup.entry(bond).or_insert(0_i64) += 1;
            }
        }
    }
    let count = |n: u64| n.min(i32::MAX as u64) as i64;
    for id in catalogue.keys() {
        let Some((target, requirement)) = regulation_band_requirement(id) else { continue };
        let amount = match requirement {
            AnyWins | MultiWins | ModeWin(_) => continue,
            Spending => count(counters.funds_spent),
            Sales => count(counters.characters_sold),
            Refreshes => count(counters.shop_refreshes),
            Upgrades => count(counters.shop_upgrades),
            Equipment => count(counters.equipment_obtained),
            Recruits(bond) => count(counters.recruits_by_bond.get(bond).copied().unwrap_or_default()),
            Layers(bond) => {
                let final_layers = economy.bonds.get(bond).filter(|b| b.is_active)
                    .map_or(0, |b| i64::from(b.stack_persist_cnt) + i64::from(b.stack_tmp_cnt));
                economy.bond_peaks.get(bond).copied().unwrap_or_default().max(final_layers)
            }
            WinningLineup(bond) => lineup.get(bond).copied().unwrap_or_default(),
        };
        if amount <= 0 { continue }
        let path = ["autochessPerm", "seasons", activity, "band", id, "progress", "value"];
        let previous = state.get_i64(&path).unwrap_or_default().max(0);
        let value = if matches!(requirement, WinningLineup(_)) {
            previous.max(amount)
        } else {
            previous.saturating_add(amount).min(i64::from(i32::MAX))
        };
        if value != previous {
            state.set_value(&path, json!(value))?;
        }
        let unlock = ["autochessPerm", "band", id];
        if value >= target && state.get_i64(&unlock).unwrap_or_default() == 0 {
            state.set_value(&unlock, json!(1))?;
        }
    }
    Ok(())
}

fn refresh_regulation_bands(
    bands: &mut Map<String, Value>, season: &Value, modes: &Value,
) -> Result<Vec<String>, RuleError> {
    let catalogue = season["bandDataListDict"].as_object()
        .ok_or_else(|| RuleError::internal("missing AutoChess band catalogue"))?;
    let mut earned = Vec::new();
    for id in catalogue.keys() {
        let band = bands.entry(id.clone()).or_insert_with(|| json!({
            "progress": {"value": 0, "target": 0},
            "passCnt": 0,
        }));
        let Some((target, requirement)) = regulation_band_requirement(id) else { continue };
        let row = band.as_object_mut().ok_or_else(|| RuleError::internal("invalid AutoChess band state"))?;
        let progress = row.entry("progress").or_insert_with(|| json!({}));
        if progress.is_null() {
            *progress = json!({});
        }
        let progress = progress.as_object_mut().ok_or_else(|| RuleError::internal("invalid AutoChess band progress"))?;
        let value = progress.get("value").and_then(Value::as_i64).unwrap_or_default().max(wins(modes, requirement));
        progress.insert("value".into(), json!(value.min(i64::from(i32::MAX))));
        progress.insert("target".into(), json!(target));
        if wins(modes, requirement) >= target {
            earned.push(id.clone());
        }
    }
    Ok(earned)
}

// Windows 2.7.91 reads PlayerAutoChessPerm.band as a string -> int map
// separate from SeasonInfo.band. A positive value is required to offer a
// strategy. Only seed catalogue entries without an unlock condition.
fn refresh_default_band_unlocks(
    unlocks: &mut Map<String, Value>, shared: &Value, season: &Value,
) -> Result<(), RuleError> {
    let catalogue = shared["bandDataDict"].as_object()
        .ok_or_else(|| RuleError::internal("missing AutoChess permanent band catalogue"))?;
    let active = season["bandDataListDict"].as_object()
        .ok_or_else(|| RuleError::internal("missing AutoChess season band catalogue"))?;
    for id in active.keys() {
        let Some(row) = catalogue.get(id) else { continue };
        if !row.is_object() || !matches!(row.get("unlockDesc"), Some(Value::Null))
            && !row["unlockDesc"].as_str().is_some_and(|text| text.trim().is_empty())
        {
            continue;
        }
        let unlock = unlocks.entry(id.clone()).or_insert(json!(0));
        if unlock.as_i64() == Some(0) {
            *unlock = json!(1);
        }
    }
    Ok(())
}

fn ensure_regulation_activity(state: &mut PlayerState, activity_id: &str) -> Result<(), RuleError> {
    if !has_entry_clear(state) {
        return Ok(());
    }
    // The native terminal reads PlayerActivity.actAutoChessActivityList (JSON
    // activity.AUTOCHESS) separately from the permanent season and mode state.
    let path = ["activity", "AUTOCHESS", activity_id];
    let mut row = state.get(&path).unwrap_or_else(|| json!({}));
    let fields = row.as_object_mut()
        .ok_or_else(|| RuleError::internal("invalid Regulation activity state"))?;
    fields.entry("dailyMission".to_owned()).or_insert_with(|| json!({"process": 0, "state": 0}));
    fields.entry("milestone".to_owned()).or_insert_with(|| json!({"point": 0, "got": []}));
    state.set_value(&path, row)?;
    Ok(())
}

pub fn refresh(
    state: &mut PlayerState, package: &Package, data: &AutoChessData, now: i64,
) -> Result<(Vec<String>, Vec<String>), RuleError> {
    let (activity_id, version_id) = active_version(data, now)?;
    refresh_version(state, package, data, activity_id, version_id, now)
}

pub fn refresh_version(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    activity_id: &str,
    version_id: &str,
    now: i64,
) -> Result<(Vec<String>, Vec<String>), RuleError> {
    if refresh_season(state, package, data, activity_id, version_id, now, false)? {
        chess_pool::sync(state, package, data, activity_id, version_id)
    } else {
        Ok((Vec::new(), Vec::new()))
    }
}

struct CheckedSquad {
    package: Weak<Package>,
    data: Weak<AutoChessData>,
    activity: String,
    version: String,
    chars: ObjectStamp,
    squad: ObjectStamp,
}

struct CheckedSeason {
    package: Weak<Package>,
    data: Weak<AutoChessData>,
    activity: String,
    version: String,
    partition: PartitionStamp,
    bonus: Option<i64>,
    checked_at: i64,
    next_start: i64,
}

/// 常驻和历史赛季可同时存在，赛季初始化与棋池各自按输入失效。
#[derive(Clone, Default)]
pub struct AccountSquads {
    season: Option<Arc<CheckedSeason>>,
    permanent: Option<Arc<CheckedSquad>>,
    legacy: Option<Arc<CheckedSquad>>,
}

impl AccountSquads {
    pub fn refresh(
        &mut self,
        state: &mut PlayerState,
        package: &Arc<Package>,
        data: &Arc<AutoChessData>,
        activity: &str,
        version: &str,
        now: i64,
    ) -> Result<(), RuleError> {
        let inputs = if data.is_legacy() {
            None
        } else {
            state.partition_stamp("autochessPerm").map(|stamp| {
                (stamp, state.get_i64(&regulation_bonus_path(activity)))
            })
        };
        let reusable = self.season.as_ref().zip(inputs.as_ref()).is_some_and(|(last, (stamp, bonus))| {
            last.package.as_ptr() == Arc::as_ptr(package)
                && last.data.as_ptr() == Arc::as_ptr(data)
                && last.activity == activity && last.version == version
                && (last.checked_at..last.next_start).contains(&now)
                && last.partition.matches(stamp)
                && last.bonus == *bonus
        });
        if !refresh_season(state, package, data, activity, version, now, reusable)? {
            return Ok(());
        }
        // 只复用整次刷新未改写的分区，避免把本轮解锁结果当成已经核对过的输入。
        if let Some((partition, bonus)) = inputs.filter(|(before, _)| {
            !reusable && state.partition_stamp("autochessPerm").is_some_and(|after| before.matches(&after))
        }) {
            let modes = data.season(activity, version).and_then(|s| s.get("modeDataDict"));
            let next_start = data.versions.as_object().into_iter().chain(modes.and_then(Value::as_object))
                .flat_map(|rows| rows.values())
                .filter_map(|row| row.get("startTime").and_then(Value::as_i64))
                .filter(|&start| start > now).min().unwrap_or(i64::MAX);
            self.season = Some(Arc::new(CheckedSeason {
                package: Arc::downgrade(package),
                data: Arc::downgrade(data),
                activity: activity.to_owned(),
                version: version.to_owned(),
                partition,
                bonus,
                checked_at: now,
                next_start,
            }));
        }
        let slot = if data.is_legacy() { &mut self.legacy } else { &mut self.permanent };
        let inputs = state.object_stamp(&["troop", "chars"])
            .zip(state.object_stamp(&state_path(activity, &["chessSquad"])));
        if let (Some(last), Some((chars, squad))) = (slot.as_ref(), &inputs) {
            if last.package.as_ptr() == Arc::as_ptr(package)
                && last.data.as_ptr() == Arc::as_ptr(data)
                && last.activity == activity && last.version == version
                && last.chars.matches(chars) && last.squad.matches(squad)
            {
                return Ok(());
            }
        }
        let (changed, diy) = chess_pool::sync_account(state, package, data, activity, version)?;
        *slot = inputs.filter(|_| changed.is_empty() && diy.is_empty()).map(|(chars, squad)| {
            Arc::new(CheckedSquad {
                package: Arc::downgrade(package),
                data: Arc::downgrade(data),
                activity: activity.to_owned(),
                version: version.to_owned(),
                chars,
                squad,
            })
        });
        Ok(())
    }
}

/// 按业务时间推进赛季，返回当前是否需要核对棋池。
fn refresh_season(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    activity_id: &str,
    version_id: &str,
    now: i64,
    season_checked: bool,
) -> Result<bool, RuleError> {
    let version = data.version(version_id).ok_or_else(|| RuleError::internal("missing AutoChess version"))?;
    let season = data.season(activity_id, version_id).ok_or_else(|| RuleError::internal("missing AutoChess season"))?;
    if data.is_legacy() {
        legacy::refresh(state, season, activity_id, now)?;
        legacy::refresh_missions(state, package, activity_id, now)?;
        return Ok(data.active_version(now) == Some((activity_id, version_id)));
    }
    let period = version.get("periodType").and_then(|value| {
        value.as_str().or_else(|| package.enum_name("enum__Torappu_AutoChessPeriodType", value.as_i64()?))
    }).ok_or_else(|| RuleError::internal("unknown AutoChess period"))?;
    if !season_checked {
        refresh_permanent(state, package, data, activity_id, version_id, season, period, now)?;
    }
    ensure_regulation_activity(state, activity_id)?;
    if super::data::is_regulation_version(version_id) && period == "SEASON" {
        super::regulation_missions::refresh(state, package, now)?;
    }
    super::shop::sync_permanent_balance(state, data, now)?;
    Ok(true)
}

fn refresh_permanent(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    activity_id: &str,
    version_id: &str,
    season: &Value,
    period: &str,
    now: i64,
) -> Result<(), RuleError> {
    let mut root = state.get(&["autochessPerm"]).unwrap_or_else(|| json!({}));
    let root_object = root.as_object_mut().ok_or_else(|| RuleError::internal("invalid AutoChess state"))?;
    for key in ["band", "trainingModeFin", "skins"] {
        object(root_object, key)?;
    }
    root_object.entry("globalBan".to_string()).or_insert(json!(false));
    root_object.insert("latestVersion".into(), json!(version_id));
    let default_skin = data.shared.pointer("/skinConsts/defaultAutoChessSkinId").and_then(Value::as_str)
        .filter(|id| !id.is_empty()).ok_or_else(|| RuleError::internal("missing AutoChess default skin"))?;
    root_object.entry("skinSelect".to_string()).or_insert(json!(default_skin));
    object(root_object, "skins")?.entry(default_skin.to_string())
        .or_insert(json!({"unlockTs": 0, "voiceLan": 0}));
    let shops = object(root_object, "shop")?;
    shops.entry("permShop".to_string()).or_insert(json!({
        "coin": 0, "info": [], "progressInfo": {}, "coinUsed": 0, "mainRewardRecv": [],
    }));
    let season_shops = object(shops, "seasonShop")?;
    for (id, row) in data.versions.as_object().into_iter().flatten() {
        if row.get("startTime").and_then(Value::as_i64).unwrap_or(i64::MAX) > now {
            continue;
        }
        let shop_id = row.get("activityId").and_then(Value::as_str)
            .and_then(|activity| data.season(activity, id))
            .and_then(|season| season.pointer("/seasonShop/shopId")).and_then(Value::as_str);
        if let Some(shop_id) = shop_id {
            season_shops.entry(shop_id.to_string()).or_insert(json!({
                "coin": 0, "info": [], "progressInfo": {}, "coinUsed": 0, "mainRewardRecv": [],
            }));
        }
    }
    refresh_default_band_unlocks(object(root_object, "band")?, &data.shared, season)?;
    let seasons = object(root_object, "seasons")?;
    let current = seasons.entry(activity_id.to_string()).or_insert_with(|| json!({}));
    let current = current.as_object_mut().ok_or_else(|| RuleError::internal("invalid AutoChess season state"))?;
    current.insert("versionId".into(), json!(version_id));
    for (key, value) in [
        ("chessSquad", json!({})), ("band", json!({})), ("protectTs", json!(0)),
        ("trophyNum", json!(0)), ("team", json!({"teamId":"", "serverAddress":"", "serverToken":""})),
        ("match", json!({"bannedUntilTs": 0})), ("scene", json!({"lastMate": []})),
        ("farmCoin", json!(0)), ("soldOut", json!(false)), ("missionPoint", json!({"point": 0, "recv": []})),
    ] {
        current.entry(key.to_string()).or_insert(value);
    }
    let modes = object(current, "mode")?;
    let rows = season.get("modeDataDict").and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("missing AutoChess modes"))?;
    let previous = modes.clone();
    let regulation = super::data::is_regulation_version(version_id);
    let bonus_unlock_level = regulation
        .then(|| state.get_i64(&regulation_bonus_path(activity_id)))
        .flatten()
        .and_then(|level| u8::try_from(level).ok());
    refresh_modes(modes, package, rows, now, period, regulation, bonus_unlock_level)?;
    for (id, mode) in modes.iter() {
        let was_available = previous.get(id).is_some_and(|m| m["open"] == true && m["unlock"] == true);
        if !was_available && mode["open"] == true && mode["unlock"] == true {
            crate::system_push::enqueue(state, "autoChessSeasonUnlockMode",
                json!({"actId":activity_id,"modeId":id}))?;
        }
    }
    if super::data::is_regulation_version(version_id) {
        let mode_snapshot = Value::Object(modes.clone());
        let earned = refresh_regulation_bands(object(current, "band")?, season, &mode_snapshot)?;
        let unlocks = object(root_object, "band")?;
        for id in earned {
            let unlock = unlocks.entry(id).or_insert(json!(0));
            if unlock.as_i64() == Some(0) {
                *unlock = json!(1);
            }
        }
    } else {
        refresh_regulation_bands(object(current, "band")?, season, &Value::Null)?;
    }
    state.set_value(&["autochessPerm"], root)?;
    Ok(())
}

pub(super) fn mode_open(data: &AutoChessData, mode: &Value, entry: &Value, now: i64) -> bool {
    if data.is_legacy() {
        mode.is_object() && mode["startTime"].as_i64().unwrap_or(0) <= now
    } else {
        entry["open"] == true
    }
}
