use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

mod dex;
mod invitation;

pub use dex::{apply_exchange, prepare_exchange};

pub const ACTIVITY_ID: &str = "act1arkhub";
pub const HUB: &[&str] = &["activity", "ARK_HUB", ACTIVITY_ID];
pub const PIXEL_BYTES: usize = 24 * 24 * 3;
pub const PIXEL_PUBLISH_LIMIT: u64 = 50;
const PHASE_TWO: i64 = 1_787_040_000;
const COIN: &[&str] = &["activity", "ARK_HUB", ACTIVITY_ID, "coin"];
const SHOP_COIN: &[&str] = &["tshop", "shop_act1arkhub", "coin"];

pub fn pixel_publish_period(now: i64) -> &'static str {
    if now < PHASE_TWO {
        "1"
    } else {
        "2"
    }
}
const PRIVATE: &[&str] = &["dnExt", "arkhub"];
const MISSIONS: &[&str] = &["mission", "missions", "ACTIVITY"];
const TABLE: &str = "activity_table";
const ROOT: &str = "clz_Torappu_ActivityTable";

pub fn configuration(package: &Package) -> Option<dtnext_data::Record<'_>> {
    let root = package.root_record(TABLE, ROOT)?.table("Activity")?;
    let activities = root.list("TypeActArkHubData")?;
    (0..activities.len())
        .filter_map(|index| activities.table(index))
        .find(|record| record.str("Key") == Some(ACTIVITY_ID))?
        .table("Value")
}

pub fn initialize(state: &mut PlayerState, package: Option<&Package>) -> Result<(), RuleError> {
    if state.get(HUB).is_none() {
        let coin = state.get_i64(SHOP_COIN).unwrap_or(0);
        let secretary = state.get(&["status", "secretary"]).unwrap_or(json!(""));
        let skin = state
            .get(&["status", "secretarySkinId"])
            .unwrap_or(json!(""));
        write(
            state,
            HUB,
            json!({
                "coin": coin, "secretary": secretary, "secretarySkinId": skin,
                "secretarySkinSp": false, "protectTs": -1, "squads": [],
                "globalBan": false, "reviewedPixelArts": {}
            }),
        )?;
    }
    if let Some(package) = package {
        update_missions(state, package, None)?;
    }
    Ok(())
}

