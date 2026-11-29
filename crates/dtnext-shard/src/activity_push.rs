use dtnext_state::PlayerState;
use serde_json::Value;

use crate::ShardError;

pub(super) fn attach(
    state: &mut PlayerState,
    bytes: Vec<u8>,
    matches: impl Fn(&str) -> bool,
) -> Result<Vec<u8>, ShardError> {
    let push = dtnext_rules::system_push::take_activity(state, matches)?;
    if push.is_empty() {
        return Ok(bytes);
    }
    let mut body: Value = serde_json::from_slice(&bytes).map_err(json_error)?;
    merge(&mut body, push)?;
    serde_json::to_vec(&body).map_err(json_error)
}

pub(super) fn merge(body: &mut Value, push: Vec<Value>) -> Result<(), ShardError> {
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

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
