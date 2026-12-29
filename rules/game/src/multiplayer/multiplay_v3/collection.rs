use dtnext_rules_core::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use rand::{SeedableRng, rngs::StdRng, seq::SliceRandom};
use crate::{
    RuleError,
    ext::{ext_get, ext_set},
    grant::grant_rewards_with_chars,
};

use super::super::{
    multiplay_battle::{MULTI_RECEIPT, recent_partner},
    multiplay_squad,
};
use super::{EXT, FAMILY, Season, list, number, progression, string};

pub(super) fn set_squads(
    state: &mut PlayerState,
    package: &Package,
    season: &Season,
    args: &Value,
) -> RuleResult<Value> {
    let mode = string(args, "modeType")?;
    RuleError::reject_if(!season.data["MapModeDataDict"][mode].is_object(), "无效的促融共竞编队类型")?;
    let prefer = list(args, "prefer")?;
    let backup = list(args, "backup")?;
    let constants = &season.data["ConstData"];
    RuleError::reject_if(
        prefer.len() as i64 > number(constants, "SquadMaxNum")
            || backup.len() as i64 > number(constants, "MaxUnlockNum"),
        "促融共竞编队人数超出上限",
    )?;
    let id = season.id.as_str();
    let old = state.get(&["activity", FAMILY, id, "troop", "squads", mode]).unwrap_or_default();
    let previous: BTreeMap<_, _> = multiplay_squad::slots(&old)
        .filter_map(|entry| Some((entry["charInstId"].as_i64()?, entry)))
        .collect();
    let mut seen = BTreeSet::new();
    for (key, slots) in [("prefer", prefer), ("backup", backup)] {
        let mut encoded = Vec::with_capacity(slots.len());
        for slot in slots {
            let member = multiplay_squad::select(state, package, slot)?;
            let instance = member.instance;
            RuleError::reject_if(!seen.insert(instance), "促融共竞编队包含重复干员")?;
            let saved = previous.get(&instance);
            let mut selected = member.value;
            selected["innerInstId"] = json!(saved
                .and_then(|entry| entry["innerInstId"].as_i64())
                .filter(|&inner| inner > 0)
                .unwrap_or(instance));
            selected["tmpl"] = if slot["tmpl"].is_null() {
                saved.map_or_else(|| json!({}), |entry| entry["tmpl"].clone())
            } else {
                slot["tmpl"].clone()
            };
            encoded.push(selected);
        }
        state.set_value(
            &["activity", FAMILY, id, "troop", "squads", mode, key],
            Value::Array(encoded),
        )?;
    }
    Ok(json!({}))
}

pub(super) fn set_buff(state: &mut PlayerState, season: &Season, args: &Value) -> RuleResult<Value> {
    let mode = string(args, "modeType")?;
    let buff = string(args, "buffId")?;
    let unlocked = state
        .get(&season.buff_path("unlock"))
        .unwrap_or_default();
    RuleError::reject_if(
        !season.data["MapModeDataDict"][mode].is_object() || !unlocked.array_items().any(|id| id == buff),
        "促融共竞编队效果未解锁",
    )?;
    state.set_value(
        &[
            "activity", FAMILY, &season.id, "troop", "squads", mode, "buffId",
        ],
        json!(buff),
    )?;
    Ok(json!({}))
}

pub(super) fn unlock_buff(state: &mut PlayerState, season: &Season, args: &Value) -> RuleResult<Value> {
    let buff = string(args, "buffId")?;
    RuleError::reject_if(
        !season.data["SquadEffectList"].array_items()
            .any(|entry| entry["Id"] == buff),
        "未知的促融共竞编队效果",
    )?;
    let unlock = season.buff_path("unlock");
    let coin = season.buff_path("coin");
    let mut ids = state
        .get(&unlock)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    if !ids.iter().any(|id| id == buff) {
        let balance = state.get_i64_or_zero(&coin);
        RuleError::reject_if(balance <= 0, "促融共竞编队效果解锁次数不足")?;
        ids.push(json!(buff));
        state.set_value(&unlock, json!(ids))?;
        state.set_i64(&coin, balance - 1)?;
    }
    Ok(json!({}))
}

