pub(crate) use crate::{
    battle::{BattleOutcome, LevelRow, damage::{Damage, Life}, experience::Experience, setup::VictoryRule},
    common::{RunState, run_counter_add},
    scene::{EV_BATTLE_SHOP, EV_SHOP},
};
pub(crate) use dtnext_rules_core::prelude::*;

use crate::rogue_1::battle::finish as rogue_1;
use crate::rogue_2::battle::finish as rogue_2;
use crate::rogue_3::battle::finish as rogue_3;
use crate::rogue_4::battle::finish as rogue_4;
use crate::rogue_5::battle::finish as rogue_5;
use crate::rogue_6::battle::finish as rogue_6;
pub(crate) use {rogue_1::Rogue1, rogue_2::Rogue2, rogue_3::Rogue3, rogue_4::Rogue4, rogue_5::Rogue5, rogue_6::Rogue6};

pub(crate) fn relic_context(state: &mut PlayerState) -> Value {
    let mut current = Value::Null;
    current["game"] = state.run_part("game").unwrap_or_default();
    current["inventory"]["relic"] = state.get(&["rlv2", "current", "inventory", "relic"]).unwrap_or_default();
    current
}

pub(crate) fn save_inventory_relics(state: &mut PlayerState, current: &Value) -> RuleResult {
    state.set_value_with_delta_root(
        &["rlv2", "current", "inventory"], &["relic"], &current["inventory"]["relic"],
    )?;
    Ok(())
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Encounter {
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
    pub(crate) fn reward_on_defeat(self) -> bool {
        matches!(self, Self::ChallengeDuel | Self::GroupDuel | Self::PerfectDuel | Self::Sky | Self::CandleTrial)
    }
    pub(crate) fn is_draw(self, outcome: &BattleOutcome) -> bool {
        matches!(self, Self::ChallengeDuel | Self::GroupDuel) && outcome.played_out() && outcome.duel.tied()
    }
}

pub(crate) struct Verdict {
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

pub(crate) struct FinishInput<'a> {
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
    pub now: i64,
}

impl FinishInput<'_> {
    pub fn is_nonterminal(&self, result: &Resolution) -> bool {
        !result.verdict.final_battle && !self.zone_end && self.kind & 4 == 0
    }
}

pub(crate) struct BattlePhase<'a, 'b, 'p> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub battle: &'a FinishInput<'b>,
    pub player: &'a mut Value,
    pub pushes: &'a mut Vec<Value>,
}

impl BattlePhase<'_, '_, '_> {
    pub fn record_result(&mut self, victory: bool) -> RuleResult {
        use crate::event_kind::{BATTLE_NORMAL, BATTLE_ELITE, BATTLE_BOSS, INCIDENT};
        let b = self.battle;
        if !b.outcome.played_out() { return Ok(()); }
        if victory {
            run_counter_add(self.state, &["wonStages", b.stage], 1);
        }
        // 2231 的遭遇战结算仍剩 2 点生命，计入普通战次数，未计入胜场。
        if !victory && (b.kind != INCIDENT || self.player["property"]["hp"]["current"].i64_or_zero() <= 0) {
            return Ok(());
        }
        if b.hunt && !b.hunt_boss || matches!(b.stage, "ro6_b_5" | "ro6_b_5_b") {
            return Ok(());
        }
        let slot = if b.kind & BATTLE_BOSS != 0 { "boss" }
            else if b.kind & BATTLE_ELITE != 0 { "elite" }
            else if b.kind & BATTLE_NORMAL != 0 { "normal" }
            else if b.kind == INCIDENT {
                let stage = self.pkg.rogue_detail(b.theme).and_then(|d| d.dict_record("Stages", b.stage))
                    .or_internal("遭遇战关卡配置缺失")?;
                if stage.i64("IsBoss") == Some(1) { "boss" }
                else if stage.i64("IsElite") == Some(1) { "elite" }
                else { "normal" }
            } else { return Ok(()) };
        run_counter_add(self.state, &["battles", slot], 1);
        Ok(())
    }

    pub fn apply_failure_protection(&mut self, result: &mut Resolution, exclude_leaders: bool) -> RuleResult {
        use crate::battle::setup::FailureProtection;
        let b = self.battle;
        if result.victory || result.protected || result.verdict.final_battle || !b.outcome.played_out() {
            return Ok(());
        }
        if let Some(detail) = self.pkg.rogue_detail(b.theme) {
            let current = relic_context(self.state);
            if let Some(effect) = FailureProtection::at(self.pkg, &detail, &current, b.theme, b.stage, b.node, exclude_leaders) {
                result.hp_gain = result.hp_gain.saturating_add(effect.consume(self.state, self.player)?);
                result.protected = true;
            }
        }
        Ok(())
    }

    pub fn discard_shop_loot(&mut self) {
        if matches!(self.battle.kind, EV_BATTLE_SHOP | EV_SHOP) {
            let mut pending = crate::runtime::pending::PendingQueue::take(self.player);
            pending.retain(|event| event["type"] != "BATTLE_SHOP");
            pending.install(self.player);
        }
    }

    pub fn record_training_victory(&mut self) -> RuleResult {
        let b = self.battle;
        let current = self.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        crate::training::victory(
            self.state, &current, b.snapshot, b.kind, b.zone, b.node_index, b.outcome.radian_kill_event,
        )
    }
}

pub(crate) struct Resolution {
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

pub(crate) trait FinishRules: Sync {
    fn describe(&self, _state: &mut PlayerState, _pkg: &Package, _b: &FinishInput<'_>) -> RuleResult<Verdict> { Ok(Verdict::default()) }
    fn early_damage(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &mut Resolution) -> RuleResult { Ok(()) }
    /// Returns true only if this ruleset completely handled a retreat and the shared queue must not be replaced.
    fn after_attempt(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &mut Resolution) -> RuleResult<bool> { Ok(false) }
    fn after_verdict(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &mut Resolution, _perfect: bool) -> RuleResult { Ok(()) }
    fn recovery(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult<i64> { Ok(0) }
    fn owns_defeat_shop_cleanup(&self) -> bool { false }

    fn prepare_award(&self, _p: &mut BattlePhase<'_, '_, '_>, _current: &Value, _r: &mut Resolution) -> RuleResult { Ok(()) }
    fn record_trace(&self) -> bool { true }
    fn reward_ready(&self, _phase: &mut BattlePhase<'_, '_, '_>) {}
    fn ending_verified(&self, _phase: &mut BattlePhase<'_, '_, '_>, _ending: &str) -> RuleResult { Ok(()) }
    fn before_summary(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult { Ok(()) }
    fn summary_mission(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult<bool> { Ok(false) }
    fn before_player_save(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult { Ok(()) }
    fn after_reward_commit(&self, _state: &mut PlayerState, _pkg: &Package) -> RuleResult { Ok(()) }
    fn after_action(&self, _state: &mut PlayerState, _pkg: &Package) -> RuleResult { Ok(()) }
}

pub(crate) struct Legacy;
impl FinishRules for Legacy {
    fn describe(&self, _state: &mut PlayerState, _pkg: &Package, b: &FinishInput<'_>) -> RuleResult<Verdict> {
        Ok(Verdict {
            final_battle: b.zone_end || b.kind & 4 != 0,
            rule: VictoryRule::Reported { requires_played_out: false },
            ..Verdict::default()
        })
    }
}

impl super::super::rewards::RewardRules for Legacy {}
