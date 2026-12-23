mod effects_active;
pub(super) use effects_active::{bands, difficulty};
pub(super) mod battle;
pub(super) mod effects;
pub(super) mod mechanics;
pub(crate) mod opening;
pub(crate) mod progress;
pub(crate) mod relic_archive;
pub(super) mod relic_exchange;
pub(super) mod relics;
pub(super) use relics::reward_pools;
pub(crate) mod scrap;
pub(crate) mod story;

pub(in crate::rlv2) mod battle_start {
    use crate::rlv2::battle::policy::start::*;
    use crate::rlv2::{mercenary, rogue_6::{battle, mechanics, relics, story}};

    pub(in crate::rlv2) struct Rogue6;

    impl StartRules for Rogue6 {
        fn validate_move(&self) -> RuleResult { Err(RuleError::bad_request("黑流树海必须使用网格移动开战")) }
        fn preflight_stage(&self, pkg: &Package, stage: &str, _zone: i64, _current: &Value) -> RuleResult {
            battle::check_stage(pkg, stage)
        }
        fn start_extra(&self, state: &mut PlayerState, pkg: &Package, now: i64, stage: &str, squad: &Value) -> RuleResult<Option<String>> {
            if !mechanics::hunt_waiting(state) { return Ok(None); }
            let id = mechanics::start_hunt(state, now, stage, None)?;
            mercenary::record_squad(state, squad)?;
            battle::prepare(state, pkg, squad)?;
            Ok(Some(id))
        }
        fn queued_marker(&self, state: &mut PlayerState, queued: Option<&str>) -> QueuedMarker {
            let story = queued.is_some() && story::battle_event(state).as_deref() == queued;
            let hunt = story && crate::ext::ext_get(state, relics::HUNT_MARK_EVENT).is_some_and(|index| index.as_str() == queued);
            QueuedMarker { story, hunt }
        }
        fn accepts_queued_node(&self, node: &Value) -> bool { node["type"].as_i64() == Some(262_144) }
        fn queued_authored(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
            if p.fight.stage.starts_with("ro6_duel_") { battle.insert("isFailProtect".into(), json!(true)); }
            Ok(())
        }
        fn after_queue_save(&self, state: &mut PlayerState, pkg: &Package, _stage: &str, squad: &Value, marker: QueuedMarker) -> RuleResult {
            if marker.story { story::battle_started(state)?; }
            if marker.hunt { crate::ext::ext_remove(state, relics::HUNT_MARK_EVENT)?; }
            mercenary::record_squad(state, squad)?;
            battle::prepare(state, pkg, squad)
        }
    }
}

pub(in crate::rlv2) mod battle_finish {
    use crate::rlv2::battle::rewards::{RewardRequest, RewardRules};
    use crate::rlv2::battle::policy::finish::*;
    use crate::rlv2::{
        add_hp, clamp_hp_current, battle::experience, map, mercenary, portal,
        rogue_6::{bands, battle, difficulty, mechanics, relic_archive, relics::{self, triggers}, reward_pools, scrap, story},
    };

