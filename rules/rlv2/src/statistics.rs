use dtnext_rules_core::prelude::*;

use super::common::{run_count as count, run_counter_add};
use crate::ext::{ext_get_i64, ext_set_i64};

const EXPLORING: &[&str] = &["rlv2", "run", "exploring"];

pub(super) fn begin_exploration(state: &mut PlayerState) -> RuleResult {
    ext_set_i64(state, EXPLORING, 1)?;
    Ok(())
}

fn exploring(state: &mut PlayerState) -> bool {
    ext_get_i64(state, EXPLORING) == Some(1)
}

pub(super) fn count_exploration_item(state: &mut PlayerState, count: i64) {
    if count > 0 && exploring(state) {
        run_counter_add(state, &["items"], count);
    }
}

/// 开局奖励也可能发放非 initial 来源的券，不能通过券种或固定人数扣除。
pub(super) fn record_recruit(state: &mut PlayerState, ticket: &Value, result: &Value, cost: i64) -> bool {
    let upgrade = result["isUpgrade"] == true;
    if upgrade {
        run_counter_add(state, &["upgradeChar"], 1);
    } else {
        run_counter_add(state, &["hiredChars"], 1);
        run_counter_add(state, &["hopeSpent"], cost);
        match result["type"].as_str() {
            Some("ASSIST") => run_counter_add(state, &["assistRecruits"], 1),
            Some("FREE" | "THIRD" | "THIRD_LOW") => run_counter_add(state, &["tempRecruits"], 1),
            _ => {}
        }
    }
    let initial = ticket["from"] == "initial" || !exploring(state);
    if !initial {
        let counter = if upgrade { "scoredPromotions" } else { "scoredHires" };
        run_counter_add(state, &[counter], 1);
    }
    initial
}

pub(super) fn record_battle(state: &mut PlayerState, pkg: &Package, stage: &str, outcome: &super::BattleOutcome) {
    use dtnext_rules_core::character::{char_profession, OperatorProfession};
    use super::common::RunState;

    if !outcome.played_out() {
        return;
    }
    run_counter_add(state, &["playedStages", stage], 1);
    run_counter_add(state, &["enemyEscapes"], outcome.leaked_enemies);
    for (id, count) in &outcome.enemy_kills {
        run_counter_add(state, &["enemyKills", id], *count);
    }
    let deployed = outcome.deployments.iter().filter(|(id, _)| {
        char_profession(pkg, id).is_some_and(|role| OperatorProfession::by_code(&role).is_some())
    }).map(|(_, count)| *count).fold(0_i64, i64::saturating_add);
    run_counter_add(state, &["deployments"], deployed);

    let Some(game) = state.run_part("game").filter(|game| game["mode"] == "MONTH_TEAM") else { return };
    let theme = game["theme"].str_or_empty();
    let Some(detail) = pkg.rogue_detail(theme) else { return };
    if let Some(task) = super::monthly::month_objective(
        pkg, &detail, theme, game["predefined"].str_or_empty(), game["start"].i64_or_zero(),
    ) {
        run_counter_add(state, &["monthTeamProgress"], task.for_battle(outcome));
    }
}

pub(super) struct RunStatistics {
    pub passed_zones: i64,
    pub arrivals: i64,
    pub normal: i64,
    pub elite: i64,
    pub boss: i64,
    pub kills: i64,
    pub perfect: i64,
    pub protected: i64,
    pub purchases: i64,
    pub promotions: i64,
    pub retired: i64,
    items: i64,
    scored_recruits: i64,
    empty_steps: i64,
}

impl RunStatistics {
    pub fn read(state: &mut PlayerState, trace: &[Value]) -> RuleResult<Self> {
        let battle = |state: &mut PlayerState, key: &str| {
            ext_get_i64(state, &["rlv2", "run", "battles", key]).unwrap_or(0)
        };
        Ok(Self {
            passed_zones: count(state, "passedZones"),
            arrivals: trace.len() as i64,
            normal: battle(state, "normal"),
            elite: battle(state, "elite"),
            boss: battle(state, "boss"),
            kills: count(state, "killEnemy"),
            perfect: count(state, "perfectBattle"),
            protected: count(state, "protectBox"),
            purchases: count(state, "shopBuy").max(super::ending_details::purchase_count(state)?),
            promotions: count(state, "upgradeChar"),
            retired: count(state, "retiredMercenaries"),
            items: count(state, "items"),
            scored_recruits: count(state, "scoredHires").saturating_add(count(state, "scoredPromotions")),
            empty_steps: count(state, "emptySteps"),
        })
    }

    pub fn score_counts(&self, grid: bool) -> [i64; 6] {
        let steps = if grid { self.arrivals.saturating_add(self.empty_steps) } else { self.arrivals };
        [steps, self.normal, self.elite, self.boss, self.items, self.scored_recruits]
    }
}
