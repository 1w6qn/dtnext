//! Registration points for battle lifecycle capabilities.
use crate::rlv2::runtime::profile::Topic;

pub(in crate::rlv2) use super::rewards::claim;
pub(in crate::rlv2) mod start {
    pub(in crate::rlv2) use crate::rlv2::{battle::{chest_count, setup::{Loadout, Start}}, monthly, training_effects};
    pub(in crate::rlv2) use dtnext_rules_core::prelude::*;

    use crate::rlv2::rogue_1::battle_start as rogue_1;
    use crate::rlv2::rogue_2::battle_start as rogue_2;
    use crate::rlv2::rogue_3::battle_start as rogue_3;
    use crate::rlv2::rogue_4::battle_start as rogue_4;
    use crate::rlv2::rogue_5::battle_start as rogue_5;
    use crate::rlv2::rogue_6::battle_start as rogue_6;
    pub(in crate::rlv2) use {rogue_1::Rogue1, rogue_2::Rogue2, rogue_3::Rogue3, rogue_4::Rogue4, rogue_5::Rogue5, rogue_6::Rogue6};

    pub(in crate::rlv2) struct MovePhase<'a, 'p> {
        pub state: &'a mut PlayerState,
        pub pkg: &'p crate::Context<'p>,
        pub detail: &'a Record<'p>,
        pub current: &'a mut Value,
        pub player: &'a mut Value,
        pub map: &'a mut Value,
        pub fight: &'a Start<'a>,
        pub kind: i64,
        pub key_edge: bool,
        pub sky: bool,
        pub sky_battle: bool,
    }

    #[derive(Default)]
    pub(in crate::rlv2) struct QueuedMarker { pub story: bool, pub hunt: bool }

    pub(in crate::rlv2) struct QueuePhase<'a, 'p> {
        pub state: &'a mut PlayerState,
        pub pkg: &'p Package,
        pub detail: &'a Record<'p>,
        pub player: &'a mut Value,
        pub map: &'a Value,
        pub fight: &'a Start<'a>,
        pub theme: &'a str,
    }

    pub(in crate::rlv2) trait StartRules: Sync {
        fn validate_move(&self) -> RuleResult { Ok(()) }
        fn validate_squad(&self, _state: &mut PlayerState, _squad: &Value) -> RuleResult { Ok(()) }
        fn before_moved_squad(&self, _state: &mut PlayerState, _pkg: &Package, _squad: &Value) -> RuleResult { Ok(()) }
        fn after_moved_squad(&self, _state: &mut PlayerState, _pkg: &Package, _squad: &Value) -> RuleResult { Ok(()) }
        fn queued_squad(&self, _state: &mut PlayerState, _pkg: &Package, _squad: &Value) -> RuleResult { Ok(()) }

        fn stage_override(&self, _detail: &Record<'_>, _current: &Value, _zone: i64, _kind: i64) -> RuleResult<Option<String>> { Ok(None) }
        fn preflight_stage(&self, _pkg: &Package, _stage: &str, _zone: i64, _current: &Value) -> RuleResult { Ok(()) }
        fn landed_property(&self, _current: &Value, _player: &mut Value) {}
        fn spent_route_item(&self, _pkg: &Package, _detail: &Record<'_>, _current: &Value, _player: &mut Value) {}
        fn sky_visit(&self, _sky: bool, _stage: &str) -> bool { false }
        fn node_entry(&self, _phase: &mut MovePhase<'_, '_>) -> RuleResult { Ok(()) }
        fn before_moved_loadout(&self, _phase: &mut MovePhase<'_, '_>) {}
        fn moved_loadout(&self, _phase: &mut MovePhase<'_, '_>, _loadout: &mut Loadout) -> RuleResult { Ok(()) }
        fn moved_ready(&self, _phase: &mut MovePhase<'_, '_>) -> RuleResult { Ok(()) }

        fn start_extra(&self, _state: &mut PlayerState, _pkg: &Package, _now: i64, _stage: &str, _squad: &Value) -> RuleResult<Option<String>> { Ok(None) }
        fn queued_marker(&self, _state: &mut PlayerState, _event: Option<&str>) -> QueuedMarker { QueuedMarker::default() }
        fn accepts_queued_node(&self, _node: &Value) -> bool { false }
        /// Insert theme fields before the generic queued defaults, preserving their wire order.
        fn queued_authored(&self, _phase: &mut QueuePhase<'_, '_>, _battle: &mut Map<String, Value>) -> RuleResult { Ok(()) }
        fn queued_after_defaults(&self, _phase: &mut QueuePhase<'_, '_>, _battle: &mut Map<String, Value>) -> RuleResult { Ok(()) }
        fn queued_ready(&self, _phase: &mut QueuePhase<'_, '_>, _pending_index: usize) -> RuleResult { Ok(()) }
        fn after_queue_save(&self, _state: &mut PlayerState, _pkg: &Package, _stage: &str, _squad: &Value, _marker: QueuedMarker) -> RuleResult { Ok(()) }
    }

    pub(super) struct Legacy;
    impl StartRules for Legacy {}
}
pub(in crate::rlv2) mod finish {
    pub(in crate::rlv2) use crate::rlv2::{
        battle::{BattleOutcome, LevelRow, damage::{Damage, Life}, experience::Experience, setup::VictoryRule},
        common::{RunState, run_counter_add},
        scene::{EV_BATTLE_SHOP, EV_SHOP},
    };
    pub(in crate::rlv2) use dtnext_rules_core::prelude::*;

