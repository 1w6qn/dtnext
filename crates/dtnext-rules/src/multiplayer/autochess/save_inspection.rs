//! Narrow projection and writes for the local Stronghold save editor.
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::{AutoChessData, shop};
use crate::RuleError;

const ROOT: &str = "autochessPerm";
pub const MAX_VALUE: i64 = i32::MAX as i64;

pub fn has_solo_run(root: &Value, runs: &Value) -> bool {
    root["seasons"].as_object().into_iter().flat_map(|rows| rows.keys())
        .any(|id| runs.get(id).is_some())
}

pub(super) fn bond_name(data: Option<&AutoChessData>, id: &str) -> String {
    let row = data.map(|d| &d.shared["bondInfoDict"][id]);
    row.and_then(|v| v["bondName"].as_str().or_else(|| v["name"].as_str()))
        .filter(|s| !s.is_empty()).unwrap_or(id).chars().take(80).collect()
}


/// Split pool restrictions from activation. This projection uses the saved
/// server status without attempting to recalculate a client's headcount.
fn bond_diagnostics(
    run: &Value, data: Option<&AutoChessData>, season: Option<&Value>,
    mode: Option<&Value>, matching: bool,
) -> Option<Value> {
    let season = season.filter(|_| matching)?;
    let mode = mode?;
    let catalogue = season["bondInfoDict"].as_object()?;
    let contains = |list: &Value, id: &str| {
        list.as_array().map(|rows| rows.iter().any(|item| item.as_str() == Some(id)))
    };
    let draft = &run["openingBonds"];
    let excluded = draft["selected"].as_u64().filter(|index| *index < 2)
        .zip(draft["lockedIds"].as_array().filter(|rows| rows.len() == 2))
        .and_then(|(index, rows)| rows[index as usize].as_object());
    let economy = &run["economy"];
    let rows: Vec<_> = catalogue.iter().take(96).map(|(id, rule)| {
        let required = rule["activeCount"].as_i64().filter(|n| *n >= 0);
        let mode_disabled = contains(&mode["inactiveBondIdList"], id);
        let opening_pool_restricted = contains(&economy["openingBans"], id)
            .map(|restricted| restricted && mode_disabled != Some(true));
        let value = &economy["bonds"][id];
        let has_observation = rule["identifier"].as_i64().is_some()
            && value["bondIdentifier"] == rule["identifier"];
        let reported_members = has_observation.then(|| value["charCnt"].as_i64()
            .filter(|count| *count >= 0)).flatten();
        let reported_active = has_observation.then(|| value["isActive"].as_bool()).flatten();
        let exclusive_limit = (rule["activeConditionTemplate"] == "count_threshold_downward")
            .then(|| rule["activeParamList"][1].as_str().and_then(|limit| limit.parse::<i64>().ok()))
            .flatten();
        let (effect_state, reason) = match (mode_disabled, reported_active, reported_members, required) {
            (Some(true), _, _, _) => (Some("disabled_by_mode"), "mode_rule"),
            (_, Some(true), _, _) => (Some("active"), "saved_server_active"),
            (_, Some(false), Some(count), Some(need)) if count < need => {
                (Some("missing_members"), "below_threshold")
            }
            (_, Some(false), Some(count), _) if exclusive_limit.is_some_and(|max| count >= max) => {
                (None, "above_exclusive_member_limit")
            }
            (_, Some(false), _, _) => (None, "saved_server_inactive"),
            _ if opening_pool_restricted == Some(true) => (None, "opening_pool_restricted_no_server_status"),
            _ => (None, "no_saved_server_status"),
        };
        json!({"id":id, "name":bond_name(data,id), "effectState":effect_state,
            "reason":reason, "modeDisabled":mode_disabled, "openingPoolRestricted":opening_pool_restricted,
            "reportedMembers":reported_members, "requiredMembers":required,
            "reportedActive":reported_active, "exclusiveMemberLimit":exclusive_limit,
            "excludedChessCount":excluded.and_then(|rows| rows.get(id))
                .and_then(Value::as_array).map(Vec::len)})
    }).collect();
    Some(json!({"schema":1, "source":"saved_server_state", "rows":rows}))
}

fn solo_progress(run: &Value, activity: &str, data: Option<&AutoChessData>) -> Option<Value> {
    if run["activityId"].as_str()? != activity {
        return None;
    }
    // 联合局由房间库管理。玩家分区中的 team 可能只是导入或上次连接留下的引用。
    let phase = run["phase"].as_str()?;
    let resume = (phase == "paused").then(|| {
        if run["soloBattleStart"].is_object() {
            "battle"
        } else {
            run["pausedPreparationPhase"].as_str().unwrap_or("preparation")
        }
    });
    let version = run["versionId"].as_str()?;
    let season = data.and_then(|d| d.season(activity, version));
    let mode = season.and_then(|s| s["modeDataDict"].get(run["modeId"].as_str()?));
    let matching = data.map(|catalog| catalog.content_hash == run["contentHash"].as_str().unwrap_or("")
        && mode.is_some());
    let mode_bans = mode.and_then(|m| m["inactiveBondIdList"].as_array())
        .into_iter().flatten().filter_map(Value::as_str).take(64)
        .map(|id| bond_name(data, id)).collect::<Vec<_>>();
    let draft = &run["openingBonds"];
    let selected = draft["selected"].as_u64().filter(|i| *i < 2).map(|v| v as usize);
    let names = |list: &Value| list.as_array().into_iter().flatten().filter_map(Value::as_str)
        .take(64).map(|id| bond_name(data, id)).collect::<Vec<_>>();
    let check = &run["resumeCheck"];
    Some(json!({
        "version": version,
        "matching": matching,
        "modeBans": mode_bans,
        "bondDiagnostics": bond_diagnostics(run, data, season, mode, matching == Some(true)),
        "globalBans": names(&draft["addon"]),
        "personalBans": selected.map(|index| names(&draft["core"][1-index])),
        "selectedGroup": selected.map(|index| names(&draft["core"][index])),
        "resumeUntil": run["legacyReconnectUntil"].as_i64(),
        "checkedRound": check["round"].as_u64(),
        "resumeMatched": check["unchanged"].as_bool(),
        "mode": run["modeId"].as_str()?,
        "phase": phase,
        "resumePhase": resume,
        "round": run["round"].as_u64(),
        "hp": run["hp"].as_i64(),
        "coin": run["economy"]["coin"].as_i64(),
    }))
}

