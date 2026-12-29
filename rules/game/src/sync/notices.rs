use dtnext_rules_core::prelude::*;
pub(crate) use dtnext_rules_core::medal::push::{enqueue, enqueue_medals, enqueue_messages};
use dtnext_rules_core::medal::push::PENDING;
pub use dtnext_rules_core::medal::push::medal_finish;
use crate::ext;

pub(crate) fn settle_activity_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> RuleResult {
    let medals = crate::medal_progress::settle_ungrouped_medals(state, package, now, activity_id)?;
    enqueue_medals(state, medals)
}

/// 适用于只追加事件的操作。按追加位置取回本次消息，保留更早的异步通知。
pub struct RequestNotices(usize);

impl RequestNotices {
    pub(crate) fn take_all(state: &mut PlayerState) -> RuleResult<Vec<Value>> {
        Self(0).take(state)
    }

    pub fn capture(state: &mut PlayerState) -> Self {
        Self(state.array_len(&[ext::EXT, PENDING[0], PENDING[1]]).unwrap_or(0))
    }

    pub fn take(self, state: &mut PlayerState) -> RuleResult<Vec<Value>> {
        let mut queue = some_or!(ext::ext_read::<Vec<Value>>(state, PENDING)?, return Ok(Vec::new()));
        if queue.len() <= self.0 {
            return Ok(Vec::new());
        }
        let messages = queue.split_off(self.0);
        if queue.is_empty() {
            ext::ext_remove(state, PENDING)?;
        } else {
            ext::ext_set(state, PENDING, Value::Array(queue))?;
        }
        Ok(wire_messages(messages))
    }

    /// 后台结算只标记本场新增消息。回执和账号轮询从同一队列取走，先到者投递。
    pub(crate) fn finish_scene(
        self, state: &mut PlayerState, activity: &str, scene: &str,
        background: bool, response: &mut Value,
    ) -> RuleResult {
        if background {
            let mut queue = some_or!(ext::ext_read::<Vec<Value>>(state, PENDING)?, return Ok(()));
            if queue.len() > self.0 {
                mark_scene(&mut queue[self.0..], activity, scene);
                ext::ext_set(state, PENDING, Value::Array(queue))?;
            }
        } else {
            let messages = self.take(state)?;
            if !messages.is_empty() {
                response["pushMessage"] = Value::Array(messages);
            }
        }
        Ok(())
    }
}

const SCENE: &str = "_scene";

fn mark_scene(messages: &mut [Value], activity: &str, scene: &str) {
    for event in messages {
        event[SCENE] = json!([activity, scene]);
    }
}

pub fn enqueue_scene_rewards(
    state: &mut PlayerState, activity: &str, scene: &str, mut messages: Vec<Value>,
) -> RuleResult {
    mark_scene(&mut messages, activity, scene);
    enqueue_messages(state, messages)
}

fn wire_messages(mut messages: Vec<Value>) -> Vec<Value> {
    for message in &mut messages {
        if let Some(fields) = message.as_object_mut() {
            fields.remove(SCENE);
        }
    }
    messages
}

pub(crate) fn attach_scene(
    state: &mut PlayerState, activity: &str, scene: &str, response: &mut Value,
) -> RuleResult {
    let key = json!([activity, scene]);
    let messages = take_matching(state, |event| event[SCENE] == key)?;
    if !messages.is_empty() {
        response["pushMessage"] = Value::Array(messages);
    }
    Ok(())
}

pub fn take_status(state: &mut PlayerState) -> RuleResult<Vec<Value>> {
    take_matching(state, |event| matches!(event["path"].as_str(), Some("medalFinish" | "apSupplyAutoUse")) && event.get(SCENE).is_none())
}

fn take_matching(state: &mut PlayerState, select: impl Fn(&Value) -> bool) -> RuleResult<Vec<Value>> {
    let queue = some_or!(ext::ext_read::<Vec<Value>>(state, PENDING)?, return Ok(Vec::new()));
    let (messages, remaining): (Vec<_>, Vec<_>) = queue.into_iter().partition(select);
    if !messages.is_empty() {
        if remaining.is_empty() {
            ext::ext_remove(state, PENDING)?;
        } else {
            ext::ext_set(state, PENDING, Value::Array(remaining))?;
        }
    }
    Ok(wire_messages(messages))
}