    use crate::rlv2::rogue_1::battle_finish as rogue_1;
    use crate::rlv2::rogue_2::battle_finish as rogue_2;
    use crate::rlv2::rogue_3::battle_finish as rogue_3;
    use crate::rlv2::rogue_4::battle_finish as rogue_4;
    use crate::rlv2::rogue_5::battle_finish as rogue_5;
    use crate::rlv2::rogue_6::battle_finish as rogue_6;
    pub(in crate::rlv2) use {rogue_1::Rogue1, rogue_2::Rogue2, rogue_3::Rogue3, rogue_4::Rogue4, rogue_5::Rogue5, rogue_6::Rogue6};

    #[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    pub(in crate::rlv2) enum Encounter {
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
        pub(in crate::rlv2) fn reward_on_defeat(self) -> bool {
            matches!(self, Self::ChallengeDuel | Self::GroupDuel | Self::PerfectDuel | Self::Sky | Self::CandleTrial)
        }
        pub(in crate::rlv2) fn is_draw(self, outcome: &BattleOutcome) -> bool {
            matches!(self, Self::ChallengeDuel | Self::GroupDuel) && outcome.played_out() && outcome.duel.tied()
        }
    }

    pub(in crate::rlv2) struct EncounterSetup<'a> {
        pub stage: &'a str,
        pub node_index: &'a str,
        pub kind: i64,
        pub zone: i64,
        pub zone_end: bool,
        pub hunt: bool,
    }

    #[derive(serde::Serialize, serde::Deserialize)]
    pub(in crate::rlv2) struct Verdict {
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