    pub(in crate::rlv2) struct Rogue6;
    impl FinishRules for Rogue6 {
        fn describe(&self, state: &mut PlayerState, pkg: &Package, b: &EncounterSetup<'_>) -> RuleResult<Verdict> {
            let current = state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
            let ending = story::stage_ending(pkg, b.stage, b.zone, &current).map(str::to_owned);
            let island = !b.hunt && story::is_island(state, &b.zone.to_string(), b.node_index);
            let mut v = Verdict { final_battle: ending.is_some(), ending, island, ..Verdict::default() };
            if b.stage.starts_with("ro6_duel_") {
                v.special = Encounter::PerfectDuel;
                v.rule = VictoryRule::Perfect;
            }
            Ok(v)
        }
        fn scored_slot(&self, _: &FinishInput<'_>, _: &Resolution) -> Option<&'static str> { None }
        fn after_attempt(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution) -> RuleResult<bool> {
            let b = p.battle;
            let report = b.outcome;
            let mut current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
            let duel = r.verdict.special == Encounter::PerfectDuel;
            if !duel && report.played_out() {
                let dog_exits = report.rogue_6().map_or(0, |f| f.dog_exits);
                if dog_exits > 0 {
                    let before = current["module"]["gridZone"]["stepRemain"].clone();
                    difficulty::apply_battle_ap_penalty(p.pkg, &mut current, dog_exits);
                    let after = &current["module"]["gridZone"]["stepRemain"];
                    if *after != before { p.state.set_value(&["rlv2", "current", "module", "gridZone", "stepRemain"], after)?; }
                }
            }
            let mut observed_hp_loss = None;
            if !duel && report.played_out() {
                if let Some(left) = report.hp_left {
                    let life = Life::at_start(p.battle.snapshot, p.player);
                    r.damage = life.split(life.missing(left));
                    r.damage.apply(p.player);
                    observed_hp_loss = Some(r.damage.hp);
                } else if report.perfect() { observed_hp_loss = Some(0); }
                let extra = scrap::apply_leak_penalty(&current, p.player, report.leaked_enemies);
                r.damage.add(extra);
                observed_hp_loss = observed_hp_loss.map(|loss| loss.saturating_add(extra.1));
            }
            if r.damage.hp > 0 && p.player["property"]["hp"]["current"].as_i64() == Some(0) { r.victory = false; }
            if report.played_out() {
                relic_archive::record_battle(p.state, p.pkg, &current, b.snapshot, b.stage, r.victory, observed_hp_loss)?;
            }
            r.vehicle_run = Some(current);
            Ok(false)
        }
        fn after_verdict(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, perfect: bool) -> RuleResult {
            let b = p.battle;
            apply_vehicle_and_shop(p, r, perfect)?;
            p.deployment_stats(|_, _, _| {});
            if r.victory {
                run_counter_add(p.state, &["wonStages", b.stage], 1);
                if b.kind == 134_217_728 { run_counter_add(p.state, &["visitedNodeTypes", "BATTLE_SAVAGE"], 1); }
            }
            if let Some(facts) = b.outcome.rogue_6().filter(|_| b.outcome.played_out()) {
                p.pushes.extend(story::after_battle(p.state, p.pkg, p.player, b.stage, r.verdict.island, r.victory, &facts.ending, b.now)?);
            }
            if r.victory {
                if !matches!(b.stage, "ro6_b_5" | "ro6_b_5_b") { b.record_battle_type(p.state); }
                p.record_training_victory()?;
            }
            apply_relic_layers(p, r, perfect)?;
            if b.hunt {
                p.pushes.extend(mechanics::finish_hunt(p.state, p.pkg, p.player, r.victory, b.now)?);
            }
            if r.victory && !b.hunt && b.outcome.played_out() {
                let wandering = portal::is_wandering_resident(p.state, b.zone, b.node_index);
                p.pushes.extend(portal::settle_resident_victory(p.state, p.pkg, b.zone, b.node_index)?);
                if !wandering {
                    p.pushes.extend(mechanics::clear_weather(p.state, p.pkg, b.zone, b.node_index, battle_receipt(b)?, b.now)?);
                }
            }
            Ok(())
        }
        fn recovery(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution) -> RuleResult<i64> {
            let b = p.battle;
            let flag = ["rlv2", "run", "battleFailProtected"];
            if r.victory || !b.outcome.played_out() || !b.is_nonterminal(r)
                || r.verdict.special == Encounter::PerfectDuel || b.hunt
                || crate::ext::ext_get_i64(p.state, &flag).unwrap_or(0) != 0
                || !p.state.get(&["rlv2", "current"]).is_some_and(|current| !relics::buffs(p.pkg, &current, "battle_fail_protect").is_empty()) {
                return Ok(0);
            }
            let before = p.player["property"]["hp"]["current"].i64_or_zero();
            add_hp(p.player, "current", 1);
            clamp_hp_current(p.player);
            let after = p.player["property"]["hp"]["current"].as_i64().unwrap_or(before);
            if after > before {
                crate::ext::ext_set_i64(p.state, &flag, 1)?;
                if let Some(mut current) = p.state.get(&["rlv2", "current"]) {
                    relics::mark_used(&mut current, "rogue_6_relic_legacy_94");
                    p.state.set_value(&["rlv2", "current", "inventory", "relic"], current["inventory"]["relic"].take())?;
                }
            }
            Ok((after - before).max(0))
        }
        fn prepare_award(&self, _b: &FinishInput<'_>, r: &mut Resolution) -> RuleResult {
            // This is an explicit no-grant until the authored base award is known.
            // None would instead activate the generic legacy EXP amount.
            if r.victory { r.verdict.base_award = Some((0, 0)); }
            Ok(())
        }
        fn experience(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, _perfect: bool) -> RuleResult<Experience> {
            let b = p.battle;
            let mut bonuses = Vec::new();
            if let Some(current) = p.state.get(&["rlv2", "current"]) {
                bonuses.extend(experience::paid(p.state, p.pkg, &current, b.theme));
                bonuses.extend(relics::reward_bonus(p.pkg, &current, "rogue_6_exp"));
            }
            Ok(Experience { base: r.verdict.base_award.map(|(exp, _)| exp), bonuses })
        }
        fn record_gain(&self, p: &mut BattlePhase<'_, '_, '_>, property: &Value, earn: &Value, before: i64) -> RuleResult {
            track_level_ups(p.state, property, before);
            run_counter_add(p.state, &["hopeGained"], earn["populationMax"].i64_or_zero());
            relic_archive::record_max(p.state, "maxCapacity", property["capacity"].i64_or_zero())
        }
        fn apply_gain(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, property: &mut Value, earn: &mut Value, _perfect: bool) -> RuleResult {
            if (r.victory || r.verdict.special == Encounter::PerfectDuel || r.recovered > 0) && p.battle.outcome.played_out() {
                if let Some(current) = p.state.get(&["rlv2", "current"]) { bands::command_recovery(p.pkg, &current, property, earn); }
            }
            Ok(())
        }
        fn reward_effects(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &Resolution, _detail: &Record<'_>, _earn: &mut Value, before: i64, _perfect: bool) -> RuleResult<RewardExtras> {
            if let Some(current) = p.state.get(&["rlv2", "current"]) { triggers::level_rewards(p.pkg, &current, p.player, before); }
            Ok(RewardExtras::default())
        }
        fn reward_currency(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution) -> i64 {
            let gold = r.verdict.base_award.map_or(0, |(_, gold)| gold);
            if r.victory { p.state.get(&["rlv2", "current"]).map_or(gold, |current| triggers::battle_gold(p.state, p.pkg, &current, gold)) } else { gold }
        }
        fn before_player_save(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution) -> RuleResult {
            if r.verdict.special == Encounter::PerfectDuel { portal::finish_duel_node(p.state, p.battle.zone, p.battle.node_index)?; }
            Ok(())
        }
    }

