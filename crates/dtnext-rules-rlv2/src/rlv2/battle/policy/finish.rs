use crate::rlv2::{
    battle::{BattleOutcome, LevelRow, damage::{Damage, Life}, experience::Experience, setup::VictoryRule},
    common::{RunState, run_counter_add},
    scene::{EV_BATTLE_SHOP, EV_SHOP},
};
use dtnext_rules_core::prelude::*;

mod rogue_1;
mod rogue_2;
mod rogue_3;
mod rogue_4;
mod rogue_5;
mod rogue_6;
pub(super) use {rogue_1::Rogue1, rogue_2::Rogue2, rogue_3::Rogue3, rogue_4::Rogue4, rogue_5::Rogue5, rogue_6::Rogue6};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::rlv2::battle) enum Encounter {
    #[default]
    Regular,
    /// The challenge node supplies its own win/draw rules and reward.
    ChallengeDuel,
    /// The opponent group from the battle report can reward a draw.
    GroupDuel,
    /// A perfect battle clears the node; no reported group is required.
    PerfectDuel,
    Sky,
    CandleTrial,
    Recall,
}

impl Encounter {
    fn reward_on_defeat(self) -> bool {
        matches!(self, Self::ChallengeDuel | Self::GroupDuel | Self::PerfectDuel | Self::Sky | Self::CandleTrial)
    }
    pub(in crate::rlv2::battle) fn is_draw(self, outcome: &BattleOutcome) -> bool {
        matches!(self, Self::ChallengeDuel | Self::GroupDuel) && outcome.played_out() && outcome.duel.tied()
    }
}

pub(in crate::rlv2::battle) struct Verdict {
    pub ending: Option<String>,
    pub final_battle: bool,
    pub special: Encounter,
    pub rule: VictoryRule,
    pub base_award: Option<(i64, i64)>,
    pub island: bool,
    /// A failed terminal rescue is never reported as a win.
    pub terminal_defeat: bool,
}

impl Default for Verdict {
    fn default() -> Self {
        Self {
            ending: None, final_battle: false, special: Encounter::Regular,
            rule: VictoryRule::Reported { requires_played_out: true },
            base_award: None, island: false, terminal_defeat: false,
        }
    }
}

pub(in crate::rlv2::battle) struct FinishInput<'a> {
    pub theme: &'a str,
    pub snapshot: &'a Value,
    pub started: &'a Value,
    pub event: Option<&'a str>,
    pub outcome: &'a BattleOutcome,
    pub stage: &'a str,
    pub node_index: &'a str,
    pub node: Option<&'a Value>,
    pub kind: i64,
    pub zone: i64,
    pub zone_end: bool,
    pub hunt: bool,
    pub hunt_boss: bool,
    pub battle_slot: Option<&'static str>,
    pub now: i64,
}

impl FinishInput<'_> {
    pub fn record_battle_type(&self, state: &mut PlayerState) {
        if let Some(slot) = self.battle_slot { run_counter_add(state, &["battles", slot], 1); }
    }
    pub fn is_nonterminal(&self, result: &Resolution) -> bool {
        !result.verdict.final_battle && !self.zone_end && self.kind & 4 == 0
    }
}

pub(in crate::rlv2::battle) struct BattlePhase<'a, 'b, 'p> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub battle: &'a FinishInput<'b>,
    pub player: &'a mut Value,
    pub pushes: &'a mut Vec<Value>,
}

impl BattlePhase<'_, '_, '_> {
    pub fn discard_shop_loot(&mut self) {
        if matches!(self.battle.kind, EV_BATTLE_SHOP | EV_SHOP) {
            if let Some(pending) = self.player["pending"].as_array_mut() {
                pending.retain(|event| event["type"] != "BATTLE_SHOP");
            }
        }
    }

    pub fn deployment_stats(&mut self, on_deploy: impl Fn(&mut PlayerState, &str, i64)) {
        let outcome = self.battle.outcome;
        for (branch, counts) in [
            ("charDeployments", &outcome.deployments),
            ("skillTriggers", &outcome.skill_triggers),
            ("enemyKills", &outcome.enemy_kills),
        ] {
            for (id, count) in counts {
                run_counter_add(self.state, &[branch, id], *count);
                if branch == "charDeployments" {
                    if id.starts_with("char_") { run_counter_add(self.state, &["deployments"], *count); }
                    on_deploy(self.state, id, *count);
                }
            }
        }
    }

    pub fn record_training_victory(&mut self) -> RuleResult {
        let b = self.battle;
        let current = self.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        crate::rlv2::training::victory(
            self.state, &current, b.snapshot, b.kind, b.zone, b.node_index, b.outcome.radian_kill_event,
        )
    }
}