    pub(in crate::rlv2) struct FinishInput<'a> {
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
        pub fn reward_seed(&self) -> i64 {
            self.snapshot["rewardSeed"].as_u64().map(|n| n as i64)
                .or_else(|| self.snapshot.field_i64("ts")).unwrap_or(self.now)
        }
        pub fn reward_key(&self) -> &str { super::super::setup::reward_subject(self.snapshot) }
        pub fn record_battle_type(&self, state: &mut PlayerState) {
            if let Some(slot) = self.battle_slot { run_counter_add(state, &["battles", slot], 1); }
        }
        pub fn cleared_slot(&self, r: &Resolution, story_on_loss: bool) -> Option<&'static str> {
            if r.verdict.special != Encounter::Regular || !self.outcome.played_out() { return None; }
            if self.kind == crate::rlv2::event_kind::INCIDENT && (r.victory || story_on_loss) { return Some("normal"); }
            r.victory.then_some(self.battle_slot).flatten()
        }
        pub fn is_nonterminal(&self, result: &Resolution) -> bool {
            !result.verdict.final_battle && !self.zone_end && self.kind & 4 == 0
        }
    }

    pub(in crate::rlv2) struct BattlePhase<'a, 'b, 'p> {
        pub state: &'a mut PlayerState,
        pub pkg: &'a crate::Context<'p>,
        pub battle: &'a FinishInput<'b>,
        pub player: &'a mut Value,
        pub pushes: &'a mut Vec<Value>,
    }

    impl BattlePhase<'_, '_, '_> {
        pub fn discard_shop_loot(&mut self) {
            if let Some(pending) = self.player["pending"].as_array_mut() {
                let parent = self.battle.snapshot.field_str("parentEvent");
                let index = if let Some(parent) = parent {
                    pending.iter().position(|ev| ev["type"] == "BATTLE_SHOP" && ev.field_str("index") == Some(parent))
                } else if matches!(self.battle.kind, EV_BATTLE_SHOP | EV_SHOP) {
                    // Legacy active battle: its unconsumed shelf immediately follows it.
                    pending.iter().position(|ev| ev["type"] == "BATTLE" && ev.field_str("index") == self.battle.event)
                        .and_then(|i| pending.get(i+1).filter(|e| e["type"] == "BATTLE_SHOP").map(|_| i+1))
                } else { None };
                if let Some(i) = index { pending.remove(i); }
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

    pub(in crate::rlv2) struct Resolution {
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
    pub(in crate::rlv2) struct RewardExtras {
        pub groups: Vec<Value>,
        pub currency: i64,
        pub loot: (i64, i64),
    }

    pub(in crate::rlv2) trait FinishRules: Sync {
        fn describe(&self, _state: &mut PlayerState, _pkg: &Package, _b: &EncounterSetup<'_>) -> RuleResult<Verdict> { Ok(Verdict::default()) }
        fn early_damage(&self, _phase: &mut BattlePhase<'_, '_, '_>, _r: &mut Resolution) -> RuleResult { Ok(()) }
        /// Unknown score policies keep their evidenced accounting. A report is an
        /// attempt independently of whether it earns a normal, elite or boss clear.
        fn scored_slot(&self, b: &FinishInput<'_>, _r: &Resolution) -> Option<&'static str> { b.battle_slot }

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

    pub(in crate::rlv2) struct Legacy;
    impl FinishRules for Legacy {
        fn describe(&self, _state: &mut PlayerState, _pkg: &Package, b: &EncounterSetup<'_>) -> RuleResult<Verdict> {
            Ok(Verdict {
                final_battle: b.zone_end || b.kind & 4 != 0,
                rule: VictoryRule::Reported { requires_played_out: false },
                ..Verdict::default()
            })
        }
    }

    pub(in crate::rlv2) fn track_level_ups(state: &mut PlayerState, property: &Value, before: i64) {
        run_counter_add(state, &["levelUps"], (property["level"].as_i64().unwrap_or(before) - before).max(0));
    }

    impl super::super::rewards::RewardRules for Legacy {}
}
pub(in crate::rlv2) use super::outcome::report;
use {finish::FinishRules, start::StartRules};
use super::rewards::RewardRules;

pub(in crate::rlv2) struct BattleRules {
    pub(super) start: &'static dyn StartRules,
    pub(super) finish: &'static dyn FinishRules,
    pub(in crate::rlv2) claim: &'static dyn claim::ClaimRules,
    pub(super) rewards: &'static dyn RewardRules,
    pub(super) report: &'static dyn report::ReportRules,
}

impl BattleRules {
    const fn new<T: FinishRules + RewardRules + claim::ClaimRules + report::ReportRules + 'static>(
        start: &'static dyn StartRules,
        hooks: &'static T,
    ) -> Self {
        Self { start, finish: hooks, claim: hooks, rewards: hooks, report: hooks }
    }

    pub(in crate::rlv2) fn for_theme(theme: &str) -> &'static Self {
        Topic::parse(theme).map_or(&LEGACY, |topic| topic.profile().battle)
    }
}

const LEGACY: BattleRules = BattleRules::new(&start::Legacy, &finish::Legacy);
pub(in crate::rlv2) const ROGUE_1: BattleRules = BattleRules::new(&start::Rogue1, &finish::Rogue1);
pub(in crate::rlv2) const ROGUE_2: BattleRules = BattleRules::new(&start::Rogue2, &finish::Rogue2);
pub(in crate::rlv2) const ROGUE_3: BattleRules = BattleRules::new(&start::Rogue3, &finish::Rogue3);
pub(in crate::rlv2) const ROGUE_4: BattleRules = BattleRules::new(&start::Rogue4, &finish::Rogue4);
pub(in crate::rlv2) const ROGUE_5: BattleRules = BattleRules::new(&start::Rogue5, &finish::Rogue5);
pub(in crate::rlv2) const ROGUE_6: BattleRules = BattleRules::new(&start::Rogue6, &finish::Rogue6);

pub(in crate::rlv2) mod experience {
    use crate::rlv2::{buffs::{EffectQuery, Phase, Stack, View}, development};
    use dtnext_rules_core::prelude::*;

    #[derive(Default)]
    pub(in crate::rlv2) struct Experience {
        pub base: Option<i64>,
        pub bonuses: Vec<i64>,
    }

    /// Keep each paid bonus in source order. Each theme decides which effects are
    /// grouped and which remain independent factors before the final integer floor.
    pub(in crate::rlv2) fn paid(state: &mut PlayerState, pkg: &Package, current: &Value, theme: &str) -> Vec<i64> {
        let unlocked = development::run_nodes(state, theme);
        let id = format!("{theme}_exp");
        View::for_run(pkg, current).with_unlocked(unlocked.as_ref()).paid_growth(Phase::AfterBattle)
            .percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", &id)).collect()
    }

    pub(in crate::rlv2) fn held_experience(pkg: &Package, current: &Value, id: &str) -> Vec<i64> {
        View::for_run(pkg, current).held(Phase::AfterBattle, false)
            .percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", id)).collect()
    }
}
