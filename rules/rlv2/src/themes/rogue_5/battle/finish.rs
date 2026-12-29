use crate::battle::rewards::{RewardPhase, RewardRules};
use crate::{PoolKind, SeededRng, active_pool_config, pool_index, random::keyed, rng_chance, rogue_5::copper};
use crate::battle::policy::finish::*;
use crate::{portal::sky_battle, rogue_5::{battle, mechanics, progress}, training};

pub(crate) struct Rogue5;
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
        let mut v = Verdict { ending, final_battle, special, base_award: battle::base_rewards(b.stage, b.zone, b.kind), ..Verdict::default() };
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
        if r.victory { p.record_training_victory()?; }
        if b.outcome.played_out() {
            let mut current = relic_context(p.state);
            let mut changed = battle::record_hp_cost(p.pkg, &mut current, r.damage.hp);
            if r.victory {
                let battle_id = b.snapshot["battleId"].str_or_empty();
                let roll = keyed(p.state, &current, "battle", &format!("relic-victory-layer|{battle_id}"));
                changed |= battle::advance_winning_layers(p.pkg, &mut current, roll);
            } else if !r.protected && !r.verdict.final_battle && !r.verdict.special.reward_on_defeat() {
                if let Some((slot, hp)) = battle::failure_protection(p.pkg, &current, b.stage, b.kind, b.zone_end) {
                    let before = p.player["property"]["hp"]["current"].i64_or_zero();
                    crate::add_hp(p.player, "current", hp);
                    crate::clamp_hp_current(p.player);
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
            battle::advance_battle_layers(p.state, p.pkg, r.verdict.special == Encounter::Sky, gained)?;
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
        let bonuses = battle::exp_bonus(p.state, p.pkg, &p.current, b.stage, b.kind);
        Ok(Experience { base: Some(battle::apply_bonus(base, &bonuses)), bonuses: Vec::new() })
    }
    fn reward_effects(&self, p: &mut RewardPhase<'_, '_, '_>, earn: &mut Value) -> RuleResult {
        if !p.result.victory { return Ok(()); }
        let current = &mut p.current;
        battle::level_rewards(p.state, p.pkg, current, p.player, p.before_level, p.battle.now)?;
        let before = p.player["property"]["hp"]["current"].i64_or_zero();
        if p.result.verdict.special != Encounter::GroupDuel {
            battle::battle_recovery(p.state, p.pkg, current, p.player, earn);
        }
        let after = p.player["property"]["hp"]["current"].i64_or_zero();
        let mut changed = battle::record_hp_cost(p.pkg, current, before.saturating_sub(after));
        battle::settle_battle_loot(p, earn);
        let remaining = p.player["property"]["hp"]["current"].i64_or_zero();
        changed |= battle::record_hp_cost(p.pkg, &mut p.current, after.saturating_sub(remaining));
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
            crate::portal::sky_battle_rewards(p.state, p.detail, &p.current, battle_id)?
        } else { Vec::new() };
        battle::append_gold(p.pkg, &p.current, gold, &mut rewards);
        let group_duel = kind == Encounter::GroupDuel;
        if group_duel {
            rewards.extend(battle::duel_rewards(p, true)?);
        }
        if !sky {
            let roll = keyed(p.state, &p.current, "battle", &format!("battle-reward|{battle_id}"));
            rewards = mechanics::battle_rewards(p.detail, b.stage, roll, rewards);
        }
        let ordinary = !matches!(kind, Encounter::Sky | Encounter::GroupDuel | Encounter::CandleTrial | Encounter::Recall)
            && b.stage != "ro5_dv_5";
        if ordinary {
            crate::battle_reward::append_recruit_ticket_rewards(
                p.state, p.pkg, p.detail, &p.current, b, &mut rewards,
            )?;
            let mut rng = SeededRng::new(keyed(p.state, &p.current, "battle", &format!("battle-copper|{battle_id}")));
            let elite = b.kind & 2 != 0;
            if elite || (b.kind & 1 != 0 && rng_chance(&mut rng, 0.3)) {
                let roll = keyed(p.state, &p.current, "battle", &format!("battle-copper-choice|{battle_id}"));
                let items = battle::battle_coin_options(
                    p.state, p.pkg, p.detail, &p.current, roll, !elite && b.zone <= 2,
                );
                if !items.is_empty() {
                    rewards.push(json!({"index": rewards.len(), "done": 0, "items": items}));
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
                    crate::battle::extend_collectible_choices(
                        p.pkg, &p.current, &mut items, pool.iter().map(String::as_str), config.as_ref(), &mut extras,
                    );
                    rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
                }
            }
        }
        let copper_gift = copper::battle_drops(
            p.pkg, &p.current, &mut rewards, sky || ordinary || group_duel, sculpture_deaths,
        );
        battle::tag_rewards(&mut rewards, &mut p.groups, copper_gift);
        Ok(rewards)
    }
    fn drawn(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Vec<Value>> {
        let mut rewards = Vec::new();
        let gold = p.result.verdict.base_award.map_or(0, |base| base.1);
        battle::append_gold(p.pkg, &p.current, gold, &mut rewards);
        let copper_gift = copper::battle_drops(p.pkg, &p.current, &mut rewards, true, 0);
        rewards.extend(battle::duel_rewards(p, false)?);
        battle::tag_rewards(&mut rewards, &mut p.groups, copper_gift);
        Ok(rewards)
    }
}
