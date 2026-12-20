use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use rand::{SeedableRng, rngs::StdRng, seq::SliceRandom};
use serde_json::{Value, json};

use crate::{
    RuleError,
    ext::{ext_get, ext_set},
    grant::grant_rewards_with_chars,
};

use super::{EXT, FAMILY, Season, battle, list, number, progression, string};

pub(crate) fn valid_slot_choice(choice: &Value, owned: &Value) -> bool {
    let valid_skill = choice.get("skillIndex").and_then(Value::as_i64).is_none_or(|index| {
        index == -1 || usize::try_from(index).ok().and_then(|index| owned["skills"].get(index))
            .is_some_and(|skill| matches!(skill["unlock"], Value::Bool(true)) || skill["unlock"] == 1)
    });
    let valid_equip = choice.get("currentEquip").and_then(Value::as_str).is_none_or(|id| {
        id.is_empty() || owned["equip"][id]["locked"] == 0 || owned["equip"][id]["locked"] == false
    });
    valid_skill && valid_equip
}

pub(super) fn set_squads(
    state: &mut PlayerState,
    package: &Package,
    season: &Season,
    args: &Value,
) -> Result<Value, RuleError> {
    let mode = string(args, "modeType")?;
    if !season.data["MapModeDataDict"][mode].is_object() {
        return Err(RuleError::bad_request("无效的促融共竞编队类型"));
    }
    let prefer = list(args, "prefer")?;
    let backup = list(args, "backup")?;
    let constants = &season.data["ConstData"];
    if prefer.len() as i64 > number(constants, "SquadMaxNum")
        || backup.len() as i64 > number(constants, "MaxUnlockNum")
    {
        return Err(RuleError::bad_request("促融共竞编队人数超出上限"));
    }
    let root = [
        "activity",
        FAMILY,
        season.id.as_str(),
        "troop",
        "squads",
        mode,
    ];
    let old = state.get(&root).unwrap_or_default();
    let mut seen = BTreeSet::new();
    for (key, slots) in [("prefer", prefer), ("backup", backup)] {
        let mut encoded = Vec::with_capacity(slots.len());
        for slot in slots {
            let instance = number(slot, "charInstId");
            let key = instance.to_string();
            let character = state
                .get(&["troop", "chars", &key])
                .filter(Value::is_object)
                .ok_or_else(|| RuleError::bad_request("促融共竞编队包含未拥有的干员"))?;
            if instance <= 0 || !seen.insert(instance) {
                return Err(RuleError::bad_request("促融共竞编队包含重复或无效干员"));
            }
            let template = slot["currentTmpl"].as_str().unwrap_or_default();
            let tmpl = if template.is_empty() {
                &character
            } else {
                let form = &character["tmpl"][template];
                if !form.is_object()
                    || !dtnext_rules_core::character::template_unlocked(state, package, template)
                {
                    return Err(RuleError::bad_request("促融共竞编队干员形态未解锁"));
                }
                form
            };
            if !valid_slot_choice(slot, tmpl) {
                return Err(RuleError::bad_request("促融共竞编队干员技能或模组未解锁"));
            }
            let patches = slot.get("tmpl").filter(|value| !value.is_null());
            if patches.is_some_and(|value| !value.is_object()) {
                return Err(RuleError::bad_request("无效的干员形态编队配置"));
            }
            if let Some(patches) = patches.and_then(Value::as_object) {
                for (id, choice) in patches {
                    let owned = &character["tmpl"][id];
                    if !choice.is_object()
                        || !owned.is_object()
                        || !dtnext_rules_core::character::template_unlocked(state, package, id)
                        || !valid_slot_choice(choice, owned)
                    {
                        return Err(RuleError::bad_request("促融共竞编队干员形态配置未解锁"));
                    }
                }
            }
            let previous = ["prefer", "backup"]
                .into_iter()
                .flat_map(|group| old[group].as_array().into_iter().flatten())
                .find(|entry| entry["charInstId"].as_i64() == Some(instance));
            let mut selected = json!({
                "charInstId":instance, "currentTmpl":template,
                "skillIndex":slot["skillIndex"].as_i64().or_else(|| tmpl["defaultSkillIndex"].as_i64()).unwrap_or(-1),
                "currentEquip":slot["currentEquip"].as_str().or_else(|| tmpl["currentEquip"].as_str()).unwrap_or_default(),
                "tmpl":patches.cloned().unwrap_or_else(|| previous.map_or_else(|| json!({}), |entry| entry["tmpl"].clone())),
                "innerInstId":instance
            });
            if let Some(inner) = previous
                .and_then(|entry| entry["innerInstId"].as_i64())
                .filter(|inner| *inner > 0)
            {
                selected["innerInstId"] = json!(inner);
            }
            encoded.push(selected);
        }
        state.set_value(
            &[root[0], root[1], root[2], root[3], root[4], root[5], key],
            json!(encoded),
        )?;
    }
    Ok(json!({}))
}

