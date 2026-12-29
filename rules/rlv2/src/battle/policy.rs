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
        pub event_index: i64,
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
        fn spent_route_item(&self, _pkg: &Package, _count: i64, _current: &Value, _player: &mut Value) {}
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

    pub(in crate::rlv2) fn relic_context(state: &mut PlayerState) -> Value {
        let mut current = Value::Null;
        current["game"] = state.run_part("game").unwrap_or_default();
        current["inventory"]["relic"] = state.get(&["rlv2", "current", "inventory", "relic"]).unwrap_or_default();
        current
    }

    pub(in crate::rlv2) fn save_inventory_relics(state: &mut PlayerState, current: &Value) -> RuleResult {
        state.set_value_with_delta_root(
            &["rlv2", "current", "inventory"], &["relic"], &current["inventory"]["relic"],
        )?;
        Ok(())
    }

    #[derive(Clone, Copy, Default, PartialEq, Eq)]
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
        pub now: i64,
    }

    impl FinishInput<'_> {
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
        pub fn record_result(&mut self, victory: bool) -> RuleResult {
            use crate::rlv2::event_kind::{BATTLE_NORMAL, BATTLE_ELITE, BATTLE_BOSS, INCIDENT};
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
            use crate::rlv2::battle::setup::FailureProtection;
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
                let mut pending = crate::rlv2::runtime::pending::PendingQueue::take(self.player);
                pending.retain(|event| event["type"] != "BATTLE_SHOP");
                pending.install(self.player);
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

    pub(in crate::rlv2) trait FinishRules: Sync {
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

    pub(in crate::rlv2) struct Legacy;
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