pub(in crate::rlv2::battle) struct Resolution {
    pub verdict: Verdict,
    pub victory: bool,
    pub damage: Damage,
    pub perfect_override: Option<bool>,
    pub protected: bool,
    pub hp_gain: i64,
    pub hope_gain: i64,
    pub recovered: i64,
    pub capsule: i64,
    pub boxes: i64,
    pub vehicle_run: Option<Value>,
}

impl Resolution {
    pub fn new(verdict: Verdict, outcome: &BattleOutcome) -> Self {
        let victory = verdict.rule.victory(outcome);
        Self {
            verdict, victory, damage: Damage::default(), perfect_override: None,
            protected: false, hp_gain: 0, hope_gain: 0, recovered: 0, capsule: 0, boxes: 0,
            vehicle_run: None,
        }
    }
    pub fn perfect(&self, outcome: &BattleOutcome) -> bool {
        self.victory && self.perfect_override.map_or_else(
            || outcome.perfect_after_damage(self.damage.pair()),
            |perfect| perfect && self.damage.hp == 0,
        )
    }
    pub fn queues_reward(&self) -> bool {
        self.victory && !self.verdict.final_battle || self.verdict.special.reward_on_defeat()
            || self.recovered > 0 || self.protected
    }

    pub fn deduct(&mut self, player: &mut Value, life: Life, loss: i64) {
        self.damage = life.split(loss);
        self.damage.apply(player);
        self.victory &= life.survives(self.damage);
    }
}

#[derive(Default)]
pub(in crate::rlv2::battle) struct RewardExtras {
    pub groups: Vec<Value>,
    pub currency: i64,
    pub loot: (i64, i64),
}

pub(in crate::rlv2::battle) trait FinishRules: Sync {
    fn describe(&self, _state: &mut PlayerState, _pkg: &Package, _b: &FinishInput<'_>) -> RuleResult<Verdict> { Ok(Verdict::default()) }
    fn early_damage(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &mut Resolution) -> RuleResult { Ok(()) }
    fn counts_attempt(&self) -> bool { true }
    /// Returns true only if this ruleset completely handled a retreat and the shared queue must not be replaced.
    fn after_attempt(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &mut Resolution) -> RuleResult<bool> { Ok(false) }
    fn after_verdict(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &mut Resolution, _perfect: bool) -> RuleResult { Ok(()) }
    fn recovery(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult<i64> { Ok(0) }
    fn owns_defeat_shop_cleanup(&self) -> bool { false }

    fn prepare_award(&self, _b: &FinishInput<'_>, _r: &mut Resolution) -> RuleResult { Ok(()) }
    fn level_rows(&self, _state: &mut PlayerState, detail: &Record<'_>) -> Vec<LevelRow> { super::super::player_level_table(detail) }
    fn draws_earn_experience(&self) -> bool { false }
    fn experience(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution, _perfect: bool) -> RuleResult<Experience> { Ok(Experience::default()) }
    fn record_gain(&self, _phase: &mut BattlePhase<'_, '_, '_>, _property: &Value, _earn: &Value, _before: i64) -> RuleResult { Ok(()) }
    fn apply_gain(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution, _property: &mut Value, _earn: &mut Value, _perfect: bool) -> RuleResult { Ok(()) }
    fn reward_effects(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution, _detail: &Record<'_>, _earn: &mut Value, _before: i64, _perfect: bool) -> RuleResult<RewardExtras> { Ok(RewardExtras::default()) }
    fn reward_currency(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> i64 { 0 }
    fn record_trace(&self) -> bool { true }
    fn reward_ready(&self, _phase: &mut BattlePhase<'_, '_, '_>) {}
    fn ending_verified(&self, _phase: &mut BattlePhase<'_, '_, '_>, _ending: &str) -> RuleResult { Ok(()) }
    fn before_summary(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult { Ok(()) }
    fn summary_mission(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult<bool> { Ok(false) }
    fn before_player_save(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult { Ok(()) }
    fn after_reward_commit(&self, _state: &mut PlayerState, _pkg: &Package) -> RuleResult { Ok(()) }
    fn after_action(&self, _state: &mut PlayerState, _pkg: &Package) -> RuleResult { Ok(()) }
}

pub(in crate::rlv2::battle) struct Legacy;
impl FinishRules for Legacy {
    fn describe(&self, _state: &mut PlayerState, _pkg: &Package, b: &FinishInput<'_>) -> RuleResult<Verdict> {
        Ok(Verdict {
            final_battle: b.zone_end || b.kind & 4 != 0,
            rule: VictoryRule::Reported { requires_played_out: false },
            ..Verdict::default()
        })
    }
}

fn track_level_ups(state: &mut PlayerState, property: &Value, before: i64) {
    run_counter_add(state, &["levelUps"], (property["level"].as_i64().unwrap_or(before) - before).max(0));
}

impl super::super::rewards::RewardRules for Legacy {}