pub(super) fn change_title(
    state: &mut PlayerState,
    season: &Season,
    args: &Value,
) -> RuleResult<Value> {
    let selected = list(args, "select")?;
    let unlocked = state.get(&season.collection_path("title", "unlock")).unwrap_or_default();
    let mut placement = BTreeSet::new();
    for entry in selected {
        let id = entry.as_str().filter(|id| !id.is_empty()).or_bad_request("无效的促融共竞称号")?;
        let suffix = season.data["TitleDataDict"][id]["IsBack"]
            .as_bool()
            .unwrap_or(false);
        if !season.data["TitleDataDict"][id].is_object()
            || !placement.insert(suffix)
            || !unlocked.array_items()
                .any(|value| value == entry)
        {
            return Err(RuleError::bad_request("促融共竞称号未解锁或位置重复"));
        }
    }
    state.set_value(&season.collection_path("title", "select"), json!(selected))?;
    Ok(json!({}))
}

fn week_album<'a>(
    state: &mut PlayerState,
    season: &'a Season,
    week: &str,
    now: i64,
) -> RuleResult<(&'a Value, Value)> {
    let reward = &season.data["PhotoWeeklyRewardDataDict"][week];
    let unlock = reward["UnlockTime"].as_i64().or_bad_request("促融共竞影集档期无效")?;
    RuleError::reject_if(now < unlock, "促融共竞影集档期未开放")?;
    let albums = state.get(&season.collection_path("photo", "album")).or_internal("缺少促融共竞影集记录")?;
    Ok((reward, albums))
}

fn used_photo(albums: &Value, template: &str, photo: &str) -> bool {
    albums.object_values().any(|entry| entry["commit"] == true && entry["slot"][template] == photo)
}

fn available_photo(
    state: &mut PlayerState, id: &str, albums: &Value, template: &str, photo: &str,
) -> bool {
    !photo.is_empty() && !used_photo(albums, template, photo)
        && state.contains(&["activity", FAMILY, id, "collection", "photo", "template", template, photo])
}

fn set_slot(state: &mut PlayerState, id: &str, week: &str, template: &str, photo: &str) -> RuleResult {
    state.set_value(
        &["activity", FAMILY, id, "collection", "photo", "album", week, "slot", template],
        json!(photo),
    )?;
    Ok(())
}

fn clear_drafts(
    state: &mut PlayerState, id: &str, albums: &Value,
    template: &str, photo: &str, keep: Option<&str>,
) -> RuleResult {
    for (week, entry) in albums.object_entries() {
        if Some(week.as_str()) != keep && entry["commit"] != true && entry["slot"][template] == photo {
            set_slot(state, id, week, template, "")?;
        }
    }
    Ok(())
}

pub(super) fn change_photo(
    state: &mut PlayerState,
    season: &Season,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let week = string(args, "weekRewardId")?;
    let template = string(args, "templateId")?;
    let photo = args["photoInstId"].as_str().or_bad_request("无效的促融共竞照片编号")?;
    let (_, albums) = week_album(state, season, week, now)?;
    let id = season.id.as_str();
    RuleError::reject_if(!season.data["PhotoTypeDataDict"][template].is_object()
        || albums[week]["commit"] == true, "影集或照片样式不可修改")?;
    RuleError::reject_if(!photo.is_empty() && !available_photo(state, id, &albums, template, photo),
        "照片不存在或已归档")?;
    set_slot(state, id, week, template, photo)?;
    Ok(json!({}))
}

