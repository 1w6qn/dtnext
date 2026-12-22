use crate::rlv2::battle::setup::FailureProtection;
use crate::rlv2::battle::rewards::{RewardRequest, RewardRules};
use crate::rlv2::rogue_3::totem;
use super::*;
use crate::rlv2::{battle::{apply_battle_exp, experience}, content::RogueTables, economy::RunRewards, rogue_3::{chaos, modes, progress, story}};

pub(in crate::rlv2::battle) struct Rogue3;
impl FinishRules for Rogue3 {
    fn describe(&self, state: &mut PlayerState, _pkg: &Package, b: &FinishInput<'_>) -> RuleResult<Verdict> {
        let current = state.get(&["rlv2", "current"]).or_internal("萨米对局状态缺失")?;
        let ending = story::stage_ending(b.stage, b.zone, &current).map(str::to_owned);
        let final_battle = ending.is_some() && story::next_floor(&current, b.zone).is_none();
        Ok(Verdict { final_battle, ending, ..Verdict::default() })
    }
    fn after_attempt(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution) -> RuleResult<bool> {
        let b = p.battle;
        let report = b.outcome;
        let mut perfect = report.perfect();
        r.perfect_override = Some(perfect);
        if report.interrupt || report.give_up && p.state.get_str(&["rlv2", "current", "game", "mode"]).as_deref() != Some("CHALLENGE") {
            return Ok(false);
        }
        let mut current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        if let Some(left) = report.hp_left {
            let life = Life::before(p.player);
            let portal_leak = if story::portal_variation(&current, &b.zone.to_string()) == Some("variation_6") { report.leaked_enemies } else { 0 };
            let loss = life.missing(left).saturating_add(portal_leak);
            r.deduct(p.player, life, loss);
            perfect = r.damage.hp == 0;
        }
        perfect &= r.victory;
        r.perfect_override = Some(perfect);
        let before = current["module"]["chaos"]["value"].i64_or_zero();
        chaos::battle_result(&mut current, p.pkg, perfect);
        chaos::growth_reward(p.state, p.pkg, &current, p.player, before);
        chaos::record_changes(p.state, p.pkg, &current, b.now)?;
        p.state.save_part("module", &current["module"])?;
        modes::record_battle(p.state, p.pkg, b.snapshot, report, r.victory, perfect);
        if !r.victory {
            if report.played_out() {
                chaos::defeat_layers(p.state, p.pkg, &mut current, b.snapshot["battleId"].str_or_empty())?;
            }
            p.discard_shop_loot();
            p.player["property"]["conPerfectBattle"] = json!(0);
        }
        if let Some(before) = investigation_experience(p, r, perfect, &current)? {
            if !r.victory && !r.verdict.final_battle && modes::retreat(
                p.state, p.pkg, &current, p.player, b.kind, b.event, b.zone, b.node_index,
            )? {
                let levels = p.player["property"]["level"].as_i64().unwrap_or(before) - before;
                if levels > 0 {
                    let detail = p.pkg.rogue_detail(b.theme).or_internal("缺少萨米主题内容")?;
                    let mut groups = Vec::new();
                    let battle_id = b.snapshot["battleId"].str_or_empty();
                    modes::level_rewards(&detail, &current, battle_id, b.now, levels, &mut groups);
                    let rewards = RunRewards::new(p.pkg, b.theme, &detail, b.now);
                    for group in groups {
                        p.pushes.extend(rewards.item(p.state, p.player, &mut current, &group["items"][0])?);
                    }
                    p.state.save_part("player", p.player.take())?;
                    for key in ["inventory", "buff", "module", "troop"] {
                        if let Some(value) = current.get(key) {
                            if p.state.get(&["rlv2", "current", key]).as_ref() != Some(value) {
                                p.state.set_value(&["rlv2", "current", key], value)?;
                            }
                        }
                    }
                }
                return Ok(true);
            }
        }
        if r.victory {
            r.hp_gain = chaos::victory_effects(p.state, p.pkg, &mut current, p.player, b.snapshot["battleId"].str_or_empty(), b.kind)?;
            run_counter_add(p.state, &["wonStages", b.stage], 1);
            if perfect { progress::perfect_battle(p.state, p.pkg, &current["game"], p.player); }
        }
        Ok(false)
    }
    fn after_verdict(&self, p: &mut BattlePhase<'_, '_, '_>, r: &mut Resolution, _perfect: bool) -> RuleResult {
        let b = p.battle;
        // A successful investigation retreat already returns from after_attempt.
        if !r.victory && !r.protected && !r.verdict.final_battle && b.outcome.played_out() {
            if let (Some(detail), Some(current)) = (p.pkg.rogue_detail(b.theme), p.state.get(&["rlv2", "current"])) {
                if let Some(effect) = FailureProtection::at(p.pkg, &detail, &current, b.theme, b.stage, b.node, true) {
                    r.hp_gain = r.hp_gain.saturating_add(effect.consume(p.state, p.player)?);
                    r.protected = true;
                }
            }
        }
        Ok(())
    }
    fn owns_defeat_shop_cleanup(&self) -> bool { true }
    fn level_rows(&self, state: &mut PlayerState, detail: &Record<'_>) -> Vec<LevelRow> {
        state.get(&["rlv2", "current"]).as_ref().and_then(|current| modes::level_table(detail, current))
            .unwrap_or_else(|| super::super::super::player_level_table(detail))
    }
    fn experience(&self, p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, _perfect: bool) -> RuleResult<Experience> {
        let b = p.battle;
        let current = p.state.get(&["rlv2", "current"]).or_internal("对局状态缺失")?;
        let base = modes::battle_exp(p.state, p.pkg, &current, b.kind, b.outcome, r.victory, b.stage)
            .unwrap_or_else(|| chaos::battle_exp(&current, b.zone, b.kind, b.stage));
        let bonuses = experience::held_experience(p.pkg, &current, "rogue_3_exp");
        Ok(Experience { base: Some(progress::battle_exp(p.state, p.pkg, &current, base)), bonuses })
    }
    fn record_gain(&self, p: &mut BattlePhase<'_, '_, '_>, _property: &Value, earn: &Value, _before: i64) -> RuleResult {
        run_counter_add(p.state, &["samiExp"], earn["exp"].i64_or_zero());
        Ok(())
    }
    fn summary_mission(&self, p: &mut BattlePhase<'_, '_, '_>, _r: &Resolution) -> RuleResult<bool> {
        modes::refresh_investigation_tasks(p.state, p.pkg)?;
        if let Some(tasks) = p.state.get(&["rlv2", "current", "player", "innerMission"]) { p.player["innerMission"] = tasks; }
        Ok(false)
    }
    fn after_action(&self, state: &mut PlayerState, pkg: &Package) -> RuleResult { modes::refresh_investigation_tasks(state, pkg) }
}

