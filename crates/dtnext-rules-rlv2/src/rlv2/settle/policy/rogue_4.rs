use super::*;
use crate::rlv2::rogue_4::{progress, rescue};

struct Rogue4;
pub(in crate::rlv2) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes {
        report: ReportScore::ExceptPresets, track_monthly: true, budget_from_content: true,
        derive_remainder: true, growth_cost_score_cap: true, ..SettlementModes::DEFAULT
    },
    summary: SummaryStyle { authored_end_zone: true, seed_and_failure: true, ..SummaryStyle::DEFAULT },
    exchange_receipts: Some(&["rlv2", "run", "sarkaz", "exchangeScore"]),
    ..SettlementRules::new(&Rogue4)
};

impl SettlementHooks for Rogue4 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        progress::settle(p.state, p.pkg, p.outer, p.current, p.brief, p.success, p.now)
    }
    fn score_activity(&self, state: &mut PlayerState, pkg: &Package, input: &ScoreInput<'_>, steps: i64) -> (i64, i64, i64) {
        if input.mode == "NORMAL" { traded_activity(state, pkg, input, steps) } else {
            (steps, progress_items(state, input.current), progress_recruits(state, input.current))
        }
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        Ok(SampleMultiplier::percent(progress::sample_efficiency(pkg, current, outer.pointer("/buff/unlocked")), mode == "NORMAL"))
    }
    fn failure_ending(&self, state: &mut PlayerState) -> &'static str { rescue::fail_ending(state) }
}
