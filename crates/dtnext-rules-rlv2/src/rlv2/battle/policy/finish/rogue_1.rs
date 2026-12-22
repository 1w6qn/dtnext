use crate::rlv2::battle::rewards::{RewardRequest, RewardRules};
use super::*;
use crate::rlv2::{battle::experience, buffs::{EffectQuery, Phase, Stack, View}, rogue_1::{battle, endings, opening}};

pub(in crate::rlv2::battle) struct Rogue1;
impl FinishRules for Rogue1 {
    fn describe(&self, state: &mut PlayerState, _pkg: &Package, b: &FinishInput<'_>) -> RuleResult<Verdict> {
        let ending = state.get(&["rlv2", "current"])
            .and_then(|current| endings::stage_ending(&current, b.zone, b.stage)).map(str::to_owned);
        Ok(Verdict { final_battle: ending.is_some(), ending, ..Verdict::default() })
    }
    fn early_damage(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution) -> RuleResult {
        let fx = battle::finish(p.state, p.player, &p.battle.started["content"]["battle"], p.battle.outcome, r.victory)?;
        r.damage = (fx.shield_loss, fx.hp_loss).into();
        r.victory &= !fx.lethal;
        if fx.hp_reward > 0 { r.hp_gain = fx.hp_reward; }
        r.capsule = fx.capsule;
        r.boxes = fx.boxes;
        run_counter_add(p.state, &["enemyEscapes"], p.battle.outcome.leaked_enemies);
        Ok(())
    }
    fn after_verdict(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, _perfect: bool) -> RuleResult {
        let b = p.battle;
        if r.victory && b.outcome.played_out()
            && p.pkg.enum_name("enum__Torappu_RoguelikeEventType", b.kind) == Some("BATTLE_ELITE")
        {
            if let Some(mut current) = p.state.get(&["rlv2", "current"]) {
                if crate::rlv2::battle::layers::advance(p.pkg, &mut current, b.theme, "layer_zone_in_up_elite_down", |_, buff| {
                    buff.num("down_layer").map(|n| -(n as i64))
                }) {
                    p.state.save_part("inventory", &current["inventory"])?;
                }
            }
        }
        Ok(())
    }
    fn experience(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, perfect: bool) -> RuleResult<Experience> {
        let b = p.battle;
        let mut bonuses = Vec::new();
        if let Some(current) = p.state.get(&["rlv2", "current"]) {
            bonuses.push(if matches!(current["game"]["mode"].as_str(), Some("NORMAL" | "EASY")) {
                experience::paid(p.state, p.pkg, &current, b.theme).into_iter().sum()
            } else { 0 });
            let held = View::for_run(p.pkg, &current).held(Phase::AfterBattle, false);
            bonuses.extend(held.percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", "rogue_1_exp")));
            if b.kind & 4 != 0 {
                bonuses.extend(held.percentages(EffectQuery::new("node_extra_exp", "ratio", Stack::Sum).with_label("node", "BATTLE_BOSS")));
            }
        } else { bonuses.push(0); }
        if r.capsule == 3 { bonuses.push(100); }
        let base = battle::base_rewards(b.stage, b.zone, b.kind, perfect).map(|(exp, _)| exp);
        Ok(Experience { base, bonuses })
    }
    fn record_gain(&self, p: &mut BattlePhase<'_, '_, '_>, _property: &Value, earn: &Value, _before: i64) -> RuleResult {
        run_counter_add(p.state, &["hopeGained"], earn["populationMax"].i64_or_zero());
        run_counter_add(p.state, &["phantomExp"], earn["exp"].i64_or_zero());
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
    fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
        let b = p.battle;
        let r = p.result;
        let fx = battle::BattleEffects {
            capsule: r.capsule, boxes: r.boxes, shield_loss: r.damage.shield, hp_loss: r.damage.hp,
            lethal: false, hp_reward: r.hp_gain,
        };
        battle::battle_rewards(p.state, p.pkg, p.detail, b.snapshot, &fx, b.kind, b.zone_end, b.now)
    }
    fn show(&self) -> &'static str { "2" }
}
