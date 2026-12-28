use super::*;
use dtnext_rules_core::activity::main_entry_cleared;

const PRIVATE_ROOM_COOLDOWN: i64 = 5 * 60;

pub(super) fn check_entry(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    reward_period: bool,
) -> RuleResult {
    RuleError::reject_if(!main_entry_cleared(state), "奇象巡展需要通关主线 1-10")?;
    let package = package.or_internal("奇象巡展活动日历未加载")?;
    let event = package
        .activity_info(ACTIVITY_ID)
        .or_bad_request("奇象巡展未开放")?;
    let start = event.i64("StartTime").or_internal("奇象巡展开始时间缺失")?;
    let end = event.i64("EndTime").or_internal("奇象巡展结束时间缺失")?;
    let deadline = if reward_period {
        event.require_i64("RewardEndTime")?.max(end)
    } else {
        end
    };
    RuleError::reject_if(now < start || now > deadline, "奇象巡展未开放")?;
    Ok(())
}

fn scene_spawn(package: &Package, map: i64) -> Option<[f32; 3]> {
    let scenes = package
        .record("arkvent_table", "ArkventDataMap", ACTIVITY_ID)?
        .list("SceneDataMap")?;
    let position = scenes
        .find_by_i64("Key", map)?
        .table("Value")?
        .table("SpawnPos")?;
    Some([position.f32("X")?, position.f32("Y")?, position.f32("Z")?])
}

pub(super) fn reserve(state: &mut PlayerState, now: i64) -> RuleResult<Value> {
    if state
        .get_i64(&hub("protectTs"))
        .is_some_and(|until| now <= until)
    {
        return Ok(json!({"reserved": false}));
    }
    // 客户端在 protectTs < 当前秒时才允许再次建房，记录冷却的最后一秒。
    state.set_i64(&hub("protectTs"), now + PRIVATE_ROOM_COOLDOWN - 1)?;
    state.set_i64(&["dnExt", "arkhub", "guideFlags", "arkhub_login"], 1)?;
    Ok(json!({"reserved": true}))
}

pub(super) fn profile(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    args: &Value,
) -> RuleResult<Value> {
    let channel_limit = package
        .and_then(configuration)
        .and_then(|activity| activity.table("ConstData"))
        .and_then(|constants| constants.i64("MaxChannelPlayerLimit"))
        .filter(|&limit| limit > 0)
        .or_internal("奇象巡展缺少有效会场人数上限")?;
    Ok(json!({
        "channelLimit": channel_limit,
        "updateGuideOpen": now >= PHASE_TWO,
        "nickname": state.get(&["status", "nickName"]).unwrap_or(json!("")),
        "nickNumber": state.get(&["status", "nickNumber"]).unwrap_or(json!("")),
        "level": state.get_i64(&["status", "level"]).unwrap_or(1),
        "sceneSpawn": args["mapId"].as_i64().and_then(|map| scene_spawn(package?, map)),
        "hub": state.get(HUB),
        "local": state.get(PRIVATE),
        "pixelDisplay": pixel::display(state),
        "dex": dex::execute(state, package, now, "profileDex", args)?,
    }))
}

pub(super) fn set_secretary(
    state: &mut PlayerState,
    package: Option<&Package>,
    args: &Value,
) -> RuleResult<Value> {
    let secretary = text(args, "secretary")?;
    let skin = text(args, "secretarySkinId")?;
    let special = args["secretarySkinSp"].as_bool().ok_or_else(invalid)?;
    let package = package.or_internal("内容包未加载，无法校验参展形象")?;
    dtnext_rules_core::character::require_skin_inventory(state)?;
    dtnext_rules_core::character::resolve_owned_skin(state, package, skin, None, Some(secretary))?;
    write(state, &hub("secretary"), json!(secretary))?;
    write(state, &hub("secretarySkinId"), json!(skin))?;
    write(state, &hub("secretarySkinSp"), json!(special))?;
    Ok(json!({"result": 0}))
}

pub(super) fn set_squad(
    state: &mut PlayerState,
    package: Option<&Package>,
    args: &Value,
) -> RuleResult<Value> {
    let content = dex::Content::load(package)?;
    let max_slots = content.limit("OperatorTeamSize")?;
    let squad_count = content.limit("TotalSquadCnt")?;
    let index = args["index"]
        .as_u64()
        .filter(|n| *n < squad_count as u64)
        .ok_or_else(invalid)? as usize;
    let slots = dtnext_rules_core::squad::parse_slots(&args["slots"])?;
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
                .map(dtnext_rules_core::squad::slot_json)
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
    Ok(json!({}))
}

pub(super) fn report(state: &mut PlayerState, now: i64, args: &Value) -> RuleResult<Value> {
    let target = text(args, "uid")?;
    let reasons = args["reasons"]
        .as_array()
        .filter(|values| !values.is_empty())
        .ok_or_else(invalid)?;
    if target.is_empty() || reasons.iter().any(|reason| reason == "") {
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
    Ok(json!({}))
}

pub(super) fn advance_guide(state: &mut PlayerState, args: &Value) -> RuleResult<Value> {
    let flag = text(args, "flag")?;
    let status = args["status"]
        .as_i64()
        .filter(|status| (1..=2).contains(status))
        .ok_or_else(invalid)?;
    let path = ["dnExt", "arkhub", "guideFlags", flag];
    if state.get_i64_or_zero(&path) < status {
        write(state, &path, json!(status))?;
    }
    Ok(json!({}))
}

pub(super) fn update_settings(state: &mut PlayerState, args: &Value) -> RuleResult<Value> {
    let updates = args.as_object().ok_or_else(invalid)?;
    let mut saved = state
        .get(&private("settings"))
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    saved.extend(updates.clone());
    write(state, &private("settings"), Value::Object(saved))?;
    Ok(json!({}))
}
