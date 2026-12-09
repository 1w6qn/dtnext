use dtnext_state::PlayerState;
use serde_json::Value;

use crate::ShardError;

pub(crate) fn attach(
    state: &mut PlayerState,
    bytes: Vec<u8>,
    matches: impl Fn(&str) -> bool,
) -> Result<Vec<u8>, ShardError> {
    let push = dtnext_rules::system_push::take_activity(state, matches)?;
    if push.is_empty() {
        return Ok(bytes);
    }
    let mut body: Value = dtnext_json::from_slice(&bytes).map_err(json_error)?;
    merge(&mut body, push)?;
    serde_json::to_vec(&body).map_err(json_error)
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

pub(crate) fn append_encoded(
    push: Option<Vec<u8>>,
    added: impl IntoIterator<Item = Value>,
) -> Result<Option<Vec<u8>>, ShardError> {
    let mut added = added.into_iter().peekable();
    if added.peek().is_none() {
        return Ok(push);
    }
    let mut messages: Vec<Value> = push
        .as_deref()
        .map(dtnext_json::from_slice)
        .transpose()
        .map_err(json_error)?
        .unwrap_or_default();
    messages.extend(added);
    serde_json::to_vec(&messages).map(Some).map_err(json_error)
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
