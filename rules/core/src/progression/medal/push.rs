use crate::ext;
use crate::prelude::*;

pub const PENDING: &[&str] = &["systemPush", "pending"];

pub fn enqueue(state: &mut PlayerState, path: &str, payload: Value) -> RuleResult {
    enqueue_messages(state, vec![message(path, payload)])
}

pub fn enqueue_messages(state: &mut PlayerState, messages: Vec<Value>) -> RuleResult {
    if messages.is_empty() {
        return Ok(());
    }
    let mut queue = ext::ext_read::<Vec<Value>>(state, PENDING)?.unwrap_or_default();
    queue.extend(messages);
    ext::ext_set(state, PENDING, Value::Array(queue))?;
    Ok(())
}

pub fn medal_finish(medals: &[String]) -> Vec<Value> {
    medals.iter().map(|id| message("medalFinish", json!({"idList":[id]}))).collect()
}

pub fn enqueue_medals(state: &mut PlayerState, medals: Vec<String>) -> RuleResult {
    enqueue_messages(state, medal_finish(&medals))
}

pub fn message(path: &str, payload: Value) -> Value {
    json!({"path":path,"payload":payload})
}
