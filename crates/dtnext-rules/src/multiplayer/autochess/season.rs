use dtnext_data::Package;
use dtnext_state::PlayerState;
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

pub fn check_entry(state: &mut PlayerState, activity: &str) -> Result<(), RuleError> {
    if state.get_i64(&["dungeon", "stages", "main_01-10", "state"]).unwrap_or(0) < 3 {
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
        value.as_str().or_else(|| package.enum_name("enum__Torappu_ActAutoChessModeType", value.as_i64()?))
    }).unwrap_or("")
}

fn refresh_modes(
    modes: &mut Map<String, Value>, package: &Package, rows: &Map<String, Value>,
    now: i64, period: &str,
) -> Result<(), RuleError> {
    let completed = modes.clone();
    for (id, row) in rows {
        let kind = mode_kind(package, row);
        let difficulty = row.get("difficulty").and_then(Value::as_i64).unwrap_or(1);
        let previous_complete = rows.iter().any(|(other_id, other)| {
            mode_kind(package, other) == kind
                && other.get("groupList") == row.get("groupList")
                && other.get("difficulty").and_then(Value::as_i64).unwrap_or(1) >= difficulty - 1
                && completed.get(other_id).and_then(|value| value.get("completeCnt"))
                    .and_then(Value::as_i64).unwrap_or(0) > 0
        });
        let cross_complete = row.get("unlockDiffierentModeId").and_then(Value::as_str)
            .and_then(|other| completed.get(other)).and_then(|value| value.get("completeCnt"))
            .and_then(Value::as_i64).unwrap_or(0) > 0;
        let mode = modes.entry(id.clone()).or_insert_with(|| json!({"unlock": false, "completeCnt": 0}));
        let mode = mode.as_object_mut().ok_or_else(|| RuleError::internal("invalid AutoChess mode"))?;
        let unlocked = mode.get("unlock").and_then(Value::as_bool).unwrap_or(false)
            || difficulty <= 1 || previous_complete || cross_complete;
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

// The regulation client builds its picker from SeasonInfo.band, not just
// from the static catalogue. Materialize catalogue entries without awarding
// progress or changing prior unlock/completion data.
fn refresh_regulation_bands(
    bands: &mut Map<String, Value>, season: &Value,
) -> Result<(), RuleError> {
    let catalogue = season["bandDataListDict"].as_object()
        .ok_or_else(|| RuleError::internal("missing AutoChess band catalogue"))?;
    for id in catalogue.keys() {
        bands.entry(id.clone()).or_insert_with(|| json!({
            "progress": {"value": 0, "target": 0},
            "passCnt": 0,
        }));
    }
    Ok(())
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
    if state.get_i64(&["dungeon", "stages", "main_01-10", "state"]).unwrap_or(0) < 3 {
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
    let version = data.version(version_id).ok_or_else(|| RuleError::internal("missing AutoChess version"))?;
    let season = data.season(activity_id, version_id).ok_or_else(|| RuleError::internal("missing AutoChess season"))?;
    if data.is_legacy() {
        legacy::refresh(state, season, activity_id, now)?;
        legacy::refresh_missions(state, package, activity_id, now)?;
        if data.active_version(now) == Some((activity_id, version_id)) {
            return chess_pool::sync(state, package, data, activity_id, version_id);
        }
        return Ok((Vec::new(), Vec::new()));
    }
    let period = version.get("periodType").and_then(|value| {
        value.as_str().or_else(|| package.enum_name("enum__Torappu_AutoChessPeriodType", value.as_i64()?))
    }).ok_or_else(|| RuleError::internal("unknown AutoChess period"))?;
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
    if !simulation::has_run(state, activity_id) {
        let team = object(current, "team")?;
        for key in ["teamId", "serverAddress", "serverToken"] {
            team.insert(key.into(), json!(""));
        }
    }
    refresh_regulation_bands(object(current, "band")?, season)?;
    let modes = object(current, "mode")?;
    let rows = season.get("modeDataDict").and_then(Value::as_object)
        .ok_or_else(|| RuleError::internal("missing AutoChess modes"))?;
    let previous = modes.clone();
    refresh_modes(modes, package, rows, now, period)?;
    for (id, mode) in modes.iter() {
        let was_available = previous.get(id).is_some_and(|m| m["open"] == true && m["unlock"] == true);
        if !was_available && mode["open"] == true && mode["unlock"] == true {
            crate::system_push::enqueue(state, "autoChessSeasonUnlockMode",
                json!({"actId":activity_id,"modeId":id}))?;
        }
    }
    state.set_value(&["autochessPerm"], root)?;
    ensure_regulation_activity(state, activity_id)?;
    super::shop::sync_permanent_balance(state, data, now)?;
    chess_pool::sync(state, package, data, activity_id, version_id)
}

pub(super) fn mode_open(data: &AutoChessData, mode: &Value, entry: &Value, now: i64) -> bool {
    if data.is_legacy() {
        mode.is_object() && mode["startTime"].as_i64().unwrap_or(0) <= now
    } else {
        entry["open"] == true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regulation_default_unlocks_require_no_condition_and_preserve_earned_values() {
        let shared = json!({"bandDataDict": {
            "first": {"unlockDesc": null},
            "blank": {"unlockDesc": ""},
            "earned": {"unlockDesc": "requires a win"},
            "locked": {"unlockDesc": "requires a win"},
            "unmapped": {},
            "previous_season": {"unlockDesc": null}
        }});
        let season = json!({"bandDataListDict": {
            "first": {}, "blank": {}, "earned": {}, "locked": {}, "unmapped": {}
        }});
        let mut unlocks = json!({"first": 0, "earned": 3, "duplicate": 5})
            .as_object().unwrap().clone();
        for _ in 0..2 {
            refresh_default_band_unlocks(&mut unlocks, &shared, &season).unwrap();
        }
        assert_eq!(Value::Object(unlocks), json!({"first": 1, "blank": 1, "earned": 3, "duplicate": 5}));
    }

    #[test]
    fn regulation_band_picker_has_catalogue_entries_without_resetting_progress() {
        let mut bands = json!({"band_a":{"progress":{"value":3,"target":4},"passCnt":2}})
            .as_object().unwrap().clone();
        let catalogue = json!({"bandDataListDict":{"band_a":{},"band_b":{}}});
        refresh_regulation_bands(&mut bands, &catalogue).unwrap();
        refresh_regulation_bands(&mut bands, &catalogue).unwrap();
        assert_eq!(bands["band_a"], json!({"progress":{"value":3,"target":4},"passCnt":2}));
        assert_eq!(bands["band_b"], json!({"progress":{"value":0,"target":0},"passCnt":0}));
    }

    #[test]
    fn regulation_registers_native_activity_without_resetting_progress() {
        let mut player = PlayerState::from_parts(vec![
            ("activity".to_owned(), b"{}".to_vec()),
            ("dungeon".to_owned(), br#"{"stages":{"main_01-10":{"state":2}}}"#.to_vec()),
        ]).unwrap();
        let path = ["activity", "AUTOCHESS", "act3autochess"];
        ensure_regulation_activity(&mut player, "act3autochess").unwrap();
        assert!(player.get(&path).is_none());

        player.set_value(&["dungeon", "stages", "main_01-10", "state"], json!(3)).unwrap();
        ensure_regulation_activity(&mut player, "act3autochess").unwrap();
        assert_eq!(player.get(&path), Some(json!({
            "dailyMission": {"process": 0, "state": 0},
            "milestone": {"point": 0, "got": []}
        })));
        player.set_value(&["activity", "AUTOCHESS", "act3autochess", "milestone", "point"], json!(17)).unwrap();
        ensure_regulation_activity(&mut player, "act3autochess").unwrap();
        assert_eq!(player.get_i64(&["activity", "AUTOCHESS", "act3autochess", "milestone", "point"]), Some(17));
        assert!(player.get(&["activity", "AUTOCHESS_SEASON", "act3autochess"]).is_none());
    }
}