/// Investigations still grant kill-derived experience on a retreat or the last fight.
fn investigation_experience(p: &mut BattlePhase<'_, '_, '_>, r: &Resolution, perfect: bool, current: &Value) -> RuleResult<Option<i64>> {
    if r.victory && !r.verdict.final_battle || modes::investigation(current).is_none() { return Ok(None); }
    let b = p.battle;
    let detail = p.pkg.rogue_detail(b.theme).or_internal("缺少萨米主题内容")?;
    let rows = modes::level_table(&detail, current).or_internal("缺少调查等级表")?;
    let exp = modes::battle_exp(p.state, p.pkg, current, b.kind, b.outcome, r.victory, b.stage).or_internal("缺少调查击杀熟练度配置")?;
    let exp = progress::battle_exp(p.state, p.pkg, current, exp);
    let bonuses = experience::held_experience(p.pkg, current, "rogue_3_exp");
    let before = p.player["property"]["level"].as_i64().unwrap_or(1);
    let earn = apply_battle_exp(&mut p.player["property"], &rows, perfect, &bonuses, Some(exp));
    run_counter_add(p.state, &["samiExp"], earn["exp"].i64_or_zero());
    Ok(Some(before))
}

impl RewardRules for Rogue3 {
    fn won(&self, p: RewardRequest<'_, '_, '_>) -> RuleResult<Vec<Value>> {
        let b = p.battle;
        let (state, pkg, detail, snapshot, now, outcome, zone, node_type, node_index, theme) =
            (p.state, p.pkg, p.detail, b.snapshot, b.now, b.outcome, b.zone, b.kind, b.node_index, b.theme);
        let (player, before_level) = (p.player, p.before_level);
        let mut rewards = Vec::new();
        if b.stage == "ro3_ev_8" {
            rewards.push(json!({"index":0,"done":0,"items":[{"id":story::FLUID,"count":1,"sub":0}]}));
        }
        let current = state
            .get(&["rlv2", "current"])
            .or_internal("对局状态缺失")?;
        let battle_id = snapshot["battleId"].str_or_empty();
        let levels =
            player["property"]["level"].as_i64().unwrap_or(before_level) - before_level;
        modes::level_rewards(
            detail,
            &current,
            battle_id,
            now,
            levels,
            &mut rewards,
        );
        for items in chaos::battle_rewards(
            state, pkg, detail, &current, node_type, zone, battle_id, now,
        )? {
            rewards.push(json!({"index":rewards.len(),"done":0,"items":items}));
        }
        let node = chaos::battle_node(
            state,
            &current["map"],
            &zone.to_string(),
            node_index,
        );
        if let Some(node) = node {
            for item in rewards
                .iter_mut()
                .filter_map(|group| group["items"].as_array_mut())
                .flatten()
            {
                let count = totem::scale_node_reward(
                    pkg,
                    &node,
                    item["id"].str_or_empty(),
                    item["count"].i64_or_zero(),
                );
                item["count"] = json!(count);
            }
            for item in totem::node_effect_rewards(pkg, &node, now) {
                rewards.push(json!({"index":rewards.len(),"done":0,"items":[item]}));
            }
        }
        let investigation = modes::investigation(&current);
        if investigation.is_some() && node_type & 4 != 0 {
            modes::boss_tools(
                pkg,
                detail,
                &current,
                battle_id,
                now,
                &mut rewards,
            );
        }
        let ordinary_rewards = matches!(investigation, None | Some(2));
        if matches!(investigation, None | Some(3)) && outcome.totem_box_gold() > 0 {
            let index = rewards.len().min(1);
            rewards.insert(index, json!({"index":index,"done":0,"items":[{"id":"rogue_3_gold","count":outcome.totem_box_gold(),"sub":0}],"exDrop":1}));
            for (index, reward) in rewards.iter_mut().enumerate().skip(index + 1) {
                reward["index"] = json!(index);
            }
        }
        if ordinary_rewards {
            crate::rlv2::battle_reward::append_recruit_ticket_rewards(state, pkg, detail, theme, now, battle_id, &mut rewards)?;
        }
        Ok(rewards)
    }
}