pub fn execute(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    initialize(state, None)?;
    let response = match action {
        "syncInfo" | "enterHall" | "getFriendUidList" | "getPixelArt" => json!({}),
        "profile" => json!({
            "nickname": state.get(&["status", "nickName"]).unwrap_or(json!("")),
            "nickNumber": state.get(&["status", "nickNumber"]).unwrap_or(json!("")),
            "level": state.get_i64(&["status", "level"]).unwrap_or(1),
            "hub": state.get(HUB),
            "local": state.get(PRIVATE),
            "dex": dex::execute(state, package, now, "profileDex", args)?,
        }),
        "setSecretary" => {
            let secretary = text(args, "secretary", 80)?;
            let skin = text(args, "secretarySkinId", 100)?;
            let special = args["secretarySkinSp"].as_bool().unwrap_or_default();
            write(state, &hub("secretary"), json!(secretary))?;
            write(state, &hub("secretarySkinId"), json!(skin))?;
            write(state, &hub("secretarySkinSp"), json!(special))?;
            json!({"result": 0})
        }
        "setSquad" => {
            let index = args["index"]
                .as_u64()
                .filter(|n| *n < 4)
                .ok_or_else(invalid)? as usize;
            let slots = args["slots"]
                .as_array()
                .filter(|list| list.len() <= 12)
                .ok_or_else(invalid)?;
            let mut inst_ids = std::collections::BTreeSet::new();
            for slot in slots.iter().filter(|slot| !slot.is_null()) {
                let id = slot["charInstId"]
                    .as_i64()
                    .filter(|id| *id >= 0)
                    .ok_or_else(invalid)?;
                if id != 0
                    && (!inst_ids.insert(id)
                        || state.get(&["troop", "chars", &id.to_string()]).is_none())
                {
                    return Err(invalid());
                }
            }
            let mut squads = state
                .get(&hub("squads"))
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            if squads.len() <= index {
                squads.resize_with(index + 1, || json!({"slots": []}));
            }
            squads[index] = json!({"slots": slots});
            write(state, &hub("squads"), json!(squads))?;
            json!({})
        }
        "reviewPixelArt" => {
            let items = args["items"]
                .as_array()
                .filter(|items| items.len() <= 100)
                .ok_or_else(invalid)?;
            let mut reviewed = state
                .get(&hub("reviewedPixelArts"))
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            for item in items {
                let uid = text(item, "uid", 64)?;
                let id = item["pixel_art_id"]
                    .as_u64()
                    .filter(|n| *n > 0)
                    .ok_or_else(invalid)?;
                let status = item["status"]
                    .as_i64()
                    .and_then(|n| i32::try_from(n).ok())
                    .ok_or_else(invalid)?;
                if uid.is_empty() {
                    return Err(invalid());
                }
                reviewed.insert(id.to_string(), json!({"uid": uid, "status": status}));
            }
            if reviewed.len() > 1000 {
                return Err(invalid());
            }
            write(state, &hub("reviewedPixelArts"), Value::Object(reviewed))?;
            json!({"code": 0, "message": ""})
        }
        "report" => {
            let target = text(args, "uid", 64)?;
            let reasons = args["reasons"]
                .as_array()
                .filter(|values| !values.is_empty() && values.len() <= 16)
                .ok_or_else(invalid)?;
            if target.is_empty()
                || reasons
                    .iter()
                    .any(|v| v.as_str().is_none_or(|s| s.is_empty() || s.len() > 128))
            {
                return Err(invalid());
            }
            let mut reports = state
                .get(&private("reports"))
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default();
            if !reports.iter().any(|report| {
                report["uid"] == target
                    && report["reasons"].as_array() == Some(reasons)
                    && report["ts"] == now
            }) {
                if reports.len() >= 100 {
                    reports.remove(0);
                }
                reports.push(json!({"uid": target, "reasons": reasons, "ts": now}));
                write(state, &private("reports"), json!(reports))?;
            }
            json!({})
        }
        "refreshHallInvites" | "receiveHallInvite" | "processHallInvite" | "joinInvitedHall" => {
            invitation::execute(state, package, now, action, args)?
        }
        "recordExchangeRequest" => {
            let path = private("creatureExchanged");
            let count = state.get_i64(&path).unwrap_or_default();
            state.set_i64(&path, count.saturating_add(1))?;
            json!({})
        }
        "advanceGuide" => {
            let flag = text(args, "flag", 64)?;
            let status = args["status"]
                .as_i64()
                .filter(|status| (1..=2).contains(status))
                .ok_or_else(invalid)?;
            let path = ["dnExt", "arkhub", "guideFlags", flag];
            if state.get_i64(&path).unwrap_or_default() < status {
                write(state, &path, json!(status))?;
            }
            json!({})
        }
        "updateSettings" => {
            let updates = args.as_object().filter(|map| map.len() <= 64).ok_or_else(invalid)?;
            let mut saved = state.get(&private("settings")).and_then(|value| value.as_object().cloned()).unwrap_or_default();
            saved.extend(updates.clone());
            write(state, &private("settings"), Value::Object(saved))?;
            json!({})
        }
        "savePixelArt"
        | "publishPixelArt"
        | "deletePixelArt"
        | "collectPixelArt"
        | "deletePixelArtCollection"
        | "setPixelArtAlbumDisplay"
        | "setPixelArtDisplay"
        | "setPixelArtNicknameVisible"
        | "setPixelArtShowDisplay" => pixel_state(state, now, action, args)?,
        _ => dex::execute(state, package, now, action, args)?,
    };
    if let Some(package) = package {
        update_missions(state, package, Some(now))?;
        update_medals(state, package, now)?;
    }
    Ok(response)
}