pub(super) fn set_buff(
    state: &mut PlayerState,
    season: &Season,
    args: &Value,
) -> Result<Value, RuleError> {
    let mode = string(args, "modeType")?;
    let buff = string(args, "buffId")?;
    let unlocked = state
        .get(&["activity", FAMILY, &season.id, "troop", "buff", "unlock"])
        .unwrap_or_default();
    if !season.data["MapModeDataDict"][mode].is_object()
        || !unlocked
            .as_array()
            .into_iter()
            .flatten()
            .any(|id| id == buff)
    {
        return Err(RuleError::bad_request("促融共竞编队效果未解锁"));
    }
    state.set_value(
        &[
            "activity", FAMILY, &season.id, "troop", "squads", mode, "buffId",
        ],
        json!(buff),
    )?;
    Ok(json!({}))
}

pub(super) fn unlock_buff(
    state: &mut PlayerState,
    season: &Season,
    args: &Value,
) -> Result<Value, RuleError> {
    let buff = string(args, "buffId")?;
    if !season.data["SquadEffectList"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|entry| entry["Id"] == buff)
    {
        return Err(RuleError::bad_request("未知的促融共竞编队效果"));
    }
    let root = ["activity", FAMILY, season.id.as_str(), "troop", "buff"];
    let unlock = [root[0], root[1], root[2], root[3], root[4], "unlock"];
    let coin = [root[0], root[1], root[2], root[3], root[4], "coin"];
    let mut ids = state
        .get(&unlock)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    if !ids.iter().any(|id| id == buff) {
        let balance = state.get_i64(&coin).unwrap_or(0);
        if balance <= 0 {
            return Err(RuleError::bad_request("促融共竞编队效果解锁次数不足"));
        }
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
) -> Result<Value, RuleError> {
    let root = [
        "activity",
        FAMILY,
        season.id.as_str(),
        "collection",
        "title",
    ];
    let selected = list(args, "select")?;
    let unlocked = state
        .get(&[root[0], root[1], root[2], root[3], root[4], "unlock"])
        .unwrap_or_default();
    let mut placement = BTreeSet::new();
    for entry in selected {
        let id = entry
            .as_str()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("无效的促融共竞称号"))?;
        let suffix = season.data["TitleDataDict"][id]["IsBack"]
            .as_bool()
            .unwrap_or(false);
        if !season.data["TitleDataDict"][id].is_object()
            || !placement.insert(suffix)
            || !unlocked
                .as_array()
                .into_iter()
                .flatten()
                .any(|value| value == entry)
        {
            return Err(RuleError::bad_request("促融共竞称号未解锁或位置重复"));
        }
    }
    state.set_value(
        &[root[0], root[1], root[2], root[3], root[4], "select"],
        json!(selected),
    )?;
    Ok(json!({}))
}

