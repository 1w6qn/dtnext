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
    use crate::rlv2::battle::rewards::{RewardRequest, RewardRules};
    use crate::rlv2::{PoolKind, SeededRng, active_pool_config, pool_index, rng_chance, seed, rogue_5::copper};
    use crate::rlv2::battle::policy::finish::*;
    use crate::rlv2::{content::RogueTables, portal::sky_battle, push, rogue_5::{combat, mechanics, progress}, training};

    pub(in crate::rlv2) struct Rogue5;
    impl FinishRules for Rogue5 {
        fn describe(&self, state: &mut PlayerState, pkg: &Package, b: &EncounterSetup<'_>) -> RuleResult<Verdict> {
            let ending = training::rogue_5_ending(pkg, b.stage);
            let final_battle = b.zone_end && ending.is_some()
                && state.get(&["rlv2", "current"]).is_none_or(|current| !mechanics::continues(&current, b.zone));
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
                    let life = Life::at_start(p.battle.snapshot, p.player);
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
                if let Some(mut current) = p.state.get(&["rlv2", "current"]) {
                    let mut changed = combat::record_hp_cost(p.pkg, &mut current, r.damage.hp);
                    if r.victory {
                        changed |= combat::advance_winning_layers(p.pkg, &mut current,
                            b.reward_key(), b.reward_seed());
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
                    if changed { p.state.save_part(crate::rlv2::common::RunSection::Inventory, &current["inventory"])?; }
                }
                if let Some(detail) = p.pkg.rogue_detail(b.theme) {
                    mechanics::settle_stele(p.state, p.pkg, &detail, p.player, p.pushes,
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
        fn draws_earn_experience(&self) -> bool { true }
        fn experience(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, _perfect: bool) -> RuleResult<Experience> {
            let b = p.battle;
            let base = r.verdict.base_award.map_or(0, |(exp, _)| exp);
            let bonuses = p.state.get(&["rlv2", "current"]).as_ref().map_or_else(Vec::new, |current| {
                combat::exp_bonus(p.state, p.pkg, current, b.stage, b.kind)
            });
            Ok(Experience { base: Some(combat::apply_bonus(base, &bonuses)), bonuses: Vec::new() })
        }
        fn record_gain(&self, p: &mut BattlePhase<'_, '_, '_>, property: &Value, _earn: &Value, before: i64) -> RuleResult {
            track_level_ups(p.state, property, before);
            Ok(())
        }
        fn reward_effects(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, _detail: &Record<'_>, earn: &mut Value, before: i64, _perfect: bool) -> RuleResult<RewardExtras> {
            let mut extra = RewardExtras::default();
            if r.victory {
                if let Some(mut current) = p.state.get(&["rlv2", "current"]) {
                    combat::level_rewards(p.state, p.pkg, &mut current, p.player, before, p.battle.now)?;
                    let before = p.player["property"]["hp"]["current"].i64_or_zero();
                    if r.verdict.special != Encounter::GroupDuel { combat::battle_recovery(p.pkg, &current, p.player, earn); }
                    let after = p.player["property"]["hp"]["current"].i64_or_zero();
                    let mut changed = combat::record_hp_cost(p.pkg, &mut current, before.saturating_sub(after));
                    let (loot, sculpture_damage) = combat::settle_battle_loot(p.state, p.pkg, &current, p.battle.outcome, p.player, earn);
                    let remaining = p.player["property"]["hp"]["current"].i64_or_zero();
                    changed |= combat::record_hp_cost(p.pkg, &mut current, after.saturating_sub(remaining));
                    if changed { p.state.save_part(crate::rlv2::common::RunSection::Inventory, &current["inventory"])?; }
                    extra.loot = loot;
                    if sculpture_damage { p.pushes.push(push::empty("rlv2BattleEventSimpleEvilTemple")); }
                }
            }
            Ok(extra)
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
        fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
            let b = p.battle;
            let (state, pkg, detail, stage, now, snapshot) = (p.state, p.pkg, p.detail, b.stage, b.reward_seed(), b.snapshot);
            let (outcome, zone, node_type, theme) = (b.outcome, b.zone, b.kind, b.theme);
            let kind = p.result.verdict.special;
            let base_award = p.result.verdict.base_award;
            let loot = p.extras.loot;
            let sculpture_deaths = outcome.rogue_5().filter(|_| outcome.played_out())
                .map_or(0, |facts| facts.sculpture_deaths);
            if kind == Encounter::Sky {
                let current = state
                    .get(&["rlv2", "current"])
                    .or_internal("岁兽残识对局缺失")?;
                let mut rewards = crate::rlv2::portal::sky_battle_rewards(
                    state,
                    detail,
                    &current,
                    now,
                    b.reward_key(),
                )?;
                combat::append_gold(
                    pkg,
                    &current,
                    base_award.map_or(0, |base| base.1),
                    &mut rewards,
                );
                let copper_gift = copper::battle_drops(pkg, &current, &mut rewards, true, sculpture_deaths);
                combat::tag_rewards(&mut rewards, loot, copper_gift);
                return Ok(rewards);
            }
            let group_duel = kind == Encounter::GroupDuel;
            let candle_trial = kind == Encounter::CandleTrial;
            let recall = kind == Encounter::Recall;
            let mut rewards = Vec::new();
            if let Some(current) = state.get(&["rlv2", "current"]) {
                combat::append_gold(
                    pkg,
                    &current,
                    base_award.map_or(0, |base| base.1),
                    &mut rewards,
                );
                if group_duel {
                    rewards.extend(combat::duel_rewards(
                        state,
                        pkg,
                        detail,
                        snapshot,
                        outcome.duel.group,
                        true,
                        now,
                    )?);
                }
            }
            let mut rewards = mechanics::battle_rewards(
                detail,
                stage,
                now,
                b.reward_key(),
                rewards,
            );
            let ordinary = !group_duel && !candle_trial && !recall && stage != "ro5_dv_5";
            if ordinary {
                crate::rlv2::battle_reward::append_recruit_ticket_rewards(
                    state,
                    pkg,
                    detail,
                    theme,
                    now,
                    b.reward_key(),
                    &mut rewards,
                )?;
                let key = format!("battle-copper|{}", b.reward_key());
                let mut rng = SeededRng::new(seed(now, theme, &key));
                let elite = node_type & 2 != 0;
                if elite || (node_type & 1 != 0 && rng_chance(&mut rng, 0.3)) {
                    if let Some((id, _)) =
                        copper::stock_coin(detail, now, &key, !elite && zone <= 2)
                    {
                        rewards.push(json!({"index": rewards.len(), "done": 0, "items": [{"id": id, "count": 1, "sub": 0}]}));
                    }
                }
                if elite {
                    let current = state
                        .get(&["rlv2", "current"])
                        .or_internal("界园对局缺失")?;
                    let pool = mechanics::relic_pool(state, detail, &current, false);
                    let config = active_pool_config(state, theme)?;
                    if let Some(index) =
                        pool_index(&mut rng, &pool, config.as_ref(), PoolKind::ItemRelic)
                    {
                        let mut items = vec![json!({"id":pool[index],"count":1,"sub":0})];
                        let mut extras = SeededRng::new(seed(now, theme, &format!("clover|{}", b.reward_key())));
                        crate::rlv2::battle::extend_collectible_choices(
                            pkg, &current, &mut items, pool.iter().map(String::as_str), config.as_ref(), &mut extras,
                        );
                        rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
                    }
                }
            }
            let copper_gift = state.get(&["rlv2", "current"]).and_then(|current| {
                copper::battle_drops(pkg, &current, &mut rewards, ordinary || group_duel, sculpture_deaths)
            });
            combat::tag_rewards(&mut rewards, loot, copper_gift);
            Ok(rewards)
        }
        fn drawn(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
            let (state, pkg, detail, snapshot, outcome, now) = (p.state, p.pkg, p.detail, p.battle.snapshot, p.battle.outcome, p.battle.reward_seed());
            let base_award = p.result.verdict.base_award;
            let mut rewards = Vec::new();
            let copper_gift = if let Some(current) = state.get(&["rlv2", "current"]) {
                combat::append_gold(
                    pkg,
                    &current,
                    base_award.map_or(0, |base| base.1),
                    &mut rewards,
                );
                copper::battle_drops(pkg, &current, &mut rewards, true, 0)
            } else {
                None
            };
            rewards.extend(combat::duel_rewards(
                state,
                pkg,
                detail,
                snapshot,
                outcome.duel.group,
                false,
                now,
            )?);
            combat::tag_rewards(&mut rewards, (0, 0), copper_gift);
            Ok(rewards)
        }
    }
}
