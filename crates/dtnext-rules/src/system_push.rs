//! 候选态上的推送队列，按请求或场景取回消息。

use dtnext_data::Package;
pub(crate) use dtnext_rules_core::medal::push::{enqueue, enqueue_medals, enqueue_messages};
use dtnext_rules_core::medal::push::PENDING;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::medal_events::MedalEvents;
use crate::{ext, RuleError};

pub(crate) fn settle_activity_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    let medals = state.settle_ungrouped_medals(package, now, activity_id)?;
    enqueue_medals(state, medals)
}

/// 适用于只追加事件的操作。按追加位置取回本次消息，保留更早的异步通知。
pub struct RequestNotices(usize);

impl RequestNotices {
    pub(crate) fn take_all(state: &mut PlayerState) -> Result<Vec<Value>, RuleError> {
        Self(0).take(state)
    }

    pub fn capture(state: &mut PlayerState) -> Self {
        Self(state.array_len(&[ext::EXT, PENDING[0], PENDING[1]]).unwrap_or(0))
    }

    pub fn take(self, state: &mut PlayerState) -> Result<Vec<Value>, RuleError> {
        let Some(mut queue) = ext::ext_read::<Vec<Value>>(state, PENDING)? else {
            return Ok(Vec::new());
        };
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
    ) -> Result<(), RuleError> {
        if background {
            let Some(mut queue) = ext::ext_read::<Vec<Value>>(state, PENDING)? else {
                return Ok(());
            };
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
) -> Result<(), RuleError> {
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
) -> Result<(), RuleError> {
    let Some(queue) = ext::ext_read::<Vec<Value>>(state, PENDING)? else {
        return Ok(());
    };
    let key = json!([activity, scene]);
    let (messages, remaining): (Vec<_>, Vec<_>) =
        queue.into_iter().partition(|event| event[SCENE] == key);
    if !messages.is_empty() {
        if remaining.is_empty() {
            ext::ext_remove(state, PENDING)?;
        } else {
            ext::ext_set(state, PENDING, Value::Array(remaining))?;
        }
        response["pushMessage"] = Value::Array(wire_messages(messages));
    }
    Ok(())
}