fn pixel_state(
    state: &mut PlayerState,
    now: i64,
    action: &str,
    args: &Value,
) -> Result<Value, RuleError> {
    let id = args["id"].as_u64().ok_or_else(invalid)?.to_string();
    let album = ["dnExt", "arkhub", "album", id.as_str()];
    let collection = ["dnExt", "arkhub", "pixelCollection", id.as_str()];
    match action {
        "savePixelArt" => {
            let mut image = state
                .get(&album)
                .unwrap_or_else(|| json!({"created": now, "published": false}));
            if image["published"].as_bool() == Some(true) {
                return Err(RuleError::bad_request("不能覆盖已发布的画像"));
            }
            let count = state
                .object_keys(&private("album"))
                .map_or(0, |keys| keys.len());
            if image["md5"].is_null() && count >= 30 {
                return Err(RuleError::bad_request("画像册已满"));
            }
            let md5 = text(args, "md5", 32)?;
            if md5.len() != 32 || !md5.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(invalid());
            }
            if image["md5"] != md5 {
                let revision = image["revision"].as_u64().unwrap_or(0) + 1;
                image["md5"] = json!(md5);
                image["updated"] = json!(now);
                image["revision"] = json!(revision);
                write(state, &album, image.clone())?;
            }
            Ok(image)
        }
        "publishPixelArt" => {
            let mut image = state.get(&album).ok_or_else(invalid)?;
            if let Some(md5) = args["md5"].as_str().filter(|md5| !md5.is_empty()) {
                if image["md5"] != md5.to_ascii_lowercase() {
                    return Err(invalid());
                }
            }
            if image["published"].as_bool() != Some(true) {
                let count = state.get_i64(&private("pixelPublished")).unwrap_or(0);
                let path = [
                    "dnExt",
                    "arkhub",
                    "pixelPublishPeriod",
                    pixel_publish_period(now),
                ];
                let used = state.get_i64(&path).unwrap_or(0);
                if used >= PIXEL_PUBLISH_LIMIT as i64 {
                    return Err(RuleError::bad_request("画像发布次数已用完"));
                }
                image["published"] = json!(true);
                image["publishedAt"] = json!(now);
                write(state, &album, image.clone())?;
                write(
                    state,
                    &private("pixelPublished"),
                    json!(count.saturating_add(1)),
                )?;
                write(state, &path, json!(used + 1))?;
            }
            let used = state
                .get_i64(&[
                    "dnExt",
                    "arkhub",
                    "pixelPublishPeriod",
                    pixel_publish_period(now),
                ])
                .unwrap_or(0);
            image["remainingPublishCount"] =
                json!((PIXEL_PUBLISH_LIMIT as i64).saturating_sub(used));
            Ok(image)
        }
        "deletePixelArt" => {
            state.remove_value(&album).map_err(internal)?;
            Ok(json!({}))
        }
        "collectPixelArt" => {
            if state.get(&collection).is_none() {
                let uid = text(args, "uid", 64)?;
                let count = state
                    .object_keys(&private("pixelCollection"))
                    .map_or(0, |keys| keys.len());
                if uid.is_empty() || count >= 30 {
                    return Err(RuleError::bad_request("画像收藏无效或已满"));
                }
                write(state, &collection, json!({"uid": uid, "collectedAt": now}))?;
                let seen = ["dnExt", "arkhub", "collectedOnce", id.as_str()];
                if state.get(&seen).is_none() {
                    let total = state.get_i64(&private("pixelCollected")).unwrap_or(0);
                    write(state, &seen, json!(true))?;
                    write(
                        state,
                        &private("pixelCollected"),
                        json!(total.saturating_add(1)),
                    )?;
                }
            }
            Ok(state.get(&collection).unwrap_or_default())
        }
        "deletePixelArtCollection" => {
            state.remove_value(&collection).map_err(internal)?;
            Ok(json!({}))
        }
        _ => {
            if action == "setPixelArtDisplay"
                && id != "0"
                && state.get(&album).is_none()
                && state.get(&collection).is_none()
            {
                return Err(invalid());
            }
            write(state, &private(action), args.clone())?;
            Ok(json!({}))
        }
    }
}

fn update_missions(
    state: &mut PlayerState,
    package: &Package,
    now: Option<i64>,
) -> Result<(), RuleError> {
    let Some(list) = package
        .root_record(TABLE, ROOT)
        .and_then(|root| root.list("MissionData"))
    else {
        return Ok(());
    };
    let mut aggregate = Vec::new();
    for index in 0..list.len() {
        let Some(mission) = list.table(index) else {
            continue;
        };
        if mission.str("MissionGroup") != Some(ACTIVITY_ID) {
            continue;
        }
        let Some(id) = mission.str("Id") else {
            continue;
        };
        let Some(params) = mission.list("Param") else {
            continue;
        };
        let template = mission.str("Template").unwrap_or_default();
        let parameter = if template == "ArkhubDailyMissionCompleted" {
            4
        } else {
            2
        };
        if template == "ArkhubMissionCompleted" {
            if let Some(required) = params.str(2) {
                aggregate.push((id, required));
            }
            continue;
        }
        let Some(target) = params
            .str(parameter)
            .and_then(|n| n.parse::<i64>().ok())
            .filter(|n| *n > 0)
        else {
            continue;
        };
        let counter = match template {
            "ArkhubCreatureCollection" if params.str(3) == Some("arkhubMissionCollection2") => {
                "activeCreatureCollected"
            }
            "ArkhubCreatureCollection" => "creatureCollected",
            "ArkhubCreatureCaptured" => "creatureCaptured",
            "ArkhubCreatureExchange" => "creatureExchanged",
            "ArkhubPassDexBattle" => "duelCount",
            "ArkhubPublishPixelArt" => "pixelPublished",
            "ArkhubCollectPixelArt" => "pixelCollected",
            "ArkhubDailyMissionCompleted"
                if params
                    .str(2)
                    .and_then(local_timestamp)
                    .is_some_and(|start| start >= PHASE_TWO) =>
            {
                "phaseTwoSupplyDays"
            }
            "ArkhubDailyMissionCompleted" => "dailySupplyDays",
            _ => continue,
        };
        let in_window = template != "ArkhubDailyMissionCompleted"
            || now.is_some_and(|now| {
                params
                    .str(2)
                    .and_then(local_timestamp)
                    .zip(params.str(3).and_then(local_timestamp))
                    .is_some_and(|(start, end)| (start..=end).contains(&now))
            });
        let value = if in_window {
            state.get_i64(&private(counter)).unwrap_or(0)
        } else {
            0
        };
        update_mission(state, id, value, target)?;
    }
    for (id, required) in aggregate {
        let value = state
            .get_i64(&["dnExt", "arkhub", "guideFlags", required])
            .unwrap_or_default();
        update_mission(state, id, i64::from(value > 0), 1)?;
    }
    Ok(())
}

