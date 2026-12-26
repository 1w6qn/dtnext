pub(super) mod combat;
pub(super) mod copper;
pub(crate) mod mechanics;
pub(crate) mod progress;

pub(in crate::rlv2) mod battle_start {
    use crate::rlv2::battle::policy::start::*;
    use crate::rlv2::{portal::sky_battle, rogue_5::{combat, mechanics, progress}};

    pub(in crate::rlv2) struct Rogue5;

    impl StartRules for Rogue5 {
        fn validate_squad(&self, state: &mut PlayerState, squad: &Value) -> RuleResult { mechanics::validate_squad(state, squad) }
        fn after_moved_squad(&self, state: &mut PlayerState, pkg: &Package, _squad: &Value) -> RuleResult {
            progress::update_challenge(state, pkg)
        }
        fn sky_visit(&self, sky: bool, stage: &str) -> bool { sky && stage.starts_with("ro5_sv_") }
        fn before_moved_loadout(&self, p: &mut MovePhase<'_, '_>) {
            if !p.sky { monthly::visit_node(p.state, p.pkg, p.kind); }
        }
        fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
            copper_runes(p.state, p.pkg, p.current, p.fight, &mut loadout.runes)
        }
        fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
            let node = &p.map["zones"][p.fight.zone.to_string()]["nodes"][p.fight.node];
            let battle = &mut p.player["pending"][0]["content"]["battle"];
            if !p.sky_battle && combat::failure_protection(
                p.pkg, p.current, p.fight.stage, p.kind, node.field_bool("zone_end") == Some(true),
            ).is_some() {
                battle["isFailProtect"] = json!(true);
            }
            if p.sky_battle {
                sky_battle::prepare(p.state, &p.fight.zone.to_string(), p.fight.node, p.fight.stage, p.fight.now, battle)?;
            } else {
                battle["enemyHpInfo"] = mechanics::enemy_hp_info(p.state);
            }
            Ok(())
        }
        fn accepts_queued_node(&self, node: &Value) -> bool { mechanics::queued_stage(node["stage"].str_or_empty()) }
        fn queued_authored(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
            battle.insert("enemyHpInfo".into(), mechanics::enemy_hp_info(p.state));
            let mut runes = training_effects::battle_runes(p.state, p.pkg, p.theme, p.fight.zone);
            if let Some(mut current) = p.state.get(&["rlv2", "current"]) {
                copper_runes(p.state, p.pkg, &mut current, p.fight, &mut runes)?;
                let node = &p.map["zones"][p.fight.zone.to_string()]["nodes"][p.fight.node];
                if combat::failure_protection(p.pkg, &current, p.fight.stage, node["type"].i64_or_zero(),
                    node.field_bool("zone_end") == Some(true)).is_some()
                {
                    battle.insert("isFailProtect".into(), json!(true));
                }
            }
            battle.insert("unKeepBuff".into(), json!(runes));
            if mechanics::trial(p.fight.stage) || mechanics::duel(p.fight.stage) {
                battle.insert("isFailProtect".into(), json!(true));
            }
            Ok(())
        }
        fn after_queue_save(&self, state: &mut PlayerState, _pkg: &Package, stage: &str, squad: &Value, _marker: QueuedMarker) -> RuleResult {
            if mechanics::trial(stage) || mechanics::duel(stage) {
                crate::ext::ext_set(state, &["rlv2", "battle", "candleSquad"], json!(mechanics::squad_members(squad)))?;
            }
            Ok(())
        }
    }

    fn copper_runes(state: &mut PlayerState, pkg: &Package, current: &mut Value, fight: &Start<'_>, runes: &mut Vec<Value>) -> RuleResult {
        runes.extend(combat::battle_runes(pkg, current, fight.stage, fight.zone)?);
        if combat::update_copper_owned(pkg, current) {
            state.set_value(&["rlv2", "current", "inventory", "relic"], &current["inventory"]["relic"])?;
        }
        Ok(())
    }
}

pub(in crate::rlv2) mod battle_finish {
    use crate::rlv2::battle::rewards::{RewardPhase, RewardRules};
    use crate::rlv2::{PoolKind, SeededRng, active_pool_config, pool_index, random::keyed, rng_chance, rogue_5::copper};
    use crate::rlv2::battle::policy::finish::*;
    use crate::rlv2::{content::RogueTables, portal::sky_battle, rogue_5::{combat, mechanics, progress}, training};