pub(super) fn commit_album(
    state: &mut PlayerState,
    package: &Package,
    season: &Season,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let week = string(args, "weekRewardId")?;
    let (reward, albums) = week_album(state, season, week, now)?;
    let id = season.id.as_str();
    let receipt = [EXT, id, "albumReceipts", week];
    if albums[week]["commit"] == true {
        let items = ext_get(state, &receipt).unwrap_or_else(|| json!([]));
        return Ok(json!({"items":items}));
    }
    let templates = season.data["PhotoTypeDataDict"]
        .as_object().filter(|rows| !rows.is_empty()).or_internal("缺少促融共竞照片样式")?;
    let mut selected = Vec::with_capacity(templates.len());
    for template in templates.keys() {
        let photo = albums[week]["slot"][template]
            .as_str()
            .filter(|photo| available_photo(state, id, &albums, template, photo))
            .or_bad_request("影集需要每种样式各一张未归档照片")?;
        selected.push((template, photo));
    }
    let rewards = progression::rewards(&reward["Rewards"])?;
    let items = grant_rewards_with_chars(state, package, now, &rewards)?.items;
    for (template, photo) in selected {
        clear_drafts(state, id, &albums, template, photo, Some(week))?;
    }
    state.set_value(&["activity", FAMILY, id, "collection", "photo", "album", week, "commit"], json!(true))?;
    ext_set(state, &receipt, json!(items))?;
    let medals = progression::medals(state, package, season, now)?;
    crate::system_push::enqueue_medals(state, medals)?;
    Ok(json!({"items":items}))
}

pub(super) fn report(
    state: &mut PlayerState,
    season: &Season,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let id = season.id.as_str();
    let (scene, partner) = recent_partner(state, &[EXT, id, MULTI_RECEIPT], args)?;
    let reasons = list(args, "reasons")?;
    let allowed = season.data["ReportDataList"].array_items();
    let valid: BTreeSet<_> = reasons.iter().filter_map(Value::as_str).collect();
    let max = number(&season.data["ConstData"], "ReportMaxNum");
    if reasons.is_empty()
        || reasons.len() as i64 > max
        || valid.len() != reasons.len()
        || valid
            .iter()
            .any(|id| !allowed.clone().any(|reason| reason["Id"] == *id))
    {
        return Err(RuleError::bad_request("无效的促融共竞举报原因"));
    }
    if ext_get(state, &[EXT, id, "reports", &scene]).is_none() {
        ext_set(
            state,
            &[EXT, id, "reports", &scene],
            json!({"partnerUid":partner,"reasons":reasons,"ts":now}),
        )?;
    }
    Ok(json!({}))
}

pub(super) fn send_like(
    state: &mut PlayerState,
    uid: &str,
    season: &Season,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let id = season.id.as_str();
    let recorded = args["sceneId"].as_str().and_then(|scene| {
        state.get_str(&["dnExt", EXT, id, "sentLikes", scene])
            .map(|partner| (scene.to_owned(), partner))
    });
    let (scene, partner) = match recorded {
        Some(recorded) => recorded,
        None => recent_partner(state, &[EXT, id, MULTI_RECEIPT], args)?,
    };
    RuleError::reject_if(partner == uid, "不能为自己点赞")?;
    let path = [EXT, id, "sentLikes", &scene];
    if ext_get(state, &path).is_none() {
        ext_set(state, &path, json!(partner))?;
        progression::add_stat(state, id, "likesSent", 0, 1)?;
    }
    let event = format!("{}:{}", super::LIKE_EVENT, json!([id, scene, uid, partner]));
    if ext_get(state, &["socialOutbox", &event]).is_none() {
        crate::account::social_events::queue(state, &event, &partner, super::LIKE_EVENT, now,
            json!({"activityId":id,"sceneId":scene,"sourceUid":uid,"partnerUid":partner}),
        )?;
    }
    Ok(json!({}))
}

pub(super) fn receive_like(state: &mut PlayerState, season: &Season, args: &Value) -> RuleResult {
    let id = season.id.as_str();
    let scene = string(args, "sceneId")?;
    let source = string(args, "sourceUid")?;
    let path = [EXT, id, "receivedLikes", scene];
    if let Some(received) = ext_get(state, &path) {
        return if received.as_str() == Some(source) {
            Ok(())
        } else {
            Err(RuleError::internal("促融共竞点赞场景的发送方不一致"))
        };
    }
    let count_path = season.collection_path("info", "likeCnt");
    let previous = state.get_i64_or_zero(&count_path);
    progression::add_stat(state, id, "likesReceived", previous, 1)?;
    state.set_i64(&count_path, previous.saturating_add(1))?;
    ext_set(state, &path, json!(source))?;
    Ok(())
}