fn local_timestamp(value: &str) -> Option<i64> {
    let mut parts = value.split(['-', '/', ' ', ':']).map(str::parse::<i64>);
    let [year, month, day, hour, minute, second] =
        [(); 6].map(|_| parts.next().and_then(Result::ok));
    let days = crate::tower::days_from_civil(year?, month?, day?);
    Some(days * 86_400 + (hour? - 8) * 3600 + minute? * 60 + second?)
}

fn update_medals(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    let counters = [
        ("medal_activity_1arkhub_01", "pixelCollected", None),
        ("medal_activity_1arkhub_02", "creatureCollected", None),
        (
            "medal_activity_1arkhub_025",
            "creatureCollected",
            Some("alterCollected"),
        ),
    ];
    for (id, counter, extra) in counters {
        let Some(params) = package
            .record(crate::medal::MEDAL_TABLE, crate::medal::MEDAL_CONTAINER, id)
            .and_then(|row| row.list("UnlockParam"))
        else {
            continue;
        };
        let Some(target) = params
            .str(2)
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|&target| target > 0)
        else {
            continue;
        };
        let path = ["medal", "medals", id];
        let mut entry = state
            .get(&path)
            .unwrap_or_else(|| json!({"id": id, "fts": -1, "rts": -1}));
        if entry["fts"].as_i64().is_some_and(|ts| ts > 0) {
            continue;
        }
        let eligible = extra.is_none_or(|counter| {
            let required = params
                .str(3)
                .and_then(|value| value.parse::<i64>().ok())
                .unwrap_or(1);
            state.get_i64(&private(counter)).unwrap_or(0) >= required
        });
        let prior = entry["val"][0][0].as_i64().unwrap_or(0);
        let current = if eligible {
            state.get_i64(&private(counter)).unwrap_or(0)
        } else {
            0
        };
        let value = prior.max(current).min(target);
        entry["val"] = json!([[value, target]]);
        if value >= target {
            entry["fts"] = json!(now);
        }
        write(state, &path, entry)?;
    }
    Ok(())
}

fn update_mission(
    state: &mut PlayerState,
    id: &str,
    value: i64,
    target: i64,
) -> Result<(), RuleError> {
    let path = [MISSIONS[0], MISSIONS[1], MISSIONS[2], id];
    let mut mission = state.get(&path).unwrap_or_else(|| json!({}));
    let status = mission["state"].as_i64().unwrap_or(0);
    if status == crate::mission::MISSION_STATE_CLAIMED {
        return Ok(());
    }
    let prior = mission["progress"][0]["value"].as_i64().unwrap_or(0);
    let value = value.max(prior).clamp(0, target);
    mission["state"] = json!(crate::mission::MISSION_STATE_ACTIVE);
    mission["progress"] = json!([{"value": value, "target": target}]);
    write(state, &path, mission)
}

fn hub(key: &str) -> [&str; 4] {
    [HUB[0], HUB[1], HUB[2], key]
}

fn private(key: &str) -> [&str; 3] {
    [PRIVATE[0], PRIVATE[1], key]
}

fn text<'a>(args: &'a Value, key: &str, max: usize) -> Result<&'a str, RuleError> {
    args[key]
        .as_str()
        .filter(|text| text.len() <= max)
        .ok_or_else(invalid)
}

fn write(state: &mut PlayerState, path: &[&str], value: Value) -> Result<(), RuleError> {
    state.set_value(path, value).map(|_| ()).map_err(internal)
}

fn invalid() -> RuleError {
    RuleError::bad_request("奇象巡展请求参数无效")
}

fn internal(error: impl std::fmt::Display) -> RuleError {
    RuleError::internal(error.to_string())
}
