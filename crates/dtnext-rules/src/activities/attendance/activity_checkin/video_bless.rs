use super::*;

pub(super) fn refresh_video(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<(), RuleError> {
    let (start, _) = activity_window(package, id, now)?;
    let config = require_dyn_act_config(package, id)?;
    let count = required_field(&config, "checkInList")?
        .as_object()
        .ok_or_else(|| RuleError::internal("视频签到档位无效"))?
        .len();
    let mut activity = activity_state(state, "CHECKIN_VIDEO", id)?;
    advance_history(
        &mut activity,
        now,
        count,
        start,
        active_end(package, id).unwrap_or(now),
    )?;
    write_activity(state, "CHECKIN_VIDEO", id, activity)
}

pub(super) fn video_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    index: i64,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, "CHECKIN_VIDEO")?;
    refresh_video(state, package, now, id)?;
    let mut activity = activity_state(state, "CHECKIN_VIDEO", id)?;
    let mark = activity
        .get_mut("history")
        .and_then(Value::as_array_mut)
        .and_then(|history| history.get_mut(index as usize))
        .ok_or_else(|| RuleError::bad_request("该视频签到档位尚未开放"))?;
    let mut items = Vec::new();
    if mark.as_i64() != Some(0) {
        let config = require_dyn_act_config(package, id)?;
        let row = required_field(required_field(&config, "checkInList")?, &index.to_string())?;
        let rewards = json_rewards(package, required_field(row, "itemList")?)?;
        items = grant_activity_rewards(
            state,
            package,
            now,
            id,
            &rewards,
            config.get("apSupplyOutOfDateDict"),
        )?;
        *mark = Value::from(0);
        write_activity(state, "CHECKIN_VIDEO", id, activity)?;
    }
    let mut fields = response_field("items", &items);
    fields.insert("index".into(), Value::from(index));
    Ok(fields)
}

fn festival_list(config: &Value) -> Result<&Vec<Value>, RuleError> {
    required_field(config, "festivalInfoList")?
        .as_array()
        .ok_or_else(|| RuleError::internal("新春祝辞档位配置无效"))
}

pub(super) fn refresh_bless(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
) -> Result<(), RuleError> {
    let (start, _) = activity_window(package, id, now)?;
    let config = require_dyn_act_config(package, id)?;
    let count = required_field(&config, "checkInInfos")?
        .as_object()
        .ok_or_else(|| RuleError::internal("新春签到档位无效"))?
        .len();
    let mut activity = activity_state(state, "BLESS_ONLY", id)?;
    let end = active_end(package, id).unwrap_or(now);
    let last = activity.get("lastTs").and_then(Value::as_i64).unwrap_or(0);
    let days = advance_history(&mut activity, now, count, start, end)?;
    let today = now <= end
        && game_day_key(now) == game_day_key(activity["lastTs"].as_i64().unwrap_or(last));
    let festivals = festival_list(&config)?;
    let history = activity
        .entry("festivalHistory")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| RuleError::internal("新春祝辞历史无效"))?;
    for (index, festival) in festivals.iter().enumerate() {
        if index == history.len() {
            history.push(serde_json::json!({"state": 2, "charId": null}));
        }
        if history[index]["state"].as_i64() != Some(2) {
            continue;
        }
        let absolute = festival["absoluteTime"]
            .as_i64()
            .ok_or_else(|| RuleError::internal("新春祝辞日期缺失"))?;
        let relative = festival["relativeDate"]
            .as_u64()
            .ok_or_else(|| RuleError::internal("新春祝辞累计登录门槛缺失"))?;
        if today && (game_day_key(now) == game_day_key(absolute) || days as u64 >= relative) {
            history[index]["state"] = Value::from(1);
        }
    }
    write_activity(state, "BLESS_ONLY", id, activity)
}

pub(super) fn bless_claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    index: Option<i64>,
    is_festival: Option<i64>,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, "BLESS_ONLY")?;
    let index = checkin_index(index)? as usize;
    let flag = is_festival
        .filter(|flag| matches!(flag, 0 | 1))
        .ok_or_else(|| RuleError::bad_request("isFestival 必须为 0 或 1"))?;
    refresh_bless(state, package, now, id)?;
    let config = require_dyn_act_config(package, id)?;
    let mut activity = activity_state(state, "BLESS_ONLY", id)?;
    let reward_row = if flag == 0 {
        let marker = activity
            .get_mut("history")
            .and_then(Value::as_array_mut)
            .and_then(|history| history.get_mut(index))
            .ok_or_else(|| RuleError::bad_request("该新春签到档位尚未开放"))?;
        match marker.as_i64() {
            Some(0) => return Ok(response_field("items", &[])),
            Some(1) => *marker = Value::from(0),
            _ => return Err(RuleError::bad_request("该新春签到档位尚未开放")),
        }
        required_field(required_field(&config, "checkInInfos")?, &index.to_string())?
    } else {
        let row = festival_list(&config)?
            .get(index)
            .ok_or_else(|| RuleError::bad_request("新春祝辞档位不存在"))?;
        let slot = &mut activity
            .get_mut("festivalHistory")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| RuleError::internal("新春祝辞历史无效"))?[index];
        match slot["state"].as_i64() {
            Some(0) => return Ok(response_field("items", &[])),
            Some(1) => {}
            _ => return Err(RuleError::bad_request("该新春祝辞尚未开放")),
        }
        let chars = required_field(row, "charList")?
            .as_array()
            .filter(|chars| !chars.is_empty())
            .ok_or_else(|| RuleError::internal("新春祝辞缺少干员候选"))?;
        let roll = crate::random::splitmix64(activity_seed(state, id, index as u64));
        let character = chars[(roll % chars.len() as u64) as usize]
            .as_str()
            .ok_or_else(|| RuleError::internal("新春祝辞干员候选无效"))?;
        *slot = serde_json::json!({"state": 0, "charId": character});
        row
    };
    let rewards = json_rewards(package, required_field(reward_row, "itemList")?)?;
    let items = grant_activity_rewards(
        state,
        package,
        now,
        id,
        &rewards,
        config.get("apSupplyOutOfDateDict"),
    )?;
    write_activity(state, "BLESS_ONLY", id, activity)?;
    Ok(response_field("items", &items))
}

pub(super) fn change_festival_char(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    index: Option<i64>,
    new_char: Option<&str>,
) -> Result<Map<String, Value>, RuleError> {
    require_type(package, id, "BLESS_ONLY")?;
    activity_window(package, id, now)?;
    let index = checkin_index(index)? as usize;
    let new_char = require_string(new_char, "newChar")?;
    let config = require_dyn_act_config(package, id)?;
    let row = festival_list(&config)?
        .get(index)
        .ok_or_else(|| RuleError::bad_request("新春祝辞档位不存在"))?;
    if !row["charList"]
        .as_array()
        .is_some_and(|chars| chars.iter().any(|id| id.as_str() == Some(new_char)))
    {
        return Err(RuleError::bad_request("该干员不属于此新春祝辞档位"));
    }
    let mut activity = activity_state(state, "BLESS_ONLY", id)?;
    let slot = activity
        .get_mut("festivalHistory")
        .and_then(Value::as_array_mut)
        .and_then(|history| history.get_mut(index))
        .filter(|slot| slot["state"].as_i64() == Some(0))
        .ok_or_else(|| RuleError::bad_request("请先领取该新春祝辞"))?;
    slot["charId"] = Value::from(new_char);
    write_activity(state, "BLESS_ONLY", id, activity)?;
    Ok(Map::new())
}
