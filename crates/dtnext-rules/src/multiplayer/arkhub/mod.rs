use std::{collections::BTreeMap, num::NonZeroU32};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

mod dex;
mod invitation;
mod npc_pixel;

pub use dex::{apply_exchange, prepare_exchange};
pub use npc_pixel::grant_npc_duel_pixel;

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

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PrivateRoomPolicy {
    create_cooldown_seconds: NonZeroU32,
}

fn private_room_cooldown_seconds(package: &Package) -> Result<i64, RuleError> {
    const AUDITED: &[u8] = include_bytes!("../../../../../data/rule-data/arkhub-private-room.json");
    let policies = package.cached_projection(|| {
        let raw = package.rule_data("arkhub-private-room").unwrap_or(AUDITED);
        dtnext_json::from_slice::<BTreeMap<String, PrivateRoomPolicy>>(raw)
            .map_err(|err| RuleError::internal(format!("invalid ArkHub private-room rule data: {err}")))
    });
    let policy = policies.as_ref().as_ref().map_err(Clone::clone)?
        .get(ACTIVITY_ID)
        .ok_or_else(|| RuleError::internal("missing ArkHub private-room policy for this activity"))?;
    Ok(i64::from(policy.create_cooldown_seconds.get()))
}

fn initialize(state: &mut PlayerState) -> Result<(), RuleError> {
    let coin = state
        .get_i64(COIN)
        .or_else(|| state.get_i64(SHOP_COIN))
        .unwrap_or_default();
    if state.get(HUB).is_none() {
        let secretary = state.get(&["status", "secretary"]).unwrap_or(json!(""));
        let skin = state
            .get(&["status", "secretarySkinId"])
            .unwrap_or(json!(""));
        let special = state
            .get(&["status", "secretarySkinSp"])
            .unwrap_or(json!(false));
        write(
            state,
            HUB,
            json!({
                "coin": coin, "secretary": secretary, "secretarySkinId": skin,
                "secretarySkinSp": special, "protectTs": -1, "squads": [],
                "globalBan": false, "reviewedPixelArts": {}
            }),
        )?;
    }
    if state.get_i64(COIN).is_none() {
        state.set_i64(COIN, coin)?;
    }
    if state.get(&["tshop", "shop_act1arkhub"]).is_none() {
        state.set_value(
            &["tshop", "shop_act1arkhub"],
            json!({"coin": coin, "info": [], "progressInfo": {}}),
        )?;
    } else if state.get_i64(SHOP_COIN).is_none() {
        state.set_i64(SHOP_COIN, coin)?;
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
    if matches!(action, "enterHall" | "profile" | "syncInfo" | "reservePrivateRoom") {
        check_entry(state, package, now, action == "syncInfo")?;
    }
    initialize(state)?;
    let response = match action {
        "syncInfo" | "enterHall" | "getFriendUidList" | "getPixelArt" => json!({}),
        "reservePrivateRoom" => {
            let field = hub("protectTs");
            if state.get_i64(&field).is_some_and(|until| now < until) {
                return Ok(json!({"reserved": false}));
            }
            let package = package.ok_or_else(|| RuleError::internal("ArkHub content package not loaded"))?;
            let cooldown_seconds = private_room_cooldown_seconds(package)?;
            state.set_i64(&field, now.saturating_add(cooldown_seconds))?;
            return Ok(json!({"reserved": true}));
        }
        "profile" => json!({
            "nickname": state.get(&["status", "nickName"]).unwrap_or(json!("")),
            "nickNumber": state.get(&["status", "nickNumber"]).unwrap_or(json!("")),
            "level": state.get_i64(&["status", "level"]).unwrap_or(1),
            "sceneSpawn": args["mapId"].as_i64().and_then(|map| scene_spawn(package?, map)),
            "hub": state.get(HUB),
            "local": state.get(PRIVATE),
            "pixelDisplay": pixel_display(state),
            "dex": dex::execute(state, package, now, "profileDex", args)?,
        }),
        "setSecretary" => {
            let secretary = text(args, "secretary", 80)?;
            let skin = text(args, "secretarySkinId", 100)?;
            let special = args["secretarySkinSp"].as_bool().unwrap_or_default();
            let package =
                package.ok_or_else(|| RuleError::internal("内容包未加载，无法校验参展形象"))?;
            crate::char_rotation::validate_owned_appearance(state, package, secretary, skin)?;
            write(state, &hub("secretary"), json!(secretary))?;
            write(state, &hub("secretarySkinId"), json!(skin))?;
            write(state, &hub("secretarySkinSp"), json!(special))?;
            json!({"result": 0})
        }
        "setSquad" => {
            let content = dex::Content::load(package)?;
            let max_slots = content.limit("OperatorTeamSize")?;
            let index = args["index"]
                .as_u64()
                .filter(|n| *n < 4)
                .ok_or_else(invalid)? as usize;
            let slots = crate::quest::parse_slots(&args["slots"])?;
            if slots.len() > max_slots {
                return Err(invalid());
            }
            let mut inst_ids = std::collections::BTreeSet::new();
            for slot in slots.iter().flatten() {
                let id = slot.char_inst_id;
                if id != 0
                    && (id < 0
                        || !inst_ids.insert(id)
                        || state.get(&["troop", "chars", &id.to_string()]).is_none())
                {
                    return Err(invalid());
                }
            }
            let slots: Vec<_> = slots
                .iter()
                .map(|slot| {
                    slot.as_ref()
                        .map(crate::quest::slot_json)
                        .unwrap_or(Value::Null)
                })
                .collect();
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
            let updates = args
                .as_object()
                .filter(|map| map.len() <= 64)
                .ok_or_else(invalid)?;
            let mut saved = state
                .get(&private("settings"))
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default();
            saved.extend(updates.clone());
            write(state, &private("settings"), Value::Object(saved))?;
            json!({})
        }
        "pixelCreator" => {
            let display = pixel_display(state);
            json!({
                "showNickname": display["showNickname"],
                "nickname": state.get(&["status", "nickName"]),
                "nickNumber": state.get(&["status", "nickNumber"]),
            })
        }
        "pixelSettings" => {
            let mut display = pixel_display(state);
            let used = state
                .get_i64(&[
                    "dnExt",
                    "arkhub",
                    "pixelPublishPeriod",
                    pixel_publish_period(now),
                ])
                .unwrap_or_default();
            display["remainingPublishCount"] =
                json!(PIXEL_PUBLISH_LIMIT.saturating_sub(used.max(0) as u64));
            display
        }
        "savePixelArt"
        | "publishPixelArt"
        | "deletePixelArt"
        | "collectPixelArt"
        | "recordPixelCollector"
        | "deletePixelArtCollection"
        | "setPixelArtAlbumDisplay"
        | "setPixelArtDisplay"
        | "setPixelArtNicknameVisible"
        | "setPixelArtShowDisplay" => pixel_state(state, now, action, args)?,
        _ => dex::execute(state, package, now, action, args)?,
    };
    if let Some(package) = package {
        update_missions(state, package, now)?;
        update_medals(state, package, now)?;
    }
    Ok(response)
}

fn check_entry(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward_period: bool,
) -> Result<(), RuleError> {
    if state
        .get_i64(&["dungeon", "stages", "main_01-10", "state"])
        .unwrap_or_default()
        < 3
    {
        return Err(RuleError::bad_request("奇象巡展需要通关主线 1-10"));
    }
    let entries = package
        .and_then(|package| package.root_record(TABLE, ROOT))
        .and_then(|root| root.list("BasicInfo"))
        .ok_or_else(|| RuleError::internal("奇象巡展活动日历未加载"))?;
    let event = (0..entries.len())
        .filter_map(|index| entries.table(index))
        .find(|entry| entry.str("Key") == Some(ACTIVITY_ID))
        .and_then(|entry| entry.table("Value"))
        .ok_or_else(|| RuleError::bad_request("奇象巡展未开放"))?;
    let start = event.i64("StartTime").unwrap_or_default();
    let end = event.i64("EndTime").unwrap_or_default();
    let deadline = if reward_period {
        event.i64("RewardEndTime").unwrap_or(end).max(end)
    } else {
        end
    };
    if now < start || now > deadline {
        return Err(RuleError::bad_request("奇象巡展未开放"));
    }
    Ok(())
}

fn scene_spawn(package: &Package, map: i64) -> Option<[f32; 3]> {
    let scenes = package
        .record("arkvent_table", "ArkventDataMap", ACTIVITY_ID)?
        .list("SceneDataMap")?;
    let position = (0..scenes.len())
        .filter_map(|index| scenes.table(index))
        .find(|entry| entry.i64("Key") == Some(map))?
        .table("Value")?
        .table("SpawnPos")?;
    Some(["X", "Y", "Z"].map(|axis| position.f32(axis).unwrap_or_default()))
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
                image["reviewStatus"] = json!(1);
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
            state.remove_value_with_delta(&["activity", "ARK_HUB", ACTIVITY_ID, "reviewedPixelArts", &id])
                .map_err(internal)?;
            clear_pixel_selection(state, "setPixelArtDisplay", &id)?;
            clear_pixel_selection(state, "setPixelArtAlbumDisplay", &id)?;
            Ok(pixel_display(state))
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
                let mut item = json!({"uid": uid, "collectedAt": now, "anonymous": true});
                if args["showNickname"] == true {
                    item["anonymous"] = json!(false);
                    item["nickname"] = json!(text(args, "nickname", 128)?);
                    item["nickNumber"] = json!(text(args, "nickNumber", 32)?);
                }
                write(state, &collection, item)?;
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
        "recordPixelCollector" => {
            let collector = text(args, "collector", 64)?;
            let seen = [
                "dnExt",
                "arkhub",
                "album",
                id.as_str(),
                "collectors",
                collector,
            ];
            if !state.get(&album).is_some_and(|row| pixel_public(&row)) {
                return Err(invalid());
            }
            if state.get(&seen).is_none() {
                write(state, &seen, json!(true))?;
                let path = ["dnExt", "arkhub", "album", id.as_str(), "collectedCount"];
                let count = state.get_i64(&path).unwrap_or_default().saturating_add(1);
                state.set_i64(&path, count)?;
            }
            Ok(state.get(&album).unwrap_or_default())
        }
        "deletePixelArtCollection" => {
            state.remove_value(&collection).map_err(internal)?;
            clear_pixel_selection(state, "setPixelArtAlbumDisplay", &id)?;
            Ok(pixel_display(state))
        }
        _ => {
            let valid = match action {
                "setPixelArtDisplay" => {
                    id == "0"
                        || state
                            .get(&album)
                            .is_some_and(|row| pixel_public(&row))
                }
                "setPixelArtAlbumDisplay" => {
                    id == "0" || state.get(&album).is_some() || state.get(&collection).is_some()
                }
                _ => id == "0" || id == "1",
            };
            if !valid {
                return Err(invalid());
            }
            write(state, &private(action), args.clone())?;
            Ok(pixel_display(state))
        }
    }
}

