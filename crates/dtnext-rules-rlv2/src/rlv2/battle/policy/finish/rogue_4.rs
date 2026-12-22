use crate::rlv2::battle::rewards::{RewardRequest, RewardRules};
use super::*;
use crate::rlv2::{content::RogueTables, rogue_4::{challenge, era, mechanics, relics, rescue, story}};

pub(in crate::rlv2::battle) struct Rogue4;
impl FinishRules for Rogue4 {
    fn describe(&self, state: &mut PlayerState, _pkg: &Package, b: &FinishInput<'_>) -> RuleResult<Verdict> {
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
        let battle_id = b.snapshot["battleId"].str_or_empty();
        let draw = r.verdict.special.is_draw(b.outcome);
        let groups = if r.victory || draw {
            let bonus = if perfect && !draw {
                use crate::rlv2::development::effects::{self, Effect};
                effects::run(p.state, p.pkg, b.theme, Effect::PerfectFragment)
            } else { 0 };
            mechanics::battle_rewards(p.pkg, &current, b.now, battle_id, b.kind, b.outcome, draw, perfect, bonus)?
        } else { Vec::new() };
        relics::battle_finished(p.state, p.pkg, detail, &mut current, p.player, b.stage, b.kind, r.victory, perfect, b.outcome, before, level, b.now)?;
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
            p.state, p.pkg, p.detail, b.theme, b.now, b.snapshot["battleId"].str_or_empty(), &mut groups,
        )?;
        Ok(groups)
    }
    fn drawn(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> { Ok(p.extras.groups) }
}
