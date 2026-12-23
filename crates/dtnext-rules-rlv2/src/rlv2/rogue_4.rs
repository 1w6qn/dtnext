pub(super) mod challenge;
pub(super) mod era;
pub(super) mod mechanics;
pub(crate) mod progress;
pub(super) use upgrade::refresh;
pub(super) mod relics;
pub(crate) mod rescue;
pub(crate) mod story;
pub(super) mod upgrade;
pub(super) mod weights;
pub(super) mod wish;

pub(in crate::rlv2) mod battle_start {
    use crate::rlv2::battle::policy::start::*;
    use crate::rlv2::rogue_4::{challenge, era, mechanics, refresh, relics, rescue};

    pub(in crate::rlv2) struct Rogue4;

    impl StartRules for Rogue4 {
        fn landed_property(&self, current: &Value, player: &mut Value) {
            player["property"] = current["player"]["property"].clone();
        }
        fn node_entry(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
            relics::node_rewards(p.state, p.pkg, p.detail, p.current, p.player, p.kind, p.fight.now, p.fight.scope.reward(p.fight.stage, "node"))?;
            challenge::after_node(p.state, p.pkg, p.current, p.player, p.kind, p.fight.now)
        }
        fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
            loadout.runes.extend(mechanics::development_runes(p.state, p.pkg));
            loadout.runes.extend(node_runes(p.pkg, p.current, p.fight.zone));
            Ok(())
        }
        fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
            let zone_key = p.fight.zone.to_string();
            let boxes = boxes(p.pkg, p.detail, p.current, p.fight)?;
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
            node["stage"] == rescue::TERMINAL_STAGE || node["type"].as_i64() == Some(262_144)
        }
        fn queued_authored(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
            let node = &p.map["zones"][p.fight.zone.to_string()]["nodes"][p.fight.node];
            let mut runes = mechanics::development_runes(p.state, p.pkg);
            if let Some(current) = p.state.get(&["rlv2", "current"]) {
                runes.extend(node_runes(p.pkg, &current, p.fight.zone));
                let boxes = boxes(p.pkg, p.detail, &current, p.fight)?;
                if challenge::id(&current) == Some(12) { battle.insert("chestCnt".into(), json!(chest_count(&boxes))); }
                battle.insert("boxInfo".into(), boxes);
                let protect = rescue::protection(p.pkg, p.detail, &current, p.fight.zone, node, p.fight.stage).is_some();
                battle.insert("isFailProtect".into(), json!(protect));
            }
            battle.insert("unKeepBuff".into(), json!(runes));
            if node["type"].as_i64() == Some(262_144) { battle.insert("isFailProtect".into(), json!(true)); }
            Ok(())
        }
    }

    fn node_runes(pkg: &Package, current: &Value, zone: i64) -> Vec<Value> {
        let mut runes = era::battle_runes(pkg, current, zone);
        runes.extend(challenge::battle_runes(current, zone));
        runes
    }

    fn boxes(pkg: &Package, detail: &Record<'_>, current: &Value, fight: &Start<'_>) -> RuleResult<Value> {
        relics::battle_boxes(pkg, detail, current, fight.stage, fight.scope.battle(fight.stage, "chests"))
    }
}

pub(in crate::rlv2) mod battle_finish {
    use crate::rlv2::battle::rewards::{RewardRequest, RewardRules};
    use crate::rlv2::battle::policy::finish::*;
    use crate::rlv2::{content::RogueTables, rogue_4::{challenge, era, mechanics, relics, rescue, story}};