/// 客户端 PixelMapStatus：0 草稿、1 审核中、2 未通过、3 已通过。
pub fn pixel_status(row: &Value) -> u64 {
    row["reviewStatus"].as_u64().filter(|status| *status <= 3)
        .unwrap_or(if row["published"] == true { 3 } else { 0 })
}

pub fn pixel_public(row: &Value) -> bool {
    row["published"] == true && pixel_status(row) == 3
}

/// 更新作者存档中的画像与审核结果；分片须与二进制记录原子提交。
pub fn review_pixel_art(
    state: &mut PlayerState, uid: &str, id: u64, status: u64,
) -> Result<Value, RuleError> {
    if !matches!(status, 2 | 3) {
        return Err(invalid());
    }
    let key = id.to_string();
    let path = ["dnExt", "arkhub", "album", key.as_str()];
    let mut row = state.get(&path).filter(|row| row["published"] == true).ok_or_else(invalid)?;
    row["reviewStatus"] = json!(status);
    write(state, &path, row.clone())?;
    write(state, &["activity", "ARK_HUB", ACTIVITY_ID, "reviewedPixelArts", &key],
        json!({"uid": uid, "status": status}))?;
    if status == 2 {
        clear_pixel_selection(state, "setPixelArtDisplay", &key)?;
        clear_pixel_selection(state, "setPixelArtAlbumDisplay", &key)?;
    }
    Ok(row)
}