fn week_reward<'a>(season: &'a Season, week: &str, now: i64) -> Result<&'a Value, RuleError> {
    let reward = &season.data["PhotoWeeklyRewardDataDict"][week];
    if !reward.is_object() || now < number(reward, "UnlockTime") {
        return Err(RuleError::bad_request("促融共竞影集档期未开放"));
    }
    Ok(reward)
}

fn used_photo(albums: &Value, template: &str, photo: &str) -> bool {
    albums.as_object().into_iter().flatten().any(|(_, entry)| {
        entry["commit"].as_bool() == Some(true) && entry["slot"][template].as_str() == Some(photo)
    })
}

pub(super) fn change_photo(
    state: &mut PlayerState,
    season: &Season,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let week = string(args, "weekRewardId")?;
    let template = string(args, "templateId")?;
    let photo = args["photoInstId"]
        .as_str()
        .filter(|id| id.len() <= 128)
        .ok_or_else(|| RuleError::bad_request("无效的促融共竞照片编号"))?;
    week_reward(season, week, now)?;
    let root = [
        "activity",
        FAMILY,
        season.id.as_str(),
        "collection",
        "photo",
    ];
    let albums = state
        .get(&[root[0], root[1], root[2], root[3], root[4], "album"])
        .unwrap_or_default();
    if !season.data["PhotoTypeDataDict"][template].is_object() || albums[week]["commit"] == true {
        return Err(RuleError::bad_request("影集或照片样式不可修改"));
    }
    if !photo.is_empty()
        && (used_photo(&albums, template, photo)
            || !state.contains(&[
                root[0], root[1], root[2], root[3], root[4], "template", template, photo,
            ]))
    {
        return Err(RuleError::bad_request("照片不存在或已归档"));
    }
    state.set_value(
        &[
            root[0], root[1], root[2], root[3], root[4], "album", week, "slot", template,
        ],
        json!(photo),
    )?;
    Ok(json!({}))
}

pub(super) fn commit_album(
    state: &mut PlayerState,
    package: &Package,
    season: &Season,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let week = string(args, "weekRewardId")?;
    let reward = week_reward(season, week, now)?;
    let id = season.id.as_str();
    let albums = state
        .get(&["activity", FAMILY, id, "collection", "photo", "album"])
        .unwrap_or_default();
    if albums[week]["commit"] == true {
        let items = ext_get(state, &[EXT, id, "albumReceipts", week]).unwrap_or_else(|| json!([]));
        return Ok(json!({"items":items}));
    }
    let templates = season.data["PhotoTypeDataDict"]
        .as_object()
        .filter(|rows| !rows.is_empty())
        .ok_or_else(|| RuleError::internal("缺少促融共竞照片样式"))?;
    for template in templates.keys() {
        let photo = albums[week]["slot"][template]
            .as_str()
            .filter(|id| !id.is_empty());
        if !photo.is_some_and(|photo| {
            !used_photo(&albums, template, photo)
                && state.contains(&[
                    "activity",
                    FAMILY,
                    id,
                    "collection",
                    "photo",
                    "template",
                    template,
                    photo,
                ])
        }) {
            return Err(RuleError::bad_request("影集需要每种样式各一张未归档照片"));
        }
    }
    let rewards = progression::rewards(&reward["Rewards"])?;
    grant_rewards_with_chars(state, package, now, &rewards)?;
    state.set_value(
        &[
            "activity",
            FAMILY,
            id,
            "collection",
            "photo",
            "album",
            week,
            "commit",
        ],
        json!(true),
    )?;
    let items = progression::items(&rewards);
    ext_set(state, &[EXT, id, "albumReceipts", week], items.clone())?;
    let medals = progression::medals(state, package, season, now)?;
    crate::system_push::enqueue_medals(state, medals)?;
    Ok(json!({"items":items}))
}