    pub(in crate::rlv2) struct Rogue4;
    impl FinishRules for Rogue4 {
        fn scored_slot(&self, b: &FinishInput<'_>, r: &Resolution) -> Option<&'static str> {
            b.cleared_slot(r, false)
        }
        fn describe(&self, state: &mut PlayerState, _pkg: &Package, b: &EncounterSetup<'_>) -> RuleResult<Verdict> {
            let ending = state.get(&["rlv2", "current"])
                .and_then(|current| story::stage_ending(&current, b.zone, b.stage)).map(str::to_owned);
            let terminal_defeat = b.stage == rescue::TERMINAL_STAGE
                && state.get(&["rlv2", "current", "map", "zones", &b.zone.to_string(), "id"]).is_some_and(|zone| zone == rescue::TERMINAL_ZONE);
            let mut verdict = Verdict { final_battle: terminal_defeat || ending.is_some(), ending, terminal_defeat, ..Verdict::default() };
            if b.kind == 262_144 {
                verdict.special = Encounter::ChallengeDuel;
                verdict.rule = VictoryRule::Duel { accept_unreported_perfect: true, require_reported_victory: false };
            }
            Ok(verdict)
        }
        fn early_damage(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution) -> RuleResult {
            let report = p.battle.outcome;
            if r.verdict.special != Encounter::ChallengeDuel && report.played_out() {
                let life = Life::at_start(p.battle.snapshot, p.player);
                // HP encodes objective values; escaped enemies are separately recorded for missions.
                let loss = report.hp_left.map_or_else(|| report.rogue_4().map_or(0, |f| f.exit_damage), |left| life.missing(left));
                r.deduct(p.player, life, loss);
            }
            if r.verdict.terminal_defeat {
                r.victory = false;
                rescue::mark_terminal_defeat(p.state)?;
            }
            Ok(())
        }
        fn after_verdict(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, _perfect: bool) -> RuleResult {
            if p.battle.outcome.played_out() {
                p.deployment_stats(|_, _, _| {});
                if r.victory { run_counter_add(p.state, &["wonStages", p.battle.stage], 1); }
                run_counter_add(p.state, &["sarkaz", "enemyEscape"], p.battle.outcome.leaked_enemies);
            }
            Ok(())
        }
        fn recovery(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution) -> RuleResult<i64> {
            let b = p.battle;
            if !r.victory && !r.verdict.final_battle && b.outcome.played_out() {
                if let (Some(node), Some(detail)) = (b.node, p.pkg.rogue_detail(b.theme)) {
                    let current = mechanics::current(p.state)?;
                    if let Some(protection) = rescue::protection(p.pkg, &detail, &current, b.zone, node, b.stage) {
                        return protection.consume(p.state, p.player, b.zone, b.node_index);
                    }
                }
            }
            Ok(0)
        }
        fn experience(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &Resolution, _perfect: bool) -> RuleResult<Experience> {
            let current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
            let inspiration_node = if p.battle.outcome.played_out() { p.battle.kind } else { 0 };
            let mut bonuses = vec![mechanics::battle_exp_bonus(p.state, p.pkg, &current, inspiration_node)];
            bonuses.extend(relics::battle_exp_bonus(p.pkg, &current));
            Ok(Experience { base: Some(mechanics::battle_exp(p.battle.stage)), bonuses })
        }
        fn record_gain(&self, p: &mut BattlePhase<'_, '_, '_>, property: &Value, _earn: &Value, before: i64) -> RuleResult {
            track_level_ups(p.state, property, before);
            Ok(())
        }
        fn reward_effects(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, detail: &Record<'_>, _earn: &mut Value, before: i64, perfect: bool) -> RuleResult<RewardExtras> {
            let b = p.battle;
            let mut current = mechanics::current(p.state)?;
            let level = p.player["property"]["level"].as_i64().unwrap_or(before);
            let battle_id = b.reward_key();
            let draw = r.verdict.special.is_draw(b.outcome);
            let groups = if r.victory || draw {
                let bonus = if perfect && !draw {
                    use crate::rlv2::development::effects::{self, Effect};
                    effects::run(p.state, p.pkg, b.theme, Effect::PerfectFragment)
                } else { 0 };
                mechanics::battle_rewards(p.pkg, &current, b.reward_seed(), battle_id, b.kind, b.outcome, draw, perfect, bonus)?
            } else { Vec::new() };
            relics::battle_finished(p.state, p.pkg, detail, &mut current, p.player, b.stage, b.kind, r.victory, perfect, b.outcome, before, level, b.now, b.reward_seed())?;
            mechanics::finish_battle(p.pkg, &mut current, before, level);
            // This is the continuing reward path, including a played-out rescued defeat.
            if b.outcome.played_out() {
                era::extend(&mut current, b.outcome.rogue_4().map_or(0, |f| f.maze_exits));
            }
            if r.victory {
                if b.outcome.enemy_kills.get("enemy_2091_skzgds").copied().unwrap_or(0) > 0 {
                    p.pushes.extend(era::start_prosperity(p.state, p.pkg, &mut current, b.now)?);
                }
                p.pushes.extend(story::battle_story(p.state, p.pkg, &mut current, detail, p.player, b.stage, b.outcome, b.now)?);
            }
            for section in ["inventory", "module", "troop", "buff", "map"] {
                if !current[section].is_null() { p.state.set_value(&["rlv2", "current", section], current[section].take())?; }
            }
            Ok(RewardExtras { groups, ..RewardExtras::default() })
        }
        fn summary_mission(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution) -> RuleResult<bool> {
            if p.state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() == Some("CHALLENGE") {
                // The current final encounter supplies the ending; the previous brief is stale.
                let current = mechanics::current(p.state)?;
                let cleared = r.verdict.ending.as_deref().filter(|_| r.victory);
                p.player["innerMission"] = challenge::tasks(p.state, p.pkg, &current, cleared)?;
            }
            Ok(true)
        }
        fn before_player_save(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult {
            if p.battle.outcome.played_out() {
                let path = ["rlv2", "current", "module", "fragment", "currInspiration"];
                if p.state.get(&path).as_ref().and_then(|row| row.field_str("id"))
                    .is_some_and(|id| relics::applicable_inspiration(p.pkg, id, p.battle.kind).is_some())
                {
                    p.state.set_value(&path, Value::Null)?;
                }
            }
            Ok(())
        }
        fn after_reward_commit(&self, state: &mut PlayerState, pkg: &Package) -> RuleResult { challenge::update(state, pkg) }
    }

    impl RewardRules for Rogue4 {
        fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
            let mut groups = p.extras.groups;
            let b = p.battle;
            crate::rlv2::battle_reward::append_recruit_ticket_rewards(
                p.state, p.pkg, p.detail, b.theme, b.reward_seed(), b.reward_key(), &mut groups,
            )?;
            Ok(groups)
        }
        fn drawn(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> { Ok(p.extras.groups) }
    }
}
