pub(crate) use crate::{battle::{chest_count, setup::{Loadout, Start}}, monthly, training_effects};
pub(crate) use dtnext_rules_core::prelude::*;

use crate::rogue_1::battle::start as rogue_1;
use crate::rogue_2::battle::start as rogue_2;
use crate::rogue_3::battle::start as rogue_3;
use crate::rogue_4::battle::start as rogue_4;
use crate::rogue_5::battle::start as rogue_5;
use crate::rogue_6::battle::start as rogue_6;
pub(crate) use {rogue_1::Rogue1, rogue_2::Rogue2, rogue_3::Rogue3, rogue_4::Rogue4, rogue_5::Rogue5, rogue_6::Rogue6};

pub(crate) struct MovePhase<'a, 'p> {
    pub state: &'a mut PlayerState,
    pub pkg: &'p crate::Context<'p>,
    pub detail: &'a Record<'p>,
    pub current: &'a mut Value,
    pub player: &'a mut Value,
    pub map: &'a mut Value,
    pub fight: &'a Start<'a>,
    pub kind: i64,
    pub event_index: i64,
    pub key_edge: bool,
    pub sky: bool,
    pub sky_battle: bool,
}

#[derive(Default)]
pub(crate) struct QueuedMarker { pub story: bool, pub hunt: bool }

pub(crate) struct QueuePhase<'a, 'p> {
    pub state: &'a mut PlayerState,
    pub pkg: &'p Package,
    pub detail: &'a Record<'p>,
    pub player: &'a mut Value,
    pub map: &'a Value,
    pub fight: &'a Start<'a>,
    pub theme: &'a str,
}

pub(crate) trait StartRules: Sync {
    fn validate_move(&self) -> RuleResult { Ok(()) }
    fn validate_squad(&self, _state: &mut PlayerState, _squad: &Value) -> RuleResult { Ok(()) }
    fn before_moved_squad(&self, _state: &mut PlayerState, _pkg: &Package, _squad: &Value) -> RuleResult { Ok(()) }
    fn after_moved_squad(&self, _state: &mut PlayerState, _pkg: &Package, _squad: &Value) -> RuleResult { Ok(()) }
    fn queued_squad(&self, _state: &mut PlayerState, _pkg: &Package, _squad: &Value) -> RuleResult { Ok(()) }

    fn stage_override(&self, _detail: &Record<'_>, _current: &Value, _zone: i64, _kind: i64) -> RuleResult<Option<String>> { Ok(None) }
    fn preflight_stage(&self, _pkg: &Package, _stage: &str, _zone: i64, _current: &Value) -> RuleResult { Ok(()) }
    fn spent_route_item(&self, _pkg: &Package, _count: i64, _current: &Value, _player: &mut Value) {}
    fn sky_visit(&self, _sky: bool, _stage: &str) -> bool { false }
    fn node_entry(&self, _phase: &mut MovePhase<'_, '_>) -> RuleResult { Ok(()) }
    fn before_moved_loadout(&self, _phase: &mut MovePhase<'_, '_>) {}
    fn moved_loadout(&self, _phase: &mut MovePhase<'_, '_>, _loadout: &mut Loadout) -> RuleResult { Ok(()) }
    fn moved_ready(&self, _phase: &mut MovePhase<'_, '_>) -> RuleResult { Ok(()) }

    fn start_extra(&self, _state: &mut PlayerState, _pkg: &Package, _now: i64, _stage: &str, _squad: &Value) -> RuleResult<Option<String>> { Ok(None) }
    fn queued_marker(&self, _state: &mut PlayerState, _event: Option<&str>) -> QueuedMarker { QueuedMarker::default() }
    fn accepts_queued_node(&self, _node: &Value) -> bool { false }
    /// Insert theme fields before the generic queued defaults, preserving their wire order.
    fn queued_authored(&self, _phase: &mut QueuePhase<'_, '_>, _battle: &mut Map<String, Value>) -> RuleResult { Ok(()) }
    fn queued_after_defaults(&self, _phase: &mut QueuePhase<'_, '_>, _battle: &mut Map<String, Value>) -> RuleResult { Ok(()) }
    fn queued_ready(&self, _phase: &mut QueuePhase<'_, '_>, _pending_index: usize) -> RuleResult { Ok(()) }
    fn after_queue_save(&self, _state: &mut PlayerState, _pkg: &Package, _stage: &str, _squad: &Value, _marker: QueuedMarker) -> RuleResult { Ok(()) }
}

pub(super) struct Legacy;
impl StartRules for Legacy {}
