use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::{Arc, Weak};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_state::{ObjectStamp, PartitionStamp};
use serde::Deserialize;
use super::{chess_pool, data::is_legacy_activity, legacy, simulation, AutoChessData};

pub fn active_version(data: &AutoChessData, now: i64) -> RuleResult<(&str, &str)> {
    data.active_version(now).or_bad_request("当前没有开放的卫戍协议序列")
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

pub fn set_team(state: &mut PlayerState, activity: &str, team: Value) -> RuleResult {
    if !is_legacy_activity(activity) {
        state.set_value(&["autochessPerm", "seasons", activity, "team"], team)?;
    }
    Ok(())
}

pub fn clear_departed_team(state: &mut PlayerState, id: &str) -> RuleResult {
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
pub fn clear_stale_team(state: &mut PlayerState, activity: &str) -> RuleResult {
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
    stage_cleared(state, "main_01-10")
}

pub fn check_entry(state: &mut PlayerState, activity: &str) -> RuleResult {
    RuleError::reject_if(!has_entry_clear(state), "卫戍协议需要通关主线 1-10")?;
    let ban_path = if is_legacy_activity(activity) {
        state_path(activity, &["globalBan"])
    } else {
        vec!["autochessPerm", "globalBan"]
    };
    RuleError::reject_if(state.get(&ban_path).is_some_and(|ban| ban == true || ban == 1), "卫戍协议当前受限")?;
    Ok(())
}

fn object<'a>(parent: &'a mut Map<String, Value>, name: &str) -> RuleResult<&'a mut Map<String, Value>> {
    parent.entry(name.to_string()).or_insert_with(|| json!({})).as_object_mut()
        .ok_or_else(|| RuleError::internal(format!("invalid AutoChess {name}")))
}

fn mode_kind<'a>(package: &'a Package, row: &'a Value) -> &'a str {
    row.get("modeType").and_then(|value| {
        package.enum_text(super::data::MODE_TYPE_ENUM, value)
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
    #[serde(default)]
    cooperative: Vec<RegulationCoopGate>,
    challenge: Option<RegulationChallenge>,
    #[serde(default, rename = "tokenDeploymentVolumes")]
    _retired_token_deployment_volumes: Option<serde::de::IgnoredAny>,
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
    fn decode(bytes: &[u8]) -> RuleResult<Self> {
        let rules: Self = dtnext_json::from_slice(bytes)
            .map_err(|err| RuleError::internal(format!("invalid stronghold-regulation rule data: {err}")))?;
        let mut seen = BTreeSet::new();
        if rules.cooperative.iter().any(|gate|
            gate.difficulty <= 1 || gate.previous_wins <= 0 || !seen.insert(gate.difficulty))
            || rules.challenge.as_ref().is_some_and(|challenge| {
                challenge.hidden_from_level == 0
                    || challenge.hidden_from_level >= challenge.max_unlock_level
                    || challenge.minimum_remaining_hp.is_some_and(|hp| hp <= 0)
            })
        {
            return Err(RuleError::internal("invalid stronghold-regulation progression"));
        }
        Ok(rules)
    }

    fn load(package: &Package) -> RuleResult<Option<Arc<Self>>> {
        package.cached_projection(|| {
            package.rule_data("stronghold-regulation")
                .map(|bytes| Self::decode(bytes).map(Arc::new)).transpose()
        }).as_ref().clone()
    }
}

/// Store a progression watermark, not an extra clear in the native mode counters.
pub(super) fn record_challenge_bonus(
    state: &mut PlayerState, package: &Package, activity: &str, level: u8,
    hidden_victory: bool, hp: i64,
) -> RuleResult {
    let rules = RegulationRules::load(package)?;
    let Some(challenge) = rules.as_deref().and_then(|rules| rules.challenge.as_ref()) else {
        return Ok(());
    };
    let bonus = u8::from(hidden_victory && level >= challenge.hidden_from_level)
        + u8::from(challenge.minimum_remaining_hp.is_some_and(|min| hp >= min));
    let next = level.saturating_add(1);
    if bonus == 0 || next >= challenge.max_unlock_level {
        return Ok(());
    }
    let ceiling = next.saturating_add(bonus).min(challenge.max_unlock_level);
    let path = regulation_bonus_path(activity);
    if state.get_i64_or_zero(&path) < i64::from(ceiling) {
        state.set_value(&path, json!(ceiling))?;
    }
    Ok(())
}

fn mode_wins(modes: &Map<String, Value>, id: &str) -> i64 {
    modes.get(id).and_then(|mode| mode["completeCnt"].as_i64()).unwrap_or(0)
}

fn cooperative_clear_text(text: &str) -> Option<(&str, i64, Option<&str>)> {
    let text = text.strip_prefix("通关")?;
    let text = text.strip_suffix("后开放").or_else(|| text.strip_suffix("后解锁"))?;
    let (count, condition) = text.split_once('【')?;
    let wins = if count.is_empty() {
        1
    } else {
        let digits = count.strip_suffix('次')?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
        digits.parse::<i64>().ok().filter(|n| *n > 0)?
    };
    let (mode, rest) = condition.split_once('】')?;
    let name = |s: &str| !s.is_empty() && !s.contains(['【', '】']);
    if !name(mode) { return None; }
    let alternate = if rest.is_empty() {
        None
    } else {
        let alt = rest.strip_prefix("或解锁【")?.strip_suffix('】')?;
        if !name(alt) { return None; }
        Some(alt)
    };
    Some((mode, wins, alternate))
}

fn unique_mode<'a>(mut ids: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let first = ids.next()?;
    ids.next().is_none().then_some(first)
}

struct RegulationModeUnlocks<'a> {
    cooperative_ids: BTreeSet<&'a str>,
    cooperative_unlocked: BTreeSet<&'a str>,
    solo_ceiling: u8,
}