    fn battle_receipt<'a>(battle: &FinishInput<'a>) -> RuleResult<&'a str> {
        battle.event.filter(|id| !id.is_empty())
            .or_else(|| battle.snapshot["battleId"].as_str().filter(|id| !id.is_empty()))
            .or_internal("缺少已受理的黑流战斗事件编号")
    }

    fn apply_vehicle_and_shop(p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, perfect: bool) -> RuleResult {
        if let Some(mut current) = r.vehicle_run.take() {
            let b = p.battle;
            if matches!(b.kind, EV_BATTLE_SHOP | EV_SHOP) && map::shop_stages(&crate::rlv2::catalog::loaded(p.pkg)?.columns, b.theme).is_some_and(|stages| stages.contains(&b.stage)) {
                battle::settle_shop_loot(p.player, b.outcome)?;
                battle::close_shop(p.state, &current, &b.zone.to_string(), b.node_index, r.victory)?;
            }
            if b.outcome.played_out() {
                p.pushes.extend(scrap::on_battle(p.pkg, &mut current, perfect)?);
            }
            scrap::save(p.state, &current)?;
            if let Some(leave) = mercenary::retire(p.state, b.snapshot)? { p.pushes.push(leave); }
            if r.verdict.special == Encounter::PerfectDuel && r.victory {
                let deployed = b.outcome.deployments.keys().cloned().collect();
                battle::lock_deployed(p.state, p.pkg, b.snapshot, &deployed)?;
            }
        }
        Ok(())
    }

    fn apply_relic_layers(p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, perfect: bool) -> RuleResult {
        let b = p.battle;
        if b.outcome.played_out() {
            let mut current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
            let before = current["inventory"].clone();
            p.pushes.extend(triggers::battle_layers(p.state, p.pkg, &mut current, p.player, b.stage,
                b.reward_seed(), r.victory, perfect, b.hunt,
                b.outcome.rogue_6().map_or(0, |f| f.artifact_kills), b.now)?);
            if current["inventory"] != before { p.state.save_part(crate::rlv2::common::RunSection::Inventory, current["inventory"].take())?; }
        }
        Ok(())
    }

    impl RewardRules for Rogue6 {
        fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
            let b = p.battle;
            let (state, pkg, detail, stage, now, gold) = (p.state, p.pkg, p.detail, b.stage, b.reward_seed(), p.extras.currency);
            let (hunt, zone, node_type, snapshot, island) = (b.hunt, b.zone, b.kind, b.snapshot, p.result.verdict.island);
            let receipt = battle_receipt(b)?;
            let stage_source = format!("base-stage:{stage}");
            reward_pools::defer(state, "battle", receipt, &stage_source, "stage_base_exp", None)?;
            reward_pools::defer(state, "battle", receipt, &stage_source, "stage_base_gold", None)?;
            if hunt && !b.hunt_boss {
                let mut rewards = mechanics::hunt_reward(detail, now, stage);
                if gold > 0 {
                    rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":"rogue_6_gold","count":gold,"sub":0}]}));
                }
                return Ok(rewards);
            }
            let scrap_source = match (stage.starts_with("ro6_n_"), hunt, zone, node_type) {
                (true, false, _, 1) => Some("node_battle_normal_scrap"),
                (true, false, _, 2) => Some("node_battle_elite_scrap"),
                (_, false, 1002, 4) => Some("node_battle_boss_scrap"),
                _ => None,
            }
            .filter(|_| !stage.contains("_dlc"));
            reward_pools::defer(
                state, "battle", receipt, "base-scrap",
                scrap_source.unwrap_or("battle_scrap_unclassified"), None,
            )?;
            let mut rewards = Vec::new();
            let battle_id = b.reward_key();
            bands::ordinary_battle_rewards(
                detail,
                stage,
                gold,
                now,
                battle_id,
                &mut rewards,
            );
            if let Some(current) = state.get(&["rlv2", "current"]) {
                let hunt_mark = relics::HUNT_MARK;
                if snapshot["huntMark"].as_bool() == Some(true) && !crate::rlv2::has_relic(&current, hunt_mark) {
                    rewards.push(json!({"index":rewards.len(),"done":0,"items":[{"id":hunt_mark,"count":1,"sub":0}]}));
                }
                triggers::battle_drops(
                    state,
                    pkg,
                    detail,
                    &current,
                    snapshot,
                    stage,
                    node_type,
                    zone,
                    now,
                    receipt,
                    &mut rewards,
                )?;
                bands::note_geology_reward_modifier(state, pkg, &current, receipt)?;
            }
            if !hunt {
                story::extra_battle_reward(
                    state,
                    detail,
                    stage,
                    island,
                    now,
                    battle_id,
                    &mut rewards,
                );
            }
            if snapshot["fertileHope"].as_bool() == Some(true) {
                // The weather describes a random scrap, not a uniform pool or an exact count.
                reward_pools::defer(state, "battle", receipt, "fertile-hope", "fertile_hope_scrap", None)?;
            }
            Ok(rewards)
        }
    }
}