fn clear_pixel_selection(state: &mut PlayerState, action: &str, id: &str) -> Result<(), RuleError> {
    let path = private(action);
    let selected = state.get(&path).and_then(|row| row["id"].as_u64());
    if selected.is_some_and(|selected| selected.to_string() == id) {
        state.remove_value(&path).map_err(internal)?;
    }
    Ok(())
}

fn pixel_display(state: &mut PlayerState) -> Value {
    let selection = |state: &mut PlayerState, action: &str| {
        state
            .get(&private(action))
            .and_then(|row| row["id"].as_u64())
            .unwrap_or_default()
    };
    let stored = selection(state, "setPixelArtDisplay");
    let album = selection(state, "setPixelArtAlbumDisplay");
    let show_nickname = selection(state, "setPixelArtNicknameVisible") != 0;
    let hide_display = selection(state, "setPixelArtShowDisplay") != 0;
    let published = stored != 0
        && state
            .get(&["dnExt", "arkhub", "album", &stored.to_string()])
            .is_some_and(|row| pixel_public(&row));
    let display = if published { stored } else { 0 };
    json!({
        "displayPixelArtId": display,
        "visiblePixelArtId": if hide_display { 0 } else { display },
        "albumDisplayId": album,
        "showNickname": show_nickname,
        "hideDisplay": hide_display,
    })
}

fn update_missions(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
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
            "ArkhubCreatureCaptured" if params.str(3) == Some("2") => "pheromoneScans",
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
        let in_window = match counter {
            "activeCreatureCollected" => now >= PHASE_TWO,
            "dailySupplyDays" | "phaseTwoSupplyDays" => params
                .str(2)
                .and_then(local_timestamp)
                .zip(params.str(3).and_then(local_timestamp))
                .is_some_and(|(start, end)| (start..=end).contains(&now)),
            _ => true,
        };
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
        let mut current = if eligible {
            state.get_i64(&private(counter)).unwrap_or(0)
        } else {
            0
        };
        if counter == "pixelCollected" {
            let npc_pixels = state
                .object_keys(&private("npcPixelArts"))
                .map_or(0, |keys| keys.len());
            current = current.saturating_add(npc_pixels as i64);
        }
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