pub fn view(
    root: &Value, data: Option<&AutoChessData>, now: i64, runs: &Value, room_active: Option<bool>,
) -> Value {
    let active = data.and_then(|data| data.active_version(now));
    let seasons: Vec<_> = root["seasons"]
        .as_object()
        .into_iter()
        .flatten()
        .take(32)
        .filter_map(|(id, row)| {
            let version = row["versionId"].as_str()?;
            let is_current = active == Some((id.as_str(), version));
            let season = data.and_then(|data| data.season(id, version));
            let shop_id = season
                .and_then(|s| s.pointer("/seasonShop/shopId"))
                .and_then(Value::as_str);
            let mut strategies = Vec::new();
            let catalog = season.and_then(|s| s["bandDataListDict"].as_object());
            let known = row["band"].as_object();
            for key in catalog
                .or(known)
                .into_iter()
                .flat_map(|rows| rows.keys())
                .take(256)
            {
                let name = data
                    .and_then(|d| d.shared["bandDataDict"][key]["bandName"].as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(key);
                let flag = root["band"][key].as_i64().unwrap_or(0);
                strategies.push(json!({
                    "id": key, "name": name, "unlocked": flag > 0,
                    "progress": row["band"][key]["progress"]["value"].as_i64(),
                    "target": row["band"][key]["progress"]["target"].as_i64(),
                }));
            }
            let modes: Vec<_> = row["mode"].as_object().into_iter().flatten().take(64)
                .map(|(key, mode)| json!({
                    "id": key,
                    "name": season.and_then(|s| s["modeDataDict"][key]["name"].as_str()
                        .or_else(|| s["modeDataDict"][key]["modeName"].as_str())).unwrap_or(key),
                    "wins": mode["completeCnt"].as_i64().unwrap_or(0),
                    "unlocked": mode["unlock"].as_bool().unwrap_or(false),
                })).collect();
            Some(json!({
                "id": id, "version": version, "current": is_current,
                "solo": runs.get(id).and_then(|run| solo_progress(run, id, data)),
                "trophies": row["trophyNum"].as_i64(),
                "earned": row["farmCoin"].as_i64(),
                "balance": shop_id.and_then(|id| root["shop"]["seasonShop"][id]["coin"].as_i64()),
                "strategies": strategies, "modes": modes,
            }))
        })
        .collect();
    // 离线快照没有联合房间库，不能从空队伍或空引用断言当前可编辑。
    let busy = if has_solo_run(root, runs) { Some(true) } else { room_active };
    json!({"seasons": seasons, "busy": busy, "roomActive": room_active})
}

/// Returns false for stale data or an unsupported field. Values are validated
/// before the staged state is published by the owning shard.
pub fn set_value(
    state: &mut PlayerState,
    data: &AutoChessData,
    now: i64,
    activity: &str,
    version: &str,
    key: &str,
    expected: i64,
    value: i64,
) -> Result<bool, RuleError> {
    if !(0..=MAX_VALUE).contains(&value)
        || !(0..=MAX_VALUE).contains(&expected)
        || data.active_version(now) != Some((activity, version))
        || state
            .get_str(&[ROOT, "seasons", activity, "versionId"])
            .as_deref()
            != Some(version)
    {
        return Ok(false);
    }
    let Some(season) = data.season(activity, version) else {
        return Ok(false);
    };
    let path = match key {
        "trophies" => vec![ROOT, "seasons", activity, "trophyNum"],
        "balance" => {
            let Some(id) = season
                .pointer("/seasonShop/shopId")
                .and_then(Value::as_str)
                .filter(|id| !id.is_empty())
            else {
                return Ok(false);
            };
            vec![ROOT, "shop", "seasonShop", id, "coin"]
        }
        _ => {
            let Some(id) = key.strip_prefix("strategy:") else {
                return Ok(false);
            };
            if expected != 0
                || value != 1
                || season["bandDataListDict"].get(id).is_none()
                || data.shared["bandDataDict"].get(id).is_none()
            {
                return Ok(false);
            }
            vec![ROOT, "band", id]
        }
    };
    let current = state.get_i64(&path);
    if current.or_else(|| (key.starts_with("strategy:") && !state.contains(&path)).then_some(0))
        != Some(expected)
    {
        return Ok(false);
    }
    if expected != value {
        state.set_value(&path, json!(value))?;
        if key == "balance" {
            // The permanent storefront projects the active season wallet.
            shop::sync_permanent_balance(state, data, now)?;
        }
    }
    Ok(true)
}
