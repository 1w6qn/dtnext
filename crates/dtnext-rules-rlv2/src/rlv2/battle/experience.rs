use crate::rlv2::{buffs::{EffectQuery, Phase, Stack, View}, development};
use dtnext_rules_core::prelude::*;

#[derive(Default)]
pub(super) struct Experience {
    pub base: Option<i64>,
    pub bonuses: Vec<i64>,
}

/// Keep each paid bonus in source order. Each theme decides which effects are
/// grouped and which remain independent factors before the final integer floor.
pub(super) fn paid(state: &mut PlayerState, pkg: &Package, current: &Value, theme: &str) -> Vec<i64> {
    let unlocked = development::run_nodes(state, theme);
    let id = format!("{theme}_exp");
    View::for_run(pkg, current).with_unlocked(unlocked.as_ref()).paid_growth(Phase::AfterBattle)
        .percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", &id)).collect()
}

pub(super) fn held_experience(pkg: &Package, current: &Value, id: &str) -> Vec<i64> {
    View::for_run(pkg, current).held(Phase::AfterBattle, false)
        .percentages(EffectQuery::new("up_reward", "up", Stack::Sum).with_label("id", id)).collect()
}
