use super::*;
use crate::rlv2::{portal::sky_battle, rogue_5::{combat, mechanics, progress}};

pub(in crate::rlv2::battle) struct Rogue5;

impl StartRules for Rogue5 {
    fn validate_squad(&self, state: &mut PlayerState, squad: &Value) -> RuleResult { mechanics::validate_squad(state, squad) }
    fn after_moved_squad(&self, state: &mut PlayerState, pkg: &Package, _squad: &Value) -> RuleResult {
        progress::update_challenge(state, pkg)
    }
    fn sky_visit(&self, sky: bool, stage: &str) -> bool { sky && stage.starts_with("ro5_sv_") }
    fn before_moved_loadout(&self, p: &mut MovePhase<'_, '_>) {
        if !p.sky { monthly::visit_node(p.state, p.pkg, p.kind); }
    }
    fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
        copper_runes(p.state, p.pkg, p.current, p.fight, &mut loadout.runes)
    }
    fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
        let node = &p.map["zones"][p.fight.zone.to_string()]["nodes"][p.fight.node];
        let battle = &mut p.player["pending"][0]["content"]["battle"];
        if !p.sky_battle && combat::failure_protection(
            p.pkg, p.current, p.fight.stage, p.kind, node.field_bool("zone_end") == Some(true),
        ).is_some() {
            battle["isFailProtect"] = json!(true);
        }
        if p.sky_battle {
            sky_battle::prepare(p.state, &p.fight.zone.to_string(), p.fight.node, p.fight.stage, p.fight.now, battle)?;
        } else {
            battle["enemyHpInfo"] = mechanics::enemy_hp_info(p.state);
        }
        Ok(())
    }
    fn accepts_queued_node(&self, node: &Value) -> bool { mechanics::queued_stage(node["stage"].str_or_empty()) }
    fn queued_authored(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
        battle.insert("enemyHpInfo".into(), mechanics::enemy_hp_info(p.state));
        let mut runes = training_effects::battle_runes(p.state, p.pkg, p.theme, p.fight.zone);
        if let Some(mut current) = p.state.get(&["rlv2", "current"]) {
            copper_runes(p.state, p.pkg, &mut current, p.fight, &mut runes)?;
            let node = &p.map["zones"][p.fight.zone.to_string()]["nodes"][p.fight.node];
            if combat::failure_protection(p.pkg, &current, p.fight.stage, node["type"].i64_or_zero(),
                node.field_bool("zone_end") == Some(true)).is_some()
            {
                battle.insert("isFailProtect".into(), json!(true));
            }
        }
        battle.insert("unKeepBuff".into(), json!(runes));
        if mechanics::trial(p.fight.stage) || mechanics::duel(p.fight.stage) {
            battle.insert("isFailProtect".into(), json!(true));
        }
        Ok(())
    }
    fn after_queue_save(&self, state: &mut PlayerState, _pkg: &Package, stage: &str, squad: &Value, _marker: QueuedMarker) -> RuleResult {
        if mechanics::trial(stage) || mechanics::duel(stage) {
            crate::ext::ext_set(state, &["rlv2", "battle", "candleSquad"], json!(mechanics::squad_members(squad)))?;
        }
        Ok(())
    }
}

fn copper_runes(state: &mut PlayerState, pkg: &Package, current: &mut Value, fight: &Start<'_>, runes: &mut Vec<Value>) -> RuleResult {
    runes.extend(combat::battle_runes(pkg, current, fight.stage, fight.zone));
    if combat::update_copper_owned(pkg, current) {
        state.set_value(&["rlv2", "current", "inventory", "relic"], &current["inventory"]["relic"])?;
    }
    Ok(())
}
