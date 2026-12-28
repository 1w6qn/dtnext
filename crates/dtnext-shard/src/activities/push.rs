use serde_json::{Value, json};

use crate::ShardError;

pub(crate) fn medal_finish(medals: &[String]) -> Option<Value> {
    (!medals.is_empty()).then(|| json!({"path": "medalFinish", "payload": {"idList": medals}}))
}

pub(crate) fn template_trap_unlock(domain: &str, trap_id: &str, is_first: bool) -> Value {
    json!({
        "path": "templateTrapUnlock",
        "payload": {"domainId": domain, "trapId": trap_id, "isFirst": is_first},
    })
}

pub(crate) fn merge(body: &mut Value, push: Vec<Value>) -> Result<(), ShardError> {
    if push.is_empty() {
        return Ok(());
    }
    let target = body
        .as_object_mut()
        .ok_or_else(|| ShardError::internal("活动响应不是 JSON 对象"))?
        .entry("pushMessage")
        .or_insert_with(|| Value::Array(Vec::new()));
    let messages = target
        .as_array_mut()
        .ok_or_else(|| ShardError::internal("无效的活动推送列表"))?;
    messages.extend(push);
    Ok(())
}

pub(crate) fn encode(messages: impl IntoIterator<Item = Value>) -> Result<Option<Vec<u8>>, ShardError> {
    let messages: Vec<_> = messages.into_iter().collect();
    if messages.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_vec(&messages)?))
}

pub(crate) fn equipment_mission(missions: &[dtnext_rules::EquipMissionAdvance]) -> Option<Value> {
    let ids: Vec<_> = missions.iter()
        .filter(|mission| mission.value >= mission.target)
        .map(|mission| mission.mission_id.as_str())
        .collect();
    (!ids.is_empty()).then(|| json!({"path": "equipmentMission", "payload": {"idList": ids}}))
}

pub(crate) fn activity_unlock(path: &str, activity_id: Option<&str>) -> Option<Value> {
    activity_id.map(|id| json!({"path": path, "payload": {"actId": id}}))
}

pub(crate) fn append_stage_unlocks(
    messages: &mut Vec<Value>,
    carving: Option<&str>,
    newspaper: &dtnext_rules::act55side::Unlocks,
    volcano: Vec<Value>,
    firework: &dtnext_rules::act38side::Unlocks,
    informant: Option<&str>,
) {
    messages.extend(activity_unlock("act35sideUnlockCarving", carving));
    messages.extend(newspaper.messages());
    messages.extend(volcano);
    messages.extend(firework.messages());
    messages.extend(activity_unlock("act44sideOuterOpen", informant));
}
