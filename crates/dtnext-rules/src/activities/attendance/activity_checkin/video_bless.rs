use dtnext_rules_core::prelude::*;
use super::*;

fn daily<'a>(
    state: &mut PlayerState,
    event: Event<'a>,
    family: &'static str,
    slots: &str,
    invalid_slots: &str,
) -> RuleResult<(PreparedCheckin<'a, Value>, i64, usize)> {
    let Event { package, now, id } = event;
    let (_, end) = checkin_window(package, id, now)?;
    let config = require_dyn_act_config(package, id)?;
    let count = required_field(&config, slots)?.as_object().or_internal(invalid_slots)?.len();
    let mut activity = activity_state(state, family, id)?;
    let days = advance_history(&mut activity, now, count, end)?;
    Ok((PreparedCheckin { id, family, config, activity }, end, days))
}

pub(super) fn video<'a>(state: &mut PlayerState, event: Event<'a>) -> RuleResult<PreparedCheckin<'a, Value>> {
    let (checkin, _, _) = daily(state, event, "CHECKIN_VIDEO", "checkInList", "视频签到档位无效")?;
    Ok(checkin)
}

pub(super) fn video_claim(
    state: &mut PlayerState,
    event: Event<'_>,
    index: i64,
) -> RuleResult<Map<String, Value>> {
    require_type(event.package, event.id, "CHECKIN_VIDEO")?;
    let mut checkin = video(state, event)?;
    let config = &checkin.config;
    let mark = checkin.activity
        .get_mut("history")
        .and_then(Value::as_array_mut)
        .and_then(|history| history.get_mut(index as usize)).or_bad_request("该视频签到档位尚未开放")?;
    let mut items = Vec::new();
    if mark.as_i64() != Some(0) {
        let row = required_field(required_field(config, "checkInList")?, &index.to_string())?;
        let rewards = json_rewards(event.package, required_field(row, "itemList")?)?;
        items = event.grant(state, &rewards, config.get("apSupplyOutOfDateDict"))?;
        *mark = Value::from(0);
    }
    checkin.save(state)?;
    let mut fields = response_field("items", &items);
    fields.insert("index".into(), Value::from(index));
    Ok(fields)
}

fn festival_list(config: &Value) -> RuleResult<&Vec<Value>> {
    required_field(config, "festivalInfoList")?.as_array().or_internal("新春祝辞档位配置无效")
}

pub(super) fn bless<'a>(state: &mut PlayerState, event: Event<'a>) -> RuleResult<PreparedCheckin<'a, Value>> {
    let (mut checkin, end, days) = daily(state, event, "BLESS_ONLY", "checkInInfos", "新春签到档位无效")?;
    let now = event.now;
    let festivals = festival_list(&checkin.config)?;
    let history = checkin.activity
        .entry("festivalHistory")
        .or_insert_with(|| Value::Array(Vec::new())).as_array_mut().or_internal("新春祝辞历史无效")?;
    for (index, festival) in festivals.iter().enumerate() {
        if index == history.len() {
            history.push(serde_json::json!({"state": 2, "charId": null}));
        }
        if history[index]["state"].as_i64() != Some(2) {
            continue;
        }
        let absolute = festival["absoluteTime"].as_i64().or_internal("新春祝辞日期缺失")?;
        let relative = festival["relativeDate"].as_u64().or_internal("新春祝辞累计登录门槛缺失")?;
        if now <= end && (game_day_key(now) == game_day_key(absolute) || days as u64 >= relative) {
            history[index]["state"] = Value::from(1);
        }
    }
    Ok(checkin)
}

pub(super) fn bless_claim(
    state: &mut PlayerState,
    event: Event<'_>,
    index: Option<i64>,
    is_festival: Option<i64>,
) -> RuleResult<Map<String, Value>> {
    let Event { package, id, .. } = event;
    require_type(package, id, "BLESS_ONLY")?;
    let index = checkin_index(index)? as usize;
    let flag = is_festival.filter(|flag| matches!(flag, 0 | 1)).or_bad_request("isFestival 必须为 0 或 1")?;
    let mut checkin = bless(state, event)?;
    let config = &checkin.config;
    let activity = &mut checkin.activity;
    let reward_row = if flag == 0 {
        let marker = activity
            .get_mut("history")
            .and_then(Value::as_array_mut)
            .and_then(|history| history.get_mut(index)).or_bad_request("该新春签到档位尚未开放")?;
        match marker.as_i64() {
            Some(0) => {
                checkin.save(state)?;
                return Ok(response_field("items", &[]));
            }
            Some(1) => *marker = Value::from(0),
            _ => return Err(RuleError::bad_request("该新春签到档位尚未开放")),
        }
        required_field(required_field(config, "checkInInfos")?, &index.to_string())?
    } else {
        let row = festival_list(config)?.get(index).or_bad_request("新春祝辞档位不存在")?;
        let slot = &mut activity
            .get_mut("festivalHistory")
            .and_then(Value::as_array_mut).or_internal("新春祝辞历史无效")?[index];
        match slot["state"].as_i64() {
            Some(0) => {
                checkin.save(state)?;
                return Ok(response_field("items", &[]));
            }
            Some(1) => {}
            _ => return Err(RuleError::bad_request("该新春祝辞尚未开放")),
        }
        let chars = required_field(row, "charList")?
            .as_array().filter(|chars| !chars.is_empty()).or_internal("新春祝辞缺少干员候选")?;
        let roll = crate::random::splitmix64(activity_seed(state, id, index as u64));
        let character = chars[(roll % chars.len() as u64) as usize]
            .as_str().or_internal("新春祝辞干员候选无效")?;
        *slot = serde_json::json!({"state": 0, "charId": character});
        row
    };
    let rewards = json_rewards(package, required_field(reward_row, "itemList")?)?;
    let items = event.grant(state, &rewards, config.get("apSupplyOutOfDateDict"))?;
    checkin.save(state)?;
    Ok(response_field("items", &items))
}

pub(super) fn change_festival_char(
    state: &mut PlayerState,
    event: Event<'_>,
    index: Option<i64>,
    new_char: Option<&str>,
) -> RuleResult<Map<String, Value>> {
    let Event { package, now, id } = event;
    require_type(package, id, "BLESS_ONLY")?;
    activity_window(package, id, now)?;
    let index = checkin_index(index)? as usize;
    let new_char = require_string(new_char, "newChar")?;
    let config = require_dyn_act_config(package, id)?;
    let row = festival_list(&config)?.get(index).or_bad_request("新春祝辞档位不存在")?;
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
        .filter(|slot| slot["state"].as_i64() == Some(0)).or_bad_request("请先领取该新春祝辞")?;
    slot["charId"] = Value::from(new_char);
    write_activity(state, "BLESS_ONLY", id, activity)?;
    Ok(Map::new())
}