    pub(in crate::rlv2) struct Rogue5;
    impl FinishRules for Rogue5 {
        fn describe(&self, state: &mut PlayerState, pkg: &Package, b: &FinishInput<'_>) -> RuleResult<Verdict> {
            let ending = training::rogue_5_ending(pkg, b.stage);
            let final_battle = b.zone_end && ending.is_some()
                && !mechanics::continues(&relic_context(state), b.zone);
            let special = if b.stage.starts_with("ro5_sv_") { Encounter::Sky }
                else if mechanics::trial(b.stage) { Encounter::CandleTrial }
                else if mechanics::duel(b.stage) { Encounter::GroupDuel }
                else if b.stage == mechanics::RECALL_STAGE { Encounter::Recall }
                else { Encounter::Regular };
            let mut v = Verdict { ending, final_battle, special, base_award: combat::base_rewards(b.stage, b.zone, b.kind), ..Verdict::default() };
            if special == Encounter::Sky { v.rule = VictoryRule::Perfect; }
            if special == Encounter::GroupDuel { v.rule = VictoryRule::Duel { accept_unreported_perfect: false, require_reported_victory: true }; }
            Ok(v)
        }
        fn early_damage(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution) -> RuleResult {
            let report = p.battle.outcome;
            if !matches!(r.verdict.special, Encounter::CandleTrial | Encounter::GroupDuel | Encounter::Sky) && report.played_out() {
                if let Some(left) = report.hp_left {
                    let life = Life::before(p.player);
                    let loss = life.missing(left);
                    r.deduct(p.player, life, loss);
                }
            }
            Ok(())
        }
        fn after_verdict(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, _perfect: bool) -> RuleResult {
            let b = p.battle;
            if b.outcome.played_out() {
                run_counter_add(p.state, &["enemyEscapes"], b.outcome.leaked_enemies);
                p.deployment_stats(|state, id, count| {
                    if id.starts_with("token_10020_ling_soul") {
                        run_counter_add(state, &["summonDeployments", "char_2023_ling"], count);
                    }
                });
                if r.victory { run_counter_add(p.state, &["wonStages", b.stage], 1); }
            }
            if r.victory { p.record_training_victory()?; }
            if b.outcome.played_out() {
                let mut current = relic_context(p.state);
                let mut changed = combat::record_hp_cost(p.pkg, &mut current, r.damage.hp);
                if r.victory {
                    let battle_id = b.snapshot["battleId"].str_or_empty();
                    let roll = keyed(p.state, &current, "battle", &format!("relic-victory-layer|{battle_id}"));
                    changed |= combat::advance_winning_layers(p.pkg, &mut current, roll);
                } else if !r.protected && !r.verdict.final_battle && !r.verdict.special.reward_on_defeat() {
                    if let Some((slot, hp)) = combat::failure_protection(p.pkg, &current, b.stage, b.kind, b.zone_end) {
                        let before = p.player["property"]["hp"]["current"].i64_or_zero();
                        crate::rlv2::add_hp(p.player, "current", hp);
                        crate::rlv2::clamp_hp_current(p.player);
                        r.hp_gain = p.player["property"]["hp"]["current"].i64_or_zero().saturating_sub(before).max(0);
                        r.protected = true;
                        current["inventory"]["relic"][&slot]["used"] = json!(true);
                        changed = true;
                    }
                }
                if changed { save_inventory_relics(p.state, &current)?; }
                if let Some(detail) = p.pkg.rogue_detail(b.theme) {
                    mechanics::settle_stele(p.state, p.pkg, &detail,
                        b.outcome.rogue_5().is_some_and(|f| f.body_defeated),
                        b.outcome.rogue_5().and_then(|f| f.body_hp), b.now)?;
                }
            }
            if r.victory {
                let chars: &[String] = if r.verdict.special == Encounter::CandleTrial {
                    b.outcome.rogue_5().map_or(&[], |f| f.candle_survivors.as_slice())
                } else if matches!(b.stage, "ro5_duel_3" | "ro5_duel_4") {
                    b.outcome.rogue_5().map_or(&[], |f| f.duel_candle_chars.as_slice())
                } else { &[] };
                let gained = mechanics::apply_battle_candles(p.state, b.snapshot, chars)?;
                combat::advance_battle_layers(p.state, p.pkg, r.verdict.special == Encounter::Sky, gained)?;
            }
            Ok(())
        }
        fn summary_mission(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult<bool> {
            if let Some(missions) = progress::challenge_missions(p.state, p.pkg) { p.player["innerMission"] = missions; }
            Ok(true)
        }
        fn before_player_save(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution) -> RuleResult {
            if r.verdict.special == Encounter::Sky {
                let b = p.battle;
                sky_battle::settle(p.state, b.zone, b.node_index, b.stage,
                    b.outcome.sky().and_then(|f| f.snapshot.as_ref()), b.outcome.sky().and_then(|f| f.counts), r.victory)?;
                if !r.victory { crate::ext::ext_set_i64(p.state, &["rlv2", "run", "sky", "failedBattle"], 1)?; }
            }
            Ok(())
        }
        fn after_reward_commit(&self, state: &mut PlayerState, pkg: &Package) -> RuleResult { progress::update_challenge(state, pkg) }
    }

