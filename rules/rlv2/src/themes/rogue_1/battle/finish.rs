use crate::battle::rewards::{RewardPhase, RewardRules};
use crate::battle::policy::finish::*;
use crate::{battle::experience, content, rogue_1::{battle, endings, opening}};

pub(crate) struct Rogue1;
impl FinishRules for Rogue1 {
    fn describe(&self, state: &mut PlayerState, _pkg: &Package, b: &FinishInput<'_>) -> RuleResult<Verdict> {
        let ending = endings::stage_ending(&relic_context(state), b.zone, b.stage).map(str::to_owned);
        Ok(Verdict { final_battle: ending.is_some(), ending, ..Verdict::default() })
    }
    fn early_damage(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution) -> RuleResult {
        let fx = battle::finish(p.state, p.player, &p.battle.started["content"]["battle"], p.battle.outcome, r.victory)?;
        r.damage = (fx.shield_loss, fx.hp_loss).into();
        r.victory &= !fx.lethal;
        if fx.hp_reward > 0 { r.hp_gain = fx.hp_reward; }
        r.capsule = fx.capsule;
        r.boxes = fx.boxes;
        Ok(())
    }
    fn after_verdict(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, _perfect: bool) -> RuleResult {
        let b = p.battle;
        p.apply_failure_protection(r, false)?;
        if r.victory && b.outcome.played_out()
            && p.pkg.enum_name("enum__Torappu_RoguelikeEventType", b.kind) == Some("BATTLE_ELITE")
        {
            let mut current = relic_context(p.state);
            if crate::battle::layers::advance(p.pkg, &mut current, b.theme, "layer_zone_in_up_elite_down", |_, buff| {
                buff.num("down_layer").map(|n| -(n as i64))
            }) {
                save_inventory_relics(p.state, &current)?;
            }
        }
        Ok(())
    }
    fn reward_ready(&self, p: &mut BattlePhase<'_, '_, '_>) {
        opening::refresh_mission(p.state, p.pkg, p.player);
    }
    fn summary_mission(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult<bool> {
        opening::refresh_mission(p.state, p.pkg, p.player);
        Ok(true)
    }
}

impl RewardRules for Rogue1 {
    fn experience(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Experience> {
        let b = p.battle;
        let mut bonuses = Vec::new();
        bonuses.push(if matches!(p.current["game"]["mode"].as_str(), Some("NORMAL" | "EASY")) {
            experience::paid(p.state, p.pkg, &p.current, b.theme).into_iter().sum()
        } else { 0 });
        let mut node_bonuses = Vec::new();
        let boss = b.kind & 4 != 0;
        for (slot, buffs) in content::active_relic_buffs(p.pkg, &p.current, b.theme) {
            let factors: Vec<_> = buffs.iter().filter(|buff| {
                boss && buff.key == "node_extra_exp" && buff.label_value("node") == Some("BATTLE_BOSS")
            }).filter_map(|buff| buff.num("ratio")).collect();
            let override_factor = p.current["inventory"]["relic"][slot]["id"].as_str()
                .and_then(|id| p.detail.dict_record("Items", id))
                .and_then(|item| item.str("Usage"))
                .and_then(|text| crate::difficulty_effects::number_after(
                    text, "险路恶敌中获得的指挥经验变为", "倍",
                ));
            // A replacement in the item's own text overrides only that
            // item's normal penalty. Unrelated modifiers still multiply.
            let replaces_own_penalty = override_factor.is_some_and(|factor| {
                factors.iter().any(|ratio| (1.0 + ratio - factor as f64).abs() < 0.0001)
            });
            bonuses.extend(buffs.iter()
                .filter(|buff| buff.key == "up_reward" && buff.label_value("id") == Some("rogue_1_exp"))
                .filter_map(|buff| buff.num("up"))
                .filter(|up| !replaces_own_penalty || *up >= 0.0)
                .map(|up| (up * 100.0).round() as i64));
            node_bonuses.extend(factors.into_iter().map(|ratio| (ratio * 100.0).round() as i64));
        }
        bonuses.extend(node_bonuses);
        if p.result.capsule == 3 { bonuses.push(100); }
        let base = battle::base_rewards(b.stage, b.zone, b.kind, p.perfect).map(|(exp, _)| exp);
        Ok(Experience { base, bonuses })
    }
    fn won(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Vec<Value>> {
        battle::battle_rewards(p)
    }
    fn show(&self) -> &'static str { "2" }
}
