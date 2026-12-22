//! Ordered pending events. The wire format stays as an array of client events;
//! admission and editing the array are deliberately separate from player state.
use dtnext_rules_core::prelude::*;

#[derive(Default)]
pub(in crate::rlv2) struct PendingQueue(Vec<Value>);

impl PendingQueue {
    pub(in crate::rlv2) fn from_player(player: &Value) -> Self {
        Self(Self::view(player).to_vec())
    }

    pub(in crate::rlv2) fn view(player: &Value) -> &[Value] {
        player.field_array("pending").map_or(&[], Vec::as_slice)
    }

    pub(in crate::rlv2) fn as_slice(&self) -> &[Value] {
        &self.0
    }

    pub(in crate::rlv2) fn front(&self) -> Option<&Value> {
        self.0.first()
    }

    pub(in crate::rlv2) fn is_empty(&self) -> bool {
        self.as_slice().is_empty()
    }

    pub(in crate::rlv2) fn find_kind(&self, kind: &str) -> Option<(usize, &Value)> {
        self.0.iter().enumerate().find(|(_, event)| {
            event.field_str("type") == Some(kind)
        })
    }

    pub(in crate::rlv2) fn position(&self, index: &str) -> Option<usize> {
        self.0.iter().position(|event| event.field_str("index") == Some(index))
    }

    pub(in crate::rlv2) fn event_mut(&mut self, index: &str) -> Option<&mut Value> {
        let position = self.position(index)?;
        self.0.get_mut(position)
    }

    pub(in crate::rlv2) fn replace(&mut self, index: &str, event: Value) -> bool {
        self.position(index).is_some_and(|position| self.replace_at(position, event))
    }

    pub(in crate::rlv2) fn replace_at(&mut self, position: usize, event: Value) -> bool {
        if let Some(slot) = self.0.get_mut(position) {
            *slot = event;
            true
        } else {
            false
        }
    }

    pub(in crate::rlv2) fn consume(&mut self, index: &str) -> Option<Value> {
        let position = self.position(index)?;
        Some(self.0.remove(position))
    }

    pub(in crate::rlv2) fn consume_kind(&mut self, index: &str, kind: &str) -> Option<Value> {
        let position = self.0.iter().position(|event| {
            event.field_str("index") == Some(index) && event.field_str("type") == Some(kind)
        })?;
        Some(self.0.remove(position))
    }

    /// Replace the selected event in place, without moving events inserted by a reward.
    pub(in crate::rlv2) fn splice(&mut self, index: &str, events: impl IntoIterator<Item = Value>) -> bool {
        if let Some(position) = self.position(index) {
            self.0.splice(position..=position, events);
            true
        } else {
            false
        }
    }

    pub(in crate::rlv2) fn prepend(&mut self, event: Value) {
        self.insert(0, event);
    }

    pub(in crate::rlv2) fn insert(&mut self, position: usize, event: Value) {
        self.0.insert(position, event);
    }

    pub(in crate::rlv2) fn extend(&mut self, events: impl IntoIterator<Item = Value>) {
        self.0.extend(events);
    }

    /// For a legacy theme hook that edits the continuation by event index.
    pub(in crate::rlv2) fn events_mut(&mut self) -> &mut Vec<Value> {
        &mut self.0
    }

    pub(in crate::rlv2) fn install(self, player: &mut Value) {
        player["pending"] = Value::Array(self.0);
    }
}

pub(in crate::rlv2) struct PendingScene<'a> {
    pub(in crate::rlv2) position: usize,
    pub(in crate::rlv2) event: &'a Value,
}

impl<'a> PendingScene<'a> {
    pub(in crate::rlv2) fn content(&self) -> RuleResult<&'a Value> {
        scene_content(self.event).or_bad_request("当前场景事件内容缺失")
    }
}

/// Opening support uses the same projected options under a different envelope.
pub(in crate::rlv2) fn scene_content(event: &Value) -> Option<&Value> {
    let content = event.get("content")?;
    if event.field_str("type") == Some("GAME_INIT_SUPPORT") {
        content.get("initSupport")?.get("scene")
    } else {
        content.get("scene")
    }
}

/// Scene-specific barriers. Only the prefix before the *first* scene is
/// relevant. The priority below is by kind, not by position in that prefix.
pub(in crate::rlv2) struct BarrierPolicy<'a> {
    theme: &'a str,
}

impl<'a> BarrierPolicy<'a> {
    pub(in crate::rlv2) fn for_theme(theme: &'a str) -> Self {
        Self { theme }
    }

    pub(in crate::rlv2) fn first_scene<'p>(
        &self, current: &Value, player: &'p Value,
    ) -> RuleResult<PendingScene<'p>> {
        let pending = PendingQueue::view(player);
        let (position, event) = pending.iter().enumerate().find(|(_, event)| {
            matches!(event.field_str("type"), Some("SCENE" | "GAME_INIT_SUPPORT"))
        }).or_bad_request("当前没有待处理的场景选项")?;
        self.check_prefix(current, &pending[..position])?;
        Ok(PendingScene { position, event })
    }

    fn check_prefix(&self, current: &Value, before: &[Value]) -> RuleResult<()> {
        let theme = self.theme;
        if matches!(theme, "rogue_5" | "rogue_6") && before.iter().any(|event| {
            event["type"] == "USE_STASHED_TICKET"
                || crate::rlv2::recruit::pending_ticket_index(event).is_some_and(|index| {
                    let ticket = &current["inventory"]["recruit"][index];
                    ticket["from"] == "stash"
                        || ticket["id"] == crate::rlv2::rogue_5_mechanics::BORROW_TICKET
                })
        }) {
            return Err(RuleError::bad_request("请先处理当前招募券"));
        }
        if matches!(theme, "rogue_2" | "rogue_3" | "rogue_5" | "rogue_6")
            && before.iter().any(|event| event["type"] == "EXPEDITION")
        {
            return Err(RuleError::bad_request("请先处理先行一步"));
        }
        if theme == "rogue_6" && before.iter().any(|event| {
            event["type"] == "SACRIFICE" && crate::rlv2::rogue_6_relic_exchange::is_relic(event)
        }) {
            return Err(RuleError::bad_request("请先处理当前收藏品交换"));
        }
        if theme == "rogue_5" && before.iter().any(|event| {
            matches!(event.field_str("type"), Some("DRAW_COPPER" | "CHANGE_COPPER" | "GILD_COPPER" | "SACRIFICE"))
        }) {
            return Err(RuleError::bad_request("请先处理当前界园事件"));
        }
        Ok(())
    }
}
