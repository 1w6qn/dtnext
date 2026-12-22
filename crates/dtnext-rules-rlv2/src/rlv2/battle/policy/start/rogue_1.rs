use super::*;
use crate::rlv2::{development, rogue_1::battle};

pub(in crate::rlv2::battle) struct Rogue1;

impl StartRules for Rogue1 {
    fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
        loadout.runes.extend(development::rogue_1_battle_runes(p.state, p.pkg));
        Ok(())
    }
    fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
        monthly::visit_node(p.state, p.pkg, p.kind);
        battle::move_resources(p.state, p.pkg, p.current, p.player, p.fight.zone, true)?;
        capsule(p.state, p.pkg, p.detail, p.current, p.player, p.fight, 0)
    }
    fn queued_ready(&self, p: &mut QueuePhase<'_, '_>, index: usize) -> RuleResult {
        let mut current = p.state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
        capsule(p.state, p.pkg, p.detail, &mut current, p.player, p.fight, index)
    }
}

fn capsule(state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &mut Value, player: &mut Value, fight: &Start<'_>, index: usize) -> RuleResult {
    let mut payload = player["pending"][index]["content"]["battle"].take();
    battle::start(pkg, current, player, detail, fight.stage, fight.id, &mut payload, fight.now);
    player["pending"][index]["content"]["battle"] = payload;
    state.set_value(&["rlv2", "current", "buff", "capsule"], current["buff"]["capsule"].take())?;
    Ok(())
}