pub(super) fn report(
    state: &mut PlayerState,
    season: &Season,
    now: i64,
    args: &Value,
) -> Result<Value, RuleError> {
    let id = season.id.as_str();
    let (scene, partner) = battle::recent_partner(state, id, args)?;
    let reasons = list(args, "reasons")?;
    let allowed = season.data["ReportDataList"]
        .as_array()
        .into_iter()
        .flatten();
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
) -> Result<Value, RuleError> {
    let id = season.id.as_str();
    let recorded = args["sceneId"].as_str().and_then(|scene| {
        state.get_str(&["dnExt", EXT, id, "sentLikes", scene])
            .map(|partner| (scene.to_owned(), partner))
    });
    let (scene, partner) = match recorded {
        Some(recorded) => recorded,
        None => battle::recent_partner(state, id, args)?,
    };
    if partner == uid {
        return Err(RuleError::bad_request("不能为自己点赞"));
    }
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

pub(super) fn receive_like(
    state: &mut PlayerState,
    season: &Season,
    args: &Value,
) -> Result<(), RuleError> {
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
    let count_path = ["activity", FAMILY, id, "collection", "info", "likeCnt"];
    let previous = state.get_i64(&count_path).unwrap_or(0);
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
) -> Result<Option<String>, RuleError> {
    if players["mine"]["uid"] != uid || players["mate"]["uid"] != partner {
        return Ok(None);
    }
    let Some(templates) = season.data["PhotoTypeDataDict"].as_object() else {
        return Ok(None);
    };
    let mut ids: Vec<_> = templates.keys().collect();
    ids.sort_unstable();
    let seed = scene.bytes().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    let mut random = StdRng::seed_from_u64(seed);
    let Some(template) = ids.choose(&mut random).map(|id| id.as_str()) else {
        return Ok(None);
    };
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
        let mut options: Vec<_> = players[roster]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|character| {
                character["charId"]
                    .as_str()
                    .is_some_and(|id| !id.is_empty())
                    && character["skinId"]
                        .as_str()
                        .is_some_and(|id| !id.is_empty())
            })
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
    let base = ["activity", FAMILY, id, "collection", "photo"];
    let path = [
        base[0], base[1], base[2], base[3], base[4], "template", template,
    ];
    let mut stored = state
        .get(&path)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    if stored.contains_key(scene) {
        return Ok(Some(scene.to_owned()));
    }
    let albums = state
        .get(&[base[0], base[1], base[2], base[3], base[4], "album"])
        .unwrap_or_default();
    while stored.len() as i64 >= cap {
        let Some(oldest) = stored
            .iter()
            .filter(|(id, _)| !used_photo(&albums, template, id))
            .min_by_key(|(id, row)| (number(row, "ts"), id.as_str()))
            .map(|(id, _)| id.clone())
        else {
            return Ok(None);
        };
        stored.remove(&oldest);
    }
    let mine = &players["mine"];
    let mate = &players["mate"];
    let record = json!({"players":{"mine":{"title":mine["title"]},"mate":{
        "uid":partner,"sameChannel":true,"title":mate["title"],"nickName":mate["nickName"],"avatar":mate["avatar"],
        "secretary":mate["secretary"],"secretarySkinId":mate["secretarySkinId"],"secretarySkinSp":mate["secretarySkinSp"],
        "level":mate["level"],"nameCardSkinId":mate["skin"]["selected"].as_str().unwrap_or_default(),"nameCardSkinTmpl":0}},
        "chars":chars,"stageId":stage,"ts":now});
    let photo_total = state
        .get(&[base[0], base[1], base[2], base[3], base[4], "template"])
        .and_then(|value| {
            value.as_object().map(|types| {
                types
                    .values()
                    .filter_map(Value::as_object)
                    .map(|photos| photos.len() as i64)
                    .sum()
            })
        })
        .unwrap_or(0);
    progression::add_stat(state, id, "photos", photo_total, 1)?;
    stored.insert(scene.to_owned(), record);
    state.set_value(&path, Value::Object(stored))?;
    Ok(Some(scene.to_owned()))
}
