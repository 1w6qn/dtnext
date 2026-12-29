use crate::battle::policy::start::*;
use crate::event_kind::{DUEL, ENTERTAINMENT};
use crate::rogue_4::{challenge, era, mechanics, refresh, relics, rescue};

pub(crate) struct Rogue4;

impl StartRules for Rogue4 {
    fn node_entry(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
        relics::node_rewards(p.state, p.pkg, p.detail, p.current, p.player, p.kind, p.fight.now, p.event_index)?;
        challenge::after_node(p.state, p.pkg, p.current, p.player, p.kind, p.fight.now)
    }
    fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
        loadout.runes.extend(mechanics::development_runes(p.state, p.pkg));
        loadout.runes.extend(node_runes(p.pkg, p.current, p.fight.zone));
        Ok(())
    }
    fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
        let zone_key = p.fight.zone.to_string();
        let boxes = boxes(p.state, p.pkg, p.detail, p.current, p.fight)?;
        let battle = &mut p.player["pending"][0]["content"]["battle"];
        if challenge::id(p.current) == Some(12) { battle["chestCnt"] = json!(chest_count(&boxes)); }
        battle["boxInfo"] = boxes;
        battle["isFailProtect"] = json!(rescue::protection(
            p.pkg, p.detail, p.current, p.fight.zone, &p.map["zones"][&zone_key]["nodes"][p.fight.node], p.fight.stage,
        ).is_some());
        refresh::project(p.state, p.pkg, p.current, &mut p.map["zones"][&zone_key]);
        for section in ["inventory", "troop"] {
            if p.state.get(&["rlv2", "current", section]).as_ref() != p.current.get(section) {
                p.state.set_value(&["rlv2", "current", section], &p.current[section])?;
            }
        }
        Ok(())
    }
    fn accepts_queued_node(&self, node: &Value) -> bool {
        node["stage"] == rescue::TERMINAL_STAGE
            || matches!(node["type"].as_i64(), Some(DUEL | ENTERTAINMENT))
    }
    fn queued_authored(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
        let node = &p.map["zones"][p.fight.zone.to_string()]["nodes"][p.fight.node];
        let mut runes = mechanics::development_runes(p.state, p.pkg);
        if let Some(current) = p.state.get(&["rlv2", "current"]) {
            runes.extend(node_runes(p.pkg, &current, p.fight.zone));
            let boxes = boxes(p.state, p.pkg, p.detail, &current, p.fight)?;
            if challenge::id(&current) == Some(12) { battle.insert("chestCnt".into(), json!(chest_count(&boxes))); }
            battle.insert("boxInfo".into(), boxes);
            let protect = rescue::protection(p.pkg, p.detail, &current, p.fight.zone, node, p.fight.stage).is_some();
            battle.insert("isFailProtect".into(), json!(protect));
        }
        battle.insert("unKeepBuff".into(), json!(runes));
        if node["type"].as_i64() == Some(DUEL) { battle.insert("isFailProtect".into(), json!(true)); }
        Ok(())
    }
}

fn node_runes(pkg: &Package, current: &Value, zone: i64) -> Vec<Value> {
    let mut runes = era::battle_runes(pkg, current, zone);
    runes.extend(challenge::battle_runes(current, zone));
    runes
}

fn boxes(state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value, fight: &Start<'_>) -> RuleResult<Value> {
    let roll = crate::random::keyed(state, current, "battle", &format!("sarkaz-boxes|{}", fight.id));
    relics::battle_boxes(pkg, detail, current, fight.stage, roll)
}
