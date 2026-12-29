use crate::battle::rewards::{RewardPhase, RewardRules};
use crate::battle::policy::finish::*;
use crate::{rogue_4::{challenge, era, mechanics, relics, rescue, story}};

pub(crate) struct Rogue4;
impl FinishRules for Rogue4 {
    fn describe(&self, state: &mut PlayerState, _pkg: &Package, b: &FinishInput<'_>) -> RuleResult<Verdict> {
        let ending = story::stage_ending(&relic_context(state), b.zone, b.stage).map(str::to_owned);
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
            let life = Life::before(p.player);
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
    fn experience(&self, p: &mut RewardPhase<'_, '_, '_>) -> RuleResult<Experience> {
        let inspiration_node = if p.battle.outcome.played_out() { p.battle.kind } else { 0 };
        let mut bonuses = vec![mechanics::battle_exp_bonus(p.state, p.pkg, &p.current, inspiration_node)];
        bonuses.extend(relics::battle_exp_bonus(p.pkg, &p.current));
        Ok(Experience { base: Some(mechanics::battle_exp(p.battle.stage)), bonuses })
    }
    fn reward_effects(&self, p: &mut RewardPhase<'_, '_, '_>, _earn: &mut Value) -> RuleResult {
        let b = p.battle;
        let before = p.before_level;
        let level = p.player["property"]["level"].as_i64().unwrap_or(before);
        let battle_id = b.snapshot["battleId"].str_or_empty();
        let draw = p.result.verdict.special.is_draw(b.outcome);
        p.groups = if p.result.victory || draw {
            let bonus = if p.perfect && !draw {
                use crate::development::effects::{self, Effect};
                effects::run(p.state, p.pkg, b.theme, Effect::PerfectFragment)
            } else { 0 };
            mechanics::battle_rewards(p.state, p.pkg, p.detail, &p.current, battle_id, b.kind, b.outcome, draw, p.perfect, bonus)?
        } else { Vec::new() };
        relics::battle_finished(p.state, p.pkg, p.detail, &mut p.current, p.player, battle_id, b.kind, p.result.victory, p.perfect, b.outcome, before, level, b.now)?;
        mechanics::finish_battle(p.pkg, &mut p.current, before, level)?;
        // This is the continuing reward path, including a played-out rescued defeat.
        if b.outcome.played_out() {
            era::extend(&mut p.current, b.outcome.rogue_4().map_or(0, |f| f.maze_exits));
        }
        if p.result.victory {
            if b.outcome.enemy_kills.get("enemy_2091_skzgds").copied().unwrap_or(0) > 0 {
                p.pushes.extend(era::start_prosperity(p.state, p.pkg, &mut p.current)?);
            }
            p.pushes.extend(story::battle_story(p.state, p.pkg, &mut p.current, p.detail, p.player, b.stage, b.outcome, b.now)?);
        }
        for section in ["inventory", "module", "troop", "buff", "map"] {
            if !p.current[section].is_null() {
                p.state.save_part(section, &p.current[section])?;
            }
        }
        Ok(())
    }
}
