use super::*;
use crate::rlv2::rogue_2::{combat, commission, events, modes, progress, story};

pub(in crate::rlv2::battle) struct Rogue2;

impl StartRules for Rogue2 {
    fn validate_squad(&self, state: &mut PlayerState, squad: &Value) -> RuleResult { events::validate_squad(state, squad) }
    fn before_moved_squad(&self, state: &mut PlayerState, _pkg: &Package, squad: &Value) -> RuleResult {
        modes::record_squad(state, squad)?;
        progress::record_squad(state, squad)
    }
    fn after_moved_squad(&self, state: &mut PlayerState, pkg: &Package, squad: &Value) -> RuleResult {
        commission::record_lineup(state, pkg, squad)
    }
    fn queued_squad(&self, state: &mut PlayerState, pkg: &Package, squad: &Value) -> RuleResult {
        commission::record_lineup(state, pkg, squad)?;
        modes::record_squad(state, squad)?;
        progress::record_squad(state, squad)
    }
    fn stage_override(&self, detail: &Record<'_>, current: &Value, zone: i64, kind: i64) -> RuleResult<Option<String>> {
        if kind == 4 && (5..=6).contains(&zone) {
            Ok(Some(story::boss_stage(detail, current, zone).or_bad_request("尚未解锁该层结局关卡")?.to_owned()))
        } else { Ok(None) }
    }
    fn spent_route_item(&self, pkg: &Package, detail: &Record<'_>, current: &Value, player: &mut Value) {
        let cost = detail.table("GameConst").and_then(|row| row.i64("UnlockRouteItemCount")).unwrap_or(1).max(1);
        modes::progress(pkg, current, player, "ITEM_COST", "KEY_POINT", cost);
    }
    fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
        if let Some(name) = p.pkg.enum_name("enum__Torappu_RoguelikeEventType", p.kind) {
            modes::progress(p.pkg, p.current, p.player, "NODE_ENTER", name, 1);
        }
        commission::enter(p.player, p.kind, p.key_edge);
        commission::runes(p.pkg, p.player, &mut loadout.runes)?;
        combat::variation_runes(p.current, p.fight.zone, &mut loadout.runes);
        (loadout.dice, loadout.boxes) = combat::start_values(
            p.pkg, p.detail, p.current, p.player, p.fight.stage, p.fight.zone, p.fight.now, p.event_index,
        )?;
        Ok(())
    }
    fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
        monthly::visit_water_node(p.state, p.pkg, &p.current["game"], p.kind);
        Ok(())
    }
    fn queued_authored(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
        let mut current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        if combat::update_battle_layers(p.pkg, &mut current, None) {
            p.state.set_value(&["rlv2", "current", "inventory", "relic"], &current["inventory"]["relic"])?;
        }
        let (dice, boxes) = combat::start_values(p.pkg, p.detail, &current, p.player, p.fight.stage, p.fight.zone, p.fight.now, 0)?;
        let mut runes = training_effects::battle_runes(p.state, p.pkg, p.theme, p.fight.zone);
        commission::runes(p.pkg, p.player, &mut runes)?;
        combat::variation_runes(&current, p.fight.zone, &mut runes);
        battle.insert("diceRoll".into(), dice);
        battle.insert("boxInfo".into(), boxes);
        battle.insert("sanity".into(), json!(combat::light(&current)));
        battle.insert("unKeepBuff".into(), json!(runes));
        Ok(())
    }
}
