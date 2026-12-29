//! Ordered pending events. The wire format stays as an array of client events;
//! admission and editing the array are deliberately separate from player state.
use dtnext_rules_core::prelude::*;
use super::profile::choice as selection;

#[derive(Default)]
pub(crate) struct PendingQueue(Vec<Value>);

impl PendingQueue {
    pub(crate) fn new(events: Vec<Value>) -> Self {
        Self(events)
    }

    pub(crate) fn take(player: &mut Value) -> Self {
        match player["pending"].take() {
            Value::Array(events) => Self(events),
            _ => Self::default(),
        }
    }

    pub(crate) fn remove_at(&mut self, position: usize) -> Value {
        self.0.remove(position)
    }

    pub(crate) fn get_mut(&mut self, position: usize) -> Option<&mut Value> {
        self.0.get_mut(position)
    }

    pub(crate) fn dispatch(player: &mut Value) -> RuleResult<(Self, Value)> {
        let mut queue = Self::take(player);
        let child = queue.pop_front("EXPEDITION")?;
        queue.linked_scene(&child)?;
        Ok((queue, child))
    }

    pub(crate) fn require_front(&self, kind: &str) -> RuleResult<&Value> {
        self.front().filter(|event| event["type"] == kind)
            .ok_or_else(|| RuleError::bad_request(format!("队首没有待处理的 {kind} 事件")))
    }

    pub(crate) fn pop_front(&mut self, kind: &str) -> RuleResult<Value> {
        self.require_front(kind)?;
        Ok(self.remove_at(0))
    }

    pub(crate) fn retain(&mut self, keep: impl FnMut(&Value) -> bool) {
        self.0.retain(keep);
    }

    pub(crate) fn resume(self, player: &mut Value) {
        player["state"] = json!(if self.is_empty() { "WAIT_MOVE" } else { "PENDING" });
        self.install(player);
    }

    pub(crate) fn publish(self, player: &mut Value) {
        if player["state"] == "INIT" {
            self.install(player);
        } else {
            self.resume(player);
        }
    }

    pub(crate) fn linked_scene(&mut self, child: &Value) -> RuleResult<&mut Value> {
        let origin = child.pointer("/content/expedition/_originEventIndex").and_then(Value::as_str)
            .or_internal("派遣缺少来源事件编号")?;
        self.event_mut(origin).filter(|e| e["type"] == "SCENE").or_internal("派遣来源场景已失效")
    }

    pub(crate) fn from_player(player: &Value) -> Self {
        Self(Self::view(player).to_vec())
    }

    pub(crate) fn view(player: &Value) -> &[Value] {
        player.field_array("pending").map_or(&[], Vec::as_slice)
    }

    pub(crate) fn as_slice(&self) -> &[Value] {
        &self.0
    }

    pub(crate) fn front(&self) -> Option<&Value> {
        self.0.first()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.as_slice().is_empty()
    }

    pub(crate) fn find_kind(&self, kind: &str) -> Option<(usize, &Value)> {
        self.0.iter().enumerate().find(|(_, event)| {
            event.field_str("type") == Some(kind)
        })
    }

    pub(crate) fn position(&self, index: &str) -> Option<usize> {
        self.0.iter().position(|event| event.field_str("index") == Some(index))
    }

    pub(crate) fn event_mut(&mut self, index: &str) -> Option<&mut Value> {
        let position = self.position(index)?;
        self.0.get_mut(position)
    }

    pub(crate) fn replace(&mut self, index: &str, event: Value) -> bool {
        self.position(index).is_some_and(|position| self.replace_at(position, event))
    }

    pub(crate) fn replace_at(&mut self, position: usize, event: Value) -> bool {
        if let Some(slot) = self.0.get_mut(position) {
            *slot = event;
            true
        } else {
            false
        }
    }

    pub(crate) fn consume(&mut self, index: &str) -> Option<Value> {
        let position = self.position(index)?;
        Some(self.0.remove(position))
    }

    pub(crate) fn consume_kind(&mut self, index: &str, kind: &str) -> Option<Value> {
        let position = self.0.iter().position(|event| {
            event.field_str("index") == Some(index) && event.field_str("type") == Some(kind)
        })?;
        Some(self.0.remove(position))
    }

    /// Replace the selected event in place, without moving events inserted by a reward.
    pub(crate) fn splice(&mut self, index: &str, events: impl IntoIterator<Item = Value>) -> bool {
        if let Some(position) = self.position(index) {
            self.0.splice(position..=position, events);
            true
        } else {
            false
        }
    }

    pub(crate) fn prepend(&mut self, event: Value) {
        self.insert(0, event);
    }

    pub(crate) fn insert(&mut self, position: usize, event: Value) {
        self.0.insert(position, event);
    }

    pub(crate) fn extend(&mut self, events: impl IntoIterator<Item = Value>) {
        self.0.extend(events);
    }

    pub(crate) fn as_mut_slice(&mut self) -> &mut [Value] {
        &mut self.0
    }

    pub(crate) fn install(self, player: &mut Value) {
        player["pending"] = Value::Array(self.0);
    }
}

pub(crate) struct PendingScene<'a> {
    pub(crate) position: usize,
    pub(crate) event: &'a Value,
}

impl<'a> PendingScene<'a> {
    pub(crate) fn content(&self) -> RuleResult<&'a Value> {
        scene_content(self.event).or_bad_request("当前场景事件内容缺失")
    }
}

/// Opening support uses the same projected options under a different envelope.
pub(crate) fn scene_content(event: &Value) -> Option<&Value> {
    let content = event.get("content")?;
    if event.field_str("type") == Some("GAME_INIT_SUPPORT") {
        content.get("initSupport")?.get("scene")
    } else {
        content.get("scene")
    }
}

/// Scene-specific barriers. Only the prefix before the *first* scene is
/// relevant. The priority below is by kind, not by position in that prefix.
pub(crate) struct BarrierPolicy {
    gates: selection::SceneBarriers,
}

impl BarrierPolicy {
    pub(crate) fn for_theme(theme: &str) -> Self {
        Self { gates: selection::for_theme(theme).barriers }
    }

    pub(crate) fn first_scene<'p>(
        &self, current: &Value, player: &'p Value,
    ) -> RuleResult<PendingScene<'p>> {
        let pending = PendingQueue::view(player);
        let (position, event) = pending.iter().enumerate().find(|(_, event)| {
            matches!(event.field_str("type"), Some("SCENE" | "GAME_INIT_SUPPORT"))
        }).or_bad_request("当前没有待处理的场景选项")?;
        self.check_prefix(current, &pending[..position])?;
        RuleError::reject_if(position != 0, "请先完成场景前的交互")?;
        Ok(PendingScene { position, event })
    }

    fn check_prefix(&self, current: &Value, before: &[Value]) -> RuleResult<()> {
        if before.iter().any(|event| self.gates.is_stash_prompt(current, event)) {
            return Err(RuleError::bad_request("请先处理当前招募券"));
        }
        if self.gates.expedition && before.iter().any(|event| event["type"] == "EXPEDITION") {
            return Err(RuleError::bad_request("请先处理先行一步"));
        }
        if let Some(exchange) = self.gates.exchange {
            if before.iter().any(|event| exchange.blocks(event)) {
                return Err(RuleError::bad_request(exchange.message()));
            }
        }
        Ok(())
    }
}
