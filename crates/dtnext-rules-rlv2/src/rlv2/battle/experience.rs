use super::super::*;
use crate::rlv2::buffs::{EffectQuery, Phase, Stack, View};
use dtnext_rules_core::prelude::*;

#[derive(Default)]
pub(super) struct Experience {
    pub base: Option<i64>,
    pub bonuses: Vec<i64>,
}

impl Experience {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        state: &mut PlayerState,
        pkg: &Package,
        theme: &str,
        outcome: &BattleOutcome,
        stage: &str,
        zone: i64,
        node_type: i64,
        victory: bool,
        perfect: bool,
        capsule: i64,
        rogue_5_base: Option<(i64, i64)>,
        rogue_6_base: Option<(i64, i64)>,
    ) -> RuleResult<Self> {
        let mut plan = Self::default();
        let current = state.get(&["rlv2", "current"]);
        let unlocked = development::run_nodes(state, theme);
        let query_id = format!("{theme}_exp");
        let query = || EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", &query_id);
        let growth = |current: &Value| {
            View::for_run(pkg, current)
                .with_unlocked(unlocked.as_ref())
                .paid_growth(Phase::AfterBattle)
        };
        plan.base = match theme {
            "rogue_1" => {
                if let Some(current) = &current {
                    let total =
                        if matches!(current["game"]["mode"].as_str(), Some("NORMAL" | "EASY")) {
                            growth(current).percentages(query()).sum()
                        } else {
                            0
                        };
                    plan.bonuses.push(total);
                    let held = View::for_run(pkg, current).held(Phase::AfterBattle, false);
                    plan.bonuses.extend(held.percentages(query()));
                    if node_type & 4 != 0 {
                        plan.bonuses.extend(
                            held.percentages(
                                EffectQuery::new("node_extra_exp", "ratio", Stack::Sum)
                                    .with_label("node", "BATTLE_BOSS"),
                            ),
                        );
                    }
                } else {
                    plan.bonuses.push(0);
                }
                if capsule == 3 {
                    plan.bonuses.push(100);
                }
                rogue_1_battle::base_rewards(stage, zone, node_type, perfect).map(|(exp, _)| exp)
            }
            "rogue_2" => {
                if let Some(current) = &current {
                    rogue_2_combat::adjust_exp(current, zone, &mut plan.bonuses);
                    // Preserve one factor per learned node and the legacy
                    // grouped band contribution. Their rounding differs.
                    plan.bonuses.extend(growth(current).percentages(query()));
                    let selection = query();
                    let band_bonus =
                        rogue_2_difficulty::band_buffs(pkg, current, Phase::AfterBattle.name())
                            .filter(|buff| selection.matches(buff))
                            .filter_map(|buff| buff.num("up"))
                            .map(|value| (value * 100.0).round() as i64)
                            .sum();
                    plan.bonuses.push(band_bonus);
                }
                Some(rogue_2_combat::battle_exp(stage))
            }
            "rogue_3" => {
                let current = current.as_ref().or_internal("对局状态缺失")?;
                let base = rogue_3_modes::battle_exp(
                    state, pkg, current, node_type, outcome, victory, stage,
                )
                .unwrap_or_else(|| rogue_3_chaos::battle_exp(current, zone, node_type, stage));
                plan.bonuses = held_experience(pkg, current, &query_id);
                Some(rogue_3_progress::battle_exp(state, pkg, current, base))
            }
            "rogue_4" => {
                let current = current.as_ref().or_internal("对局状态缺失")?;
                plan.bonuses
                    .push(rogue_4_mechanics::battle_exp_bonus(state, pkg, current));
                plan.bonuses
                    .extend(rogue_4_relics::battle_exp_bonus(pkg, current));
                Some(rogue_4_mechanics::battle_exp(stage))
            }
            "rogue_5" => {
                let base = rogue_5_base.map_or(0, |(exp, _)| exp);
                let bonuses = current.as_ref().map_or_else(Vec::new, |current| {
                    rogue_5_combat::exp_bonus(state, pkg, current, stage, node_type)
                });
                Some(rogue_5_combat::apply_bonus(base, &bonuses))
            }
            "rogue_6" => {
                if let Some(current) = &current {
                    plan.bonuses.extend(growth(current).percentages(query()));
                    plan.bonuses
                        .extend(rogue_6_relics::reward_bonus(pkg, current, &query_id));
                }
                rogue_6_base.map(|(exp, _)| exp)
            }
            _ => None,
        };
        Ok(plan)
    }
}

pub(super) fn held_experience(pkg: &Package, current: &Value, id: &str) -> Vec<i64> {
    View::for_run(pkg, current)
        .held(Phase::AfterBattle, false)
        .percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", id))
        .collect()
}
