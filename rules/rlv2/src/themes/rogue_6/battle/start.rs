use crate::battle::policy::start::*;
use crate::{mercenary, rogue_6::{battle, mechanics, relics, story}};

pub(crate) struct Rogue6;

impl StartRules for Rogue6 {
    fn validate_move(&self) -> RuleResult { Err(RuleError::bad_request("黑流树海必须使用网格移动开战")) }
    fn preflight_stage(&self, pkg: &Package, stage: &str, _zone: i64, _current: &Value) -> RuleResult {
        battle::check_stage(pkg, stage)
    }
    fn start_extra(&self, state: &mut PlayerState, pkg: &Package, now: i64, stage: &str, squad: &Value) -> RuleResult<Option<String>> {
        if !mechanics::hunt_waiting(state) { return Ok(None); }
        let id = mechanics::start_hunt(state, now, stage, None)?;
        mercenary::record_squad(state, squad)?;
        battle::prepare(state, pkg, squad)?;
        Ok(Some(id))
    }
    fn queued_marker(&self, state: &mut PlayerState, queued: Option<&str>) -> QueuedMarker {
        let story = queued.is_some() && story::battle_event(state).as_deref() == queued;
        let hunt = story && crate::ext::ext_get(state, relics::HUNT_MARK_EVENT).is_some_and(|index| index.as_str() == queued);
        QueuedMarker { story, hunt }
    }
    fn accepts_queued_node(&self, node: &Value) -> bool {
        matches!(node["type"].as_i64(), Some(crate::event_kind::DUEL | crate::event_kind::RESIDENT))
    }
    fn queued_authored(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
        if p.fight.stage.starts_with("ro6_duel_") { battle.insert("isFailProtect".into(), json!(true)); }
        Ok(())
    }
    fn after_queue_save(&self, state: &mut PlayerState, pkg: &Package, _stage: &str, squad: &Value, marker: QueuedMarker) -> RuleResult {
        if marker.story { story::battle_started(state)?; }
        if marker.hunt { crate::ext::ext_remove(state, relics::HUNT_MARK_EVENT)?; }
        mercenary::record_squad(state, squad)?;
        battle::prepare(state, pkg, squad)
    }
}
