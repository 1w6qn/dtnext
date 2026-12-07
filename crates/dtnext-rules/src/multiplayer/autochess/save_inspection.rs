//! Narrow projection and writes for the local Stronghold save editor.
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::{AutoChessData, shop, simulation};
use crate::RuleError;

const ROOT: &str = "autochessPerm";
pub const MAX_VALUE: i64 = i32::MAX as i64;

pub fn view(root: &Value, data: Option<&AutoChessData>, now: i64, busy: bool) -> Value {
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
                "trophies": row["trophyNum"].as_i64(),
                "earned": row["farmCoin"].as_i64(),
                "balance": shop_id.and_then(|id| root["shop"]["seasonShop"][id]["coin"].as_i64()),
                "strategies": strategies, "modes": modes,
            }))
        })
        .collect();
    json!({"seasons": seasons, "busy": busy})
}

pub fn run_in_progress(state: &mut PlayerState, activity: &str) -> bool {
    simulation::has_run(state, activity)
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
