use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use super::{chess_pool, AutoChessData};
use crate::RuleError;

pub fn active_version(data: &AutoChessData, now: i64) -> Result<(&str, &str), RuleError> {
    data.versions.as_object().into_iter().flatten()
        .filter(|(id, row)| {
            let start = row.get("startTime").and_then(Value::as_i64).unwrap_or(i64::MAX);
            let end = row.get("endTime").and_then(Value::as_i64).unwrap_or(i64::MIN);
            let activity = row.get("activityId").and_then(Value::as_str).unwrap_or("");
            start <= now && now < end && data.season(activity, id).is_some()
        })
        .max_by_key(|(id, row)| (
            row.get("startTime").and_then(Value::as_i64).unwrap_or(0),
            row.get("sortId").and_then(Value::as_i64).unwrap_or(0),
            id.as_str(),
        ))
        .and_then(|(id, row)| Some((row.get("activityId")?.as_str()?, id.as_str())))
        .ok_or_else(|| RuleError::bad_request("当前没有开放的卫戍协议序列"))
}

pub fn check_entry(state: &mut PlayerState) -> Result<(), RuleError> {
    if state.get_i64(&["dungeon", "stages", "main_01-10", "state"]).unwrap_or(0) < 3 {
        return Err(RuleError::bad_request("卫戍协议需要通关主线 1-10"));
    }
    if state.get(&["autochessPerm", "globalBan"]).and_then(|value| value.as_bool()) == Some(true) {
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

pub fn refresh(
    state: &mut PlayerState, package: &Package, data: &AutoChessData, now: i64,
) -> Result<(Vec<String>, Vec<String>), RuleError> {
    let (activity_id, version_id) = active_version(data, now)?;
    let version = data.version(version_id).ok_or_else(|| RuleError::internal("missing AutoChess version"))?;
    let season = data.season(activity_id, version_id).ok_or_else(|| RuleError::internal("missing AutoChess season"))?;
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
    refresh_modes(modes, package, rows, now, period)?;
    state.set_value(&["autochessPerm"], root)?;
    chess_pool::sync(state, package, data, activity_id, version_id)
}

pub fn battle_info(state: &mut PlayerState, activity_id: &str) -> Value {
    state.get(&["dnExt", "autochess", "runs", activity_id, "battleInfo"])
        .unwrap_or_else(|| json!({"modeId": "", "gameId": "", "status": 0, "curRound": 0}))
}
