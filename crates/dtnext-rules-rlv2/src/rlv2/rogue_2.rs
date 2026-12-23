pub(super) mod archive;
pub(super) mod combat;
pub(super) mod commission;
mod rules;
pub(super) use rules::difficulty;
pub(super) mod events;
pub(crate) use rules::modes;
pub(crate) mod progress;
pub(crate) mod story;

pub(in crate::rlv2) mod battle_start {
    use crate::rlv2::battle::policy::start::*;
    use crate::rlv2::rogue_2::{combat, commission, events, modes, progress, story};

    pub(in crate::rlv2) struct Rogue2;

    impl StartRules for Rogue2 {
        fn validate_squad(&self, state: &mut PlayerState, squad: &Value) -> RuleResult { events::validate_squad(state, squad) }
        fn before_moved_squad(&self, state: &mut PlayerState, _pkg: &Package, squad: &Value) -> RuleResult {
            modes::record_squad(state, squad)?;
            progress::record_squad(state, squad)
        }
        fn after_moved_squad(&self, state: &mut PlayerState, pkg: &Package, squad: &Value) -> RuleResult {
            commission::record_lineup(state, pkg, squad)
        }
        fn queued_squad(&self, state: &mut PlayerState, pkg: &Package, squad: &Value) -> RuleResult {
            commission::record_lineup(state, pkg, squad)?;
            modes::record_squad(state, squad)?;
            progress::record_squad(state, squad)
        }
        fn stage_override(&self, detail: &Record<'_>, current: &Value, zone: i64, kind: i64) -> RuleResult<Option<String>> {
            if kind == 4 && (5..=6).contains(&zone) {
                Ok(Some(story::boss_stage(detail, current, zone).or_bad_request("尚未解锁该层结局关卡")?.to_owned()))
            } else { Ok(None) }
        }
        fn spent_route_item(&self, pkg: &Package, detail: &Record<'_>, current: &Value, player: &mut Value) {
            let cost = detail.table("GameConst").and_then(|row| row.i64("UnlockRouteItemCount")).unwrap_or(1).max(1);
            modes::progress(pkg, current, player, "ITEM_COST", "KEY_POINT", cost);
        }
        fn moved_loadout(&self, p: &mut MovePhase<'_, '_>, loadout: &mut Loadout) -> RuleResult {
            if let Some(name) = p.pkg.enum_name("enum__Torappu_RoguelikeEventType", p.kind) {
                modes::progress(p.pkg, p.current, p.player, "NODE_ENTER", name, 1);
            }
            commission::enter(p.player, p.kind, p.key_edge);
            commission::runes(p.pkg, p.player, &mut loadout.runes)?;
            combat::variation_runes(p.current, p.fight.zone, &mut loadout.runes);
            (loadout.dice, loadout.boxes) = combat::start_values(
                p.pkg, p.detail, p.current, p.player, p.fight.stage, p.fight.zone, p.fight.scope.dice(p.fight.stage), p.fight.scope.battle(p.fight.stage, "chests"),
            )?;
            Ok(())
        }
        fn moved_ready(&self, p: &mut MovePhase<'_, '_>) -> RuleResult {
            monthly::visit_water_node(p.state, p.pkg, &p.current["game"], p.kind);
            Ok(())
        }
        fn queued_authored(&self, p: &mut QueuePhase<'_, '_>, battle: &mut Map<String, Value>) -> RuleResult {
            let mut current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
            if combat::update_battle_layers(p.pkg, &mut current, None) {
                p.state.set_value(&["rlv2", "current", "inventory", "relic"], &current["inventory"]["relic"])?;
            }
            let (dice, boxes) = combat::start_values(p.pkg, p.detail, &current, p.player, p.fight.stage, p.fight.zone, p.fight.scope.dice(p.fight.stage), p.fight.scope.battle(p.fight.stage, "chests"))?;
            let mut runes = training_effects::battle_runes(p.state, p.pkg, p.theme, p.fight.zone);
            commission::runes(p.pkg, p.player, &mut runes)?;
            combat::variation_runes(&current, p.fight.zone, &mut runes);
            battle.insert("diceRoll".into(), dice);
            battle.insert("boxInfo".into(), boxes);
            battle.insert("sanity".into(), json!(combat::light(&current)));
            battle.insert("unKeepBuff".into(), json!(runes));
            Ok(())
        }
    }
}

pub(in crate::rlv2) mod battle_finish {
    use crate::rlv2::content::RogueTables;
    use crate::rlv2::battle::rewards::{RewardRequest, RewardRules};
    use crate::rlv2::battle::policy::finish::*;
    use crate::rlv2::{battle::experience, buffs::{EffectQuery, Phase, Stack}, rogue_2::{archive, combat, commission, difficulty, modes, progress, story}};