impl<'a> RegulationModeUnlocks<'a> {
    fn from_progress(
        modes: &Map<String, Value>, package: &Package, rows: &'a Map<String, Value>,
        rules: Option<&RegulationRules>, bonus_unlock_level: Option<u8>,
    ) -> Self {
        let unlocked = |id: &str| modes.get(id).is_some_and(|mode| mode["unlock"] == true);
        let solo: BTreeMap<_, _> = rows.iter().filter_map(|(id, row)| {
            regulation_solo_level(package, id, row).map(|level| (level, id.as_str()))
        }).collect();
        let max_solo = solo.last_key_value().map(|(level, _)| *level).unwrap_or(0);
        let mut solo_ceiling = bonus_unlock_level
            .filter(|level| rules.and_then(|rules| rules.challenge.as_ref())
                .is_some_and(|challenge| (3..=challenge.max_unlock_level).contains(level)))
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

        // unlockDiffierentModeId 是单向边。单人解锁同级联合，联合解锁截至目标级的单人模式，不能反向推断。
        let cooperative: BTreeMap<_, _> = rows.iter().filter_map(|(id, row)| {
            let difficulty = row["difficulty"].as_u64().and_then(|d| u8::try_from(d).ok())?;
            (mode_kind(package, row) == "MULTI").then_some((id.as_str(), (difficulty, row)))
        }).collect();
        let native_link = |from: &str| rows[from]["unlockDiffierentModeId"].as_str();
        let mut cooperative_unlocked = BTreeSet::new();

        for (&id, &(difficulty, row)) in &cooperative {
            let solo_can_open = solo.values().any(|source| native_link(source) == Some(id));
            // 仅修复有单人入口指向且缺少解锁状态的旧联合记录。显式邀请锁和无入口的最高档不适用。
            let imported_win = solo_can_open && modes.get(id).is_some_and(|mode| {
                mode.get("unlock").is_none() && mode_wins(modes, id) > 0
            });
            let gate = match row.field_str("unlockText").and_then(cooperative_clear_text) {
                Some((name, wins, alternate)) => {
                    // The prose names the win target. Cross-mode unlocks still come from the structured link.
                    let matches_link = alternate.is_none_or(|name| {
                        unique_mode(solo.values().copied().filter(|id| rows[*id].field_str("name") == Some(name)))
                            .is_some_and(|source| native_link(source) == Some(id))
                    });
                    matches_link.then_some((Some(name), wins))
                }
                // An operator can supply a rule for a package with missing or unsupported localized text.
                None => rules.into_iter().flat_map(|rules| &rules.cooperative).find(|gate| gate.difficulty == difficulty)
                    .map(|gate| (None, gate.previous_wins)),
            };
            let wins_qualify = gate.is_some_and(|(name, required)| {
                let group = row["groupList"].as_array().filter(|group| !group.is_empty());
                let prev = unique_mode(cooperative.iter().filter_map(|(&prev, &(prev_diff, prev_row))| {
                    let target = match name {
                        Some(name) => prev_row.field_str("name") == Some(name),
                        None => prev_diff.checked_add(1) == Some(difficulty),
                    };
                    (target && group.is_some() && prev_row["groupList"].as_array() == group).then_some(prev)
                }));
                prev.is_some_and(|prev| cooperative[prev].0.checked_add(1) == Some(difficulty)
                    && mode_wins(modes, prev) >= required)
            });
            if difficulty <= 1 || unlocked(id) || imported_win || wins_qualify {
                cooperative_unlocked.insert(id);
            }
        }

        // 仅新增目录内的模式，迭代必然收敛。前档胜场门槛在内容包中只有文本。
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
    available: impl Fn(&str, &str) -> bool,
) -> RuleResult {
    let completed = modes.clone();
    let regulation = if regulation {
        let rules = RegulationRules::load(package)?;
        Some(RegulationModeUnlocks::from_progress(&completed, package, rows, rules.as_deref(), bonus_unlock_level))
    } else {
        None
    };
    for (id, row) in rows {
        let kind = mode_kind(package, row);
        let difficulty = row.field_i64("difficulty").unwrap_or(1);
        let progressed = regulation.as_ref().and_then(|unlock| unlock.unlocked(package, id, row))
            .unwrap_or_else(|| {
                let previous_complete = rows.iter().any(|(other_id, other)| {
                    mode_kind(package, other) == kind
                        && other.get("groupList") == row.get("groupList")
                        && other.field_i64("difficulty").unwrap_or(1) >= difficulty - 1
                        && mode_wins(&completed, other_id) > 0
                });
                let cross_complete = row.field_str("unlockDiffierentModeId")
                    .is_some_and(|other| mode_wins(&completed, other) > 0);
                previous_complete || cross_complete
            });
        let mode = modes.entry(id.clone()).or_insert_with(|| json!({"unlock": false, "completeCnt": 0}));
        let mode = mode.as_object_mut().or_internal("invalid AutoChess mode")?;
        let unlocked = mode.field_bool("unlock").unwrap_or(false)
            || difficulty <= 1 || progressed;
        let started = row.field_i64("startTime").unwrap_or(i64::MAX) <= now;
        mode.insert("unlock".into(), json!(unlocked));
        mode.entry("completeCnt".to_string()).or_insert(json!(0));
        let open = started && match period {
            "SEASON" => true,
            "OFFSEASON" => kind == "SINGLE" || kind == "LOCAL",
            _ => false,
        };
        mode.insert("open".into(), json!(open && available(id, kind)));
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

fn wins(modes: &Value, condition: BandRequirement) -> i64 {
    let stored = |row: &Value| row["completeCnt"].i64_or_zero().max(0);
    match condition {
        BandRequirement::ModeWin(mode) => stored(&modes[mode]),
        BandRequirement::AnyWins | BandRequirement::MultiWins => modes.object_entries()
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
) -> RuleResult {
    use BandRequirement::*;
    let Some(counters) = economy.title_counters() else { return Ok(()) };
    let catalogue = season["bandDataListDict"].as_object().or_internal("missing AutoChess band catalogue")?;
    let mut lineup = BTreeMap::new();
    if cleared {
        for unit in economy.deployed() {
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
        let previous = state.get_i64_or_zero(&path).max(0);
        let value = if matches!(requirement, WinningLineup(_)) {
            previous.max(amount)
        } else {
            previous.saturating_add(amount).min(i64::from(i32::MAX))
        };
        if value != previous {
            state.set_value(&path, json!(value))?;
        }
        let unlock = ["autochessPerm", "band", id];
        if value >= target && state.get_i64_or_zero(&unlock) == 0 {
            state.set_value(&unlock, json!(1))?;
        }
    }
    Ok(())
}

fn refresh_regulation_bands(
    bands: &mut Map<String, Value>, season: &Value, modes: &Value,
) -> RuleResult<Vec<String>> {
    let catalogue = season["bandDataListDict"].as_object().or_internal("missing AutoChess band catalogue")?;
    let mut earned = Vec::new();
    for id in catalogue.keys() {
        let band = bands.entry(id.clone()).or_insert_with(|| json!({
            "progress": {"value": 0, "target": 0},
            "passCnt": 0,
        }));
        let Some((target, requirement)) = regulation_band_requirement(id) else { continue };
        let row = band.as_object_mut().or_internal("invalid AutoChess band state")?;
        let progress = row.entry("progress").or_insert_with(|| json!({}));
        if progress.is_null() {
            *progress = json!({});
        }
        let progress = progress.as_object_mut().or_internal("invalid AutoChess band progress")?;
        let value = progress.field_i64("value").unwrap_or_default().max(wins(modes, requirement));
        progress.insert("value".into(), json!(value.min(i64::from(i32::MAX))));
        progress.insert("target".into(), json!(target));
        if wins(modes, requirement) >= target {
            earned.push(id.clone());
        }
    }
    Ok(earned)
}

// PC 2.7.91 独立读取 PlayerAutoChessPerm.band，正值才开放策略。仅为无解锁条件的策略补初值。
fn refresh_default_band_unlocks(
    unlocks: &mut Map<String, Value>, shared: &Value, season: &Value,
) -> RuleResult {
    let catalogue = shared["bandDataDict"].as_object()
        .or_internal("missing AutoChess permanent band catalogue")?;
    let active = season["bandDataListDict"].as_object()
        .or_internal("missing AutoChess season band catalogue")?;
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

fn ensure_regulation_activity(state: &mut PlayerState, activity_id: &str) -> RuleResult {
    if !has_entry_clear(state) {
        return Ok(());
    }
    // The native terminal reads PlayerActivity.actAutoChessActivityList (JSON
    // activity.AUTOCHESS) separately from the permanent season and mode state.
    let path = ["activity", "AUTOCHESS", activity_id];
    let mut row = state.get(&path).unwrap_or_else(|| json!({}));
    let fields = row.as_object_mut().or_internal("invalid Regulation activity state")?;
    fields.entry("dailyMission".to_owned()).or_insert_with(|| json!({"process": 0, "state": 0}));
    fields.entry("milestone".to_owned()).or_insert_with(|| json!({"point": 0, "got": []}));
    state.set_value(&path, row)?;
    Ok(())
}

pub fn refresh(
    state: &mut PlayerState, package: &Package, data: &AutoChessData, now: i64,
) -> RuleResult<(Vec<String>, Vec<String>)> {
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
) -> RuleResult<(Vec<String>, Vec<String>)> {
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
    ) -> RuleResult {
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
                .filter_map(|row| row.field_i64("startTime"))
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

fn refresh_season(
    state: &mut PlayerState,
    package: &Package,
    data: &AutoChessData,
    activity_id: &str,
    version_id: &str,
    now: i64,
    season_checked: bool,
) -> RuleResult<bool> {
    let version = data.version(version_id).or_internal("missing AutoChess version")?;
    let season = data.season(activity_id, version_id).or_internal("missing AutoChess season")?;
    if data.is_legacy() {
        legacy::refresh(state, season, activity_id, now)?;
        super::progression::update_missions(state, package, activity_id, now, None)?;
        return Ok(data.active_version(now) == Some((activity_id, version_id)));
    }
    let period = version.get("periodType").and_then(|value| {
        package.enum_text(dtnext_data::enums::AUTOCHESS_PERIOD, value)
    }).or_internal("unknown AutoChess period")?;
    if !season_checked {
        refresh_permanent(state, package, data, activity_id, version_id, season, period, now)?;
    }
    ensure_regulation_activity(state, activity_id)?;
    if super::data::is_regulation_version(version_id) && period == "SEASON" {
        super::progression::update_missions(state, package, super::data::ACTIVITY_ID, now, None)?;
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
) -> RuleResult {
    let mut root = state.get(&["autochessPerm"]).unwrap_or_else(|| json!({}));
    let root_object = root.as_object_mut().or_internal("invalid AutoChess state")?;
    for key in ["band", "trainingModeFin", "skins"] {
        object(root_object, key)?;
    }
    root_object.entry("globalBan".to_string()).or_insert(json!(false));
    root_object.insert("latestVersion".into(), json!(version_id));
    let default_skin = data.shared.pointer("/skinConsts/defaultAutoChessSkinId").and_then(Value::as_str)
        .filter(|id| !id.is_empty()).or_internal("missing AutoChess default skin")?;
    root_object.entry("skinSelect".to_string()).or_insert(json!(default_skin));
    object(root_object, "skins")?.entry(default_skin.to_string())
        .or_insert(json!({"unlockTs": 0, "voiceLan": 0}));
    let shops = object(root_object, "shop")?;
    shops.entry("permShop".to_string()).or_insert(json!({
        "coin": 0, "info": [], "progressInfo": {}, "coinUsed": 0, "mainRewardRecv": [],
    }));
    let season_shops = object(shops, "seasonShop")?;
    for (id, row) in data.versions.object_entries() {
        if row.field_i64("startTime").unwrap_or(i64::MAX) > now {
            continue;
        }
        let shop_id = row.field_str("activityId")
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
    let current = current.as_object_mut().or_internal("invalid AutoChess season state")?;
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
    let rows = season.field_object("modeDataDict")
        .or_internal("missing AutoChess modes")?;
    let previous = modes.clone();
    let regulation = super::data::is_regulation_version(version_id);
    let bonus_unlock_level = regulation
        .then(|| state.get_i64(&regulation_bonus_path(activity_id)))
        .flatten()
        .and_then(|level| u8::try_from(level).ok());
    // 发布缺少某个单人档的规则时，仅隐藏该档入口；账号已获得的资格仍由原生进度保存。
    refresh_modes(modes, package, rows, now, period, regulation, bonus_unlock_level, |mode, kind| {
        !regulation || kind != "SINGLE"
            || simulation::solo_mode_has_rules(package, data, season, activity_id, version_id, mode)
    })?;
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
        mode.is_object() && mode["startTime"].i64_or_zero() <= now
    } else {
        entry["open"] == true
    }
}
