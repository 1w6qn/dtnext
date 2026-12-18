use dtnext_state::PlayerState;
use serde_json::{json, Value};
use crate::{RuleError, ext};

pub const PENDING: &[&str] = &["systemPush", "pending"];

pub fn enqueue(
    state: &mut PlayerState,
    path: &str,
    payload: Value,
) -> Result<(), RuleError> {
    enqueue_messages(state, vec![message(path, payload)])
}

pub fn enqueue_messages(state: &mut PlayerState, messages: Vec<Value>) -> Result<(), RuleError> {
    if messages.is_empty() {
        return Ok(());
    }
    let mut queue = ext::ext_read::<Vec<Value>>(state, PENDING)?.unwrap_or_default();
    queue.extend(messages);
    ext::ext_set(state, PENDING, Value::Array(queue))?;
    Ok(())
}

pub fn enqueue_medals(state: &mut PlayerState, medals: Vec<String>) -> Result<(), RuleError> {
    if medals.is_empty() {
        return Ok(());
    }
    enqueue(state, "medalFinish", json!({"idList":medals}))
}

pub fn message(path: &str, payload: Value) -> Value {
    json!({"path":path,"payload":payload})
}