    impl RewardRules for Rogue5 {
        fn draws_earn_experience(&self) -> bool { true }
        fn experience(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Experience> {
            let b = p.battle;
            let base = p.result.verdict.base_award.map_or(0, |(exp, _)| exp);
            let bonuses = combat::exp_bonus(p.state, p.pkg, &p.current, b.stage, b.kind);
            Ok(Experience { base: Some(combat::apply_bonus(base, &bonuses)), bonuses: Vec::new() })
        }
        fn record_gain(&self, p: &mut RewardPhase<'_, '_, '_>, property: &Value, _earn: &Value) -> RuleResult {
            track_level_ups(p.state, property, p.before_level);
            Ok(())
        }
        fn reward_effects(&self, p: &mut RewardPhase<'_, '_, '_>, earn: &mut Value) -> RuleResult {
            if !p.result.victory { return Ok(()); }
            let current = &mut p.current;
            combat::level_rewards(p.state, p.pkg, current, p.player, p.before_level, p.battle.now)?;
            let before = p.player["property"]["hp"]["current"].i64_or_zero();
            if p.result.verdict.special != Encounter::GroupDuel {
                combat::battle_recovery(p.pkg, current, p.player, earn);
            }
            let after = p.player["property"]["hp"]["current"].i64_or_zero();
            let mut changed = combat::record_hp_cost(p.pkg, current, before.saturating_sub(after));
            combat::settle_battle_loot(p, earn);
            let remaining = p.player["property"]["hp"]["current"].i64_or_zero();
            changed |= combat::record_hp_cost(p.pkg, &mut p.current, after.saturating_sub(remaining));
            if changed { p.state.save_part("inventory", &p.current["inventory"])?; }
            Ok(())
        }
        fn won(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Vec<Value>> {
            let b = p.battle;
            let kind = p.result.verdict.special;
            let gold = p.result.verdict.base_award.map_or(0, |base| base.1);
            let sculpture_deaths = b.outcome.rogue_5().filter(|_| b.outcome.played_out())
                .map_or(0, |facts| facts.sculpture_deaths);
            let battle_id = b.snapshot["battleId"].str_or_empty();
            let sky = kind == Encounter::Sky;
            let mut rewards = if sky {
                crate::rlv2::portal::sky_battle_rewards(p.state, p.detail, &p.current, battle_id)?
            } else { Vec::new() };
            combat::append_gold(p.pkg, &p.current, gold, &mut rewards);
            let group_duel = kind == Encounter::GroupDuel;
            if group_duel {
                rewards.extend(combat::duel_rewards(p, true)?);
            }
            if !sky {
                let roll = keyed(p.state, &p.current, "battle", &format!("battle-reward|{battle_id}"));
                rewards = mechanics::battle_rewards(p.detail, b.stage, roll, rewards);
            }
            let ordinary = !matches!(kind, Encounter::Sky | Encounter::GroupDuel | Encounter::CandleTrial | Encounter::Recall)
                && b.stage != "ro5_dv_5";
            if ordinary {
                crate::rlv2::battle_reward::append_recruit_ticket_rewards(
                    p.state, p.pkg, p.detail, &p.current, b, &mut rewards,
                )?;
                let mut rng = SeededRng::new(keyed(p.state, &p.current, "battle", &format!("battle-copper|{battle_id}")));
                let elite = b.kind & 2 != 0;
                if elite || (b.kind & 1 != 0 && rng_chance(&mut rng, 0.3)) {
                    let roll = keyed(p.state, &p.current, "battle", &format!("battle-copper-choice|{battle_id}"));
                    if let Some((id, _)) = copper::stock_coin_options(p.detail, roll, !elite && b.zone <= 2, 1).pop() {
                        rewards.push(json!({"index": rewards.len(), "done": 0, "items": [{"id": id, "count": 1, "sub": 0}]}));
                    }
                }
                if elite {
                    let pool = mechanics::relic_pool(p.state, p.detail, &p.current, false);
                    let config = active_pool_config(p.state, b.theme)?;
                    if let Some(index) =
                        pool_index(&mut rng, &pool, config.as_ref(), PoolKind::ItemRelic)
                    {
                        let mut items = vec![json!({"id":pool[index],"count":1,"sub":0})];
                        let mut extras = SeededRng::new(keyed(p.state, &p.current, "battle", &format!("clover|{battle_id}")));
                        crate::rlv2::battle::extend_collectible_choices(
                            p.pkg, &p.current, &mut items, pool.iter().map(String::as_str), config.as_ref(), &mut extras,
                        );
                        rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
                    }
                }
            }
            let copper_gift = copper::battle_drops(
                p.pkg, &p.current, &mut rewards, sky || ordinary || group_duel, sculpture_deaths,
            );
            combat::tag_rewards(&mut rewards, &mut p.groups, copper_gift);
            Ok(rewards)
        }
        fn drawn(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Vec<Value>> {
            let mut rewards = Vec::new();
            let gold = p.result.verdict.base_award.map_or(0, |base| base.1);
            combat::append_gold(p.pkg, &p.current, gold, &mut rewards);
            let copper_gift = copper::battle_drops(p.pkg, &p.current, &mut rewards, true, 0);
            rewards.extend(combat::duel_rewards(p, false)?);
            combat::tag_rewards(&mut rewards, &mut p.groups, copper_gift);
            Ok(rewards)
        }
    }
}