pub(super) fn record_photo(
    state: &mut PlayerState,
    uid: &str,
    season: &Season,
    now: i64,
    scene: &str,
    stage: &str,
    partner: &str,
    players: &Value,
) -> RuleResult<Option<String>> {
    if players["mine"]["uid"] != uid || players["mate"]["uid"] != partner {
        return Ok(None);
    }
    let templates = some_or!(season.data["PhotoTypeDataDict"].as_object(), return Ok(None));
    let mut ids: Vec<_> = templates.keys().collect();
    ids.sort_unstable();
    let seed = crate::random::fnv1a(&[scene.as_bytes()]);
    let mut random = StdRng::seed_from_u64(seed);
    let template = some_or!(ids.choose(&mut random).map(|id| id.as_str()), return Ok(None));
    let mut slots: Vec<_> =
        (0..templates[template]["Slots"].as_array().map_or(0, Vec::len)).collect();
    if slots.len() < 4 {
        return Ok(None);
    }
    slots.shuffle(&mut random);
    let mut chars = Vec::with_capacity(4);
    // 两端以同一场景和 UID 顺序抽样，照片里呈现相同的干员和位置。
    let rosters = if uid < partner {
        ["mineChars", "mateChars"]
    } else {
        ["mateChars", "mineChars"]
    };
    for roster in rosters {
        let mut options: Vec<_> = players[roster].array_items()
            .filter(|character| ["charId", "skinId"].into_iter()
                .all(|key| !character[key].str_or_empty().is_empty()))
            .collect();
        options
            .sort_unstable_by(|left, right| left["charId"].as_str().cmp(&right["charId"].as_str()));
        options.dedup_by(|left, right| left["charId"] == right["charId"]);
        if options.len() < 2 {
            return Ok(None);
        }
        for character in options.choose_multiple(&mut random, 2) {
            chars.push(json!({"charId":character["charId"],"currentTmpl":character["currentTmpl"].as_str().unwrap_or_default(),
                "skinId":character["skinId"],"slotIdx":slots[chars.len()],"frame":0,"flip":false}));
        }
    }
    let cap = number(&season.data["ConstData"], "MaxPhotoPerType");
    if cap <= 0 {
        return Ok(None);
    }
    let id = season.id.as_str();
    let path = ["activity", FAMILY, id, "collection", "photo", "template", template];
    let Some(Value::Object(mut stored)) = state.get(&path) else {
        return Err(RuleError::internal("促融共竞照片记录无效"));
    };
    if stored.contains_key(scene) {
        return Ok(Some(scene.to_owned()));
    }
    if stored.len() as i64 >= cap {
        let albums = state.get(&season.collection_path("photo", "album")).or_internal("缺少促融共竞影集记录")?;
        let needed = stored.len() + 1 - cap as usize;
        let mut candidates: Vec<_> = stored
            .iter()
            .filter(|(id, _)| !used_photo(&albums, template, id))
            .map(|(id, row)| (number(row, "ts"), id.clone()))
            .collect();
        if candidates.len() < needed {
            return Ok(None);
        }
        candidates.sort_unstable();
        for (_, oldest) in candidates.into_iter().take(needed) {
            clear_drafts(state, id, &albums, template, &oldest, None)?;
            stored.remove(&oldest);
        }
    }
    let mine = &players["mine"];
    let mate = &players["mate"];
    let record = json!({"players":{"mine":{"title":mine["title"]},"mate":{
        "uid":partner,"sameChannel":true,"title":mate["title"],"nickName":mate["nickName"],"avatar":mate["avatar"],
        "secretary":mate["secretary"],"secretarySkinId":mate["secretarySkinId"],"secretarySkinSp":mate["secretarySkinSp"],
        "level":mate["level"],"nameCardSkinId":mate["skin"]["selected"].as_str().unwrap_or_default(),"nameCardSkinTmpl":0}},
        "chars":chars,"stageId":stage,"ts":now});
    let photo_total = crate::team_quest::progress::photo_count(state, id);
    progression::add_stat(state, id, "photos", photo_total, 1)?;
    stored.insert(scene.to_owned(), record);
    state.set_value(&path, Value::Object(stored))?;
    Ok(Some(scene.to_owned()))
}
