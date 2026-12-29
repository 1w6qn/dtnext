use crate::battle::policy::start::*;
use crate::{battle::setup::FailureProtection, EV_SACRIFICE, rogue_3::{chaos, modes, progress, totem}};

pub(crate) struct Rogue3;

impl StartRules for Rogue3 {
    fn before_moved_squad(&self, state: &mut PlayerState, pkg: &Package, _squad: &Value) -> RuleResult {
        modes::refresh_investigation_tasks(state, pkg)
    }
    fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
        let zone_key = p.fight.zone.to_string();
        loadout.boxes = chaos::battle_boxes(p.state, &crate::catalog::loaded(p.pkg)?.chests, p.detail, p.current, p.fight.stage, p.fight.id)?;
        if p.current["map"]["zones"][&zone_key]["type"].as_str() != Some("SP") {
            monthly::visit_node(p.state, p.pkg, p.kind);
        }
        chaos::node_rewards(p.state, p.pkg, p.detail, p.current, p.kind, p.fight.x, p.fight.now, p.event_index)?;
        p.player["property"] = p.current["player"]["property"].clone();
        let (runes, chars) = loadout_effects(p.state, p.pkg, p.detail, p.current, p.map, p.fight);
        loadout.runes.extend(runes);
        loadout.temporary_chars = chars;
        Ok(())
    }
    fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
        let node = p.map["zones"][p.fight.zone.to_string()]["nodes"].get(p.fight.node);
        let relic = FailureProtection::at(p.pkg, p.detail, p.current, "rogue_3", p.fight.stage, node, true).is_some();
        let battle = &mut p.player["pending"][0]["content"]["battle"];
        if let Some(id) = modes::investigation(p.current) {
            battle["isFailProtect"] = json!(relic || modes::retreat_cost(p.pkg, p.current, p.kind).is_some());
            if id == 3 { battle["chestCnt"] = json!(chest_count(&battle["boxInfo"])); }
        } else if relic {
            battle["isFailProtect"] = json!(true);
        }
        Ok(())
    }
    fn accepts_queued_node(&self, node: &Value) -> bool {
        node["stage"].as_str().is_some_and(|stage| {
            matches!(stage, "ro3_ev_8" | "ro3_ev_9")
                || node["type"].as_i64() == Some(EV_SACRIFICE) && stage.starts_with("ro3_e_")
        })
    }
    fn queued_after_defaults(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
        let current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        let boxes = chaos::battle_boxes(p.state, &crate::catalog::loaded(p.pkg)?.chests, p.detail, &current, p.fight.stage, p.fight.id)?;
        let node = p.map["zones"][p.fight.zone.to_string()]["nodes"].get(p.fight.node);
        let relic = FailureProtection::at(p.pkg, p.detail, &current, "rogue_3", p.fight.stage, node, true).is_some();
        if let Some(id) = modes::investigation(&current) {
            let kind = node.map_or(0, |row| row["type"].i64_or_zero());
            battle.insert("isFailProtect".into(), json!(relic || modes::retreat_cost(p.pkg, &current, kind).is_some()));
            if id == 3 { battle.insert("chestCnt".into(), json!(chest_count(&boxes))); }
        } else if relic {
            battle.insert("isFailProtect".into(), json!(true));
        }
        battle.insert("boxInfo".into(), boxes);
        let (runes, chars) = loadout_effects(p.state, p.pkg, p.detail, &current, p.map, p.fight);
        if !chars.is_empty() { battle.insert("tmpChar".into(), Value::Array(chars)); }
        if let Some(existing) = battle.get_mut("unKeepBuff").and_then(Value::as_array_mut) {
            existing.extend(runes);
        }
        Ok(())
    }
}

fn loadout_effects(state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value, map: &Value, fight: &Start<'_>) -> (Vec<Value>, Vec<Value>) {
    let mut runes = chaos::battle_runes(pkg, current, fight.zone);
    runes.extend(progress::battle_runes(state, pkg, current));
    let deploy = modes::investigation_deploy_bonus(detail, current);
    if deploy > 0 {
        runes.push(crate::runes::encode("rogue_3", "level_char_limit_add", &[], &[("value", deploy as f64)]));
    }
    let mut chars = Vec::new();
    if let Some(node) = chaos::battle_node(state, map, &fight.zone.to_string(), fight.node) {
        runes.extend(totem::battle_runes(pkg, current, &node));
        let roll = crate::random::keyed(state, current, "battle", &format!("totem-char|{}", fight.id));
        chars = totem::battle_temp_chars(pkg, current, &node, roll);
    }
    (runes, chars)
}