    pub(in crate::rlv2) struct Rogue2;
    impl FinishRules for Rogue2 {
        fn describe(&self, state: &mut PlayerState, pkg: &Package, b: &EncounterSetup<'_>) -> RuleResult<Verdict> {
            let ending = pkg.rogue_detail(story::THEME).and_then(|detail| {
                let current = state.get(&["rlv2", "current"])?;
                story::stage_ending(&detail, &current, b.zone, b.stage)
            }).map(str::to_owned);
            Ok(Verdict { final_battle: ending.is_some(), ending, ..Verdict::default() })
        }
        fn early_damage(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution) -> RuleResult {
            let b = p.battle;
            let mut current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
            let spent = commission::battle_dice(p.pkg, &mut current, p.player, b.started, b.outcome);
            crate::rlv2::monthly::note_item_use(p.state, p.pkg, &current["game"], "DICE_POINT", spent)?;
            let life = Life::at_start(b.snapshot, p.player);
            let fx = combat::finish(p.state, p.pkg, &mut current, p.player, life, b.zone, b.outcome, b.is_nonterminal(r))?;
            r.damage = fx.damage.into();
            r.hp_gain = fx.hp;
            r.hope_gain = fx.hope;
            r.protected = fx.protected;
            archive::lose_hp(p.state, fx.hp_cost);
            if fx.protected || p.player["property"]["hp"]["current"].as_i64() == Some(0) { r.victory = false; }
            for (kind, count) in [("GOLD", fx.gold), ("POPULATION", fx.hope)] {
                if count > 0 { modes::progress(p.pkg, &current, p.player, "ITEM_GET", kind, count); }
            }
            archive::battle(p.state, p.pkg, b.snapshot, b.outcome, b.stage, r.victory, r.damage.hp)?;
            commission::battle(p.pkg, p.player, b.snapshot, b.outcome, r.victory);
            if r.victory && b.snapshot["caerulaHighmore"].as_bool() == Some(true) { run_counter_add(p.state, &["highmoreWins"], 1); }
            if r.victory { run_counter_add(p.state, &["wonStages", b.stage], 1); }
            Ok(())
        }
        fn after_verdict(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &mut Resolution, _perfect: bool) -> RuleResult {
            if p.battle.outcome.played_out() {
                p.pushes.extend(story::after_battle(p.state, p.pkg, p.player, p.battle.zone, p.battle.outcome, p.battle.now)?);
            }
            Ok(())
        }
        fn experience(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &Resolution, _perfect: bool) -> RuleResult<Experience> {
            let b = p.battle;
            let mut bonuses = Vec::new();
            if let Some(current) = p.state.get(&["rlv2", "current"]) {
                combat::adjust_exp(&current, b.zone, &mut bonuses);
                bonuses.extend(experience::paid(p.state, p.pkg, &current, b.theme));
                let query = EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", "rogue_2_exp");
                let band = difficulty::band_buffs(p.pkg, &current, Phase::AfterBattle.name())
                    .filter(|buff| query.matches(buff)).filter_map(|buff| buff.num("up"))
                    .map(|value| (value * 100.0).round() as i64).sum();
                bonuses.push(band);
            }
            Ok(Experience { base: Some(combat::battle_exp(b.stage)), bonuses })
        }
        fn record_gain(&self, p: &mut BattlePhase<'_, '_, '_>, property: &Value, earn: &Value, _before: i64) -> RuleResult {
            run_counter_add(p.state, &["expEarned"], earn["exp"].i64_or_zero());
            run_counter_add(p.state, &["hopeGained"], earn["populationMax"].i64_or_zero());
            archive::record_capacity(p.state, property)?;
            if let Some(current) = p.state.get(&["rlv2", "current"]) {
                modes::progress(p.pkg, &current, p.player, "ITEM_GET", "POPULATION", earn["populationMax"].i64_or_zero());
            }
            Ok(())
        }
        fn apply_gain(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, property: &mut Value, earn: &mut Value, perfect: bool) -> RuleResult {
            if perfect {
                let hp = property["hp"]["current"].i64_or_zero() - r.hp_gain;
                progress::perfect_battle_shield(p.state, p.pkg, property, earn, hp);
            }
            Ok(())
        }
        fn record_trace(&self) -> bool { false }
        fn ending_verified(&self, p: &mut BattlePhase<'_, '_, '_>, ending: &str) -> RuleResult {
            story::record_endbook_battle(p.state, p.battle.stage, ending, p.battle.outcome.rogue_2().map_or(0, |f| f.endbook))
        }
        fn before_summary(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution) -> RuleResult {
            if r.victory {
                if let Some(current) = p.state.get(&["rlv2", "current"]) {
                    if let Some(ending) = r.verdict.ending.as_deref() {
                        modes::finish_investigation(p.pkg, &current, p.player, p.battle.snapshot, ending);
                    }
                    if !p.player["innerMission"].is_null() {
                        p.state.set_value(&["rlv2", "current", "player", "innerMission"], &p.player["innerMission"])?;
                    }
                }
            }
            Ok(())
        }
    }

    impl RewardRules for Rogue2 {
        fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
            let b = p.battle;
            let current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
            combat::rewards(p.state, p.pkg, p.detail, &current, b.snapshot, b.kind, b.zone, b.reward_seed(), b.outcome)
        }
    }
}
