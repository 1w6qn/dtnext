use super::*;
use crate::rlv2::{development, rogue_1::{endings, opening}};

struct Rogue1;
pub(in crate::rlv2) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes { track_monthly: true, candles: true, use_live_predefined_mode: true, ..SettlementModes::DEFAULT },
    summary: SummaryStyle { authored_end_zone: true, show_explore_tools: true, ..SummaryStyle::DEFAULT },
    ..SettlementRules::new(&Rogue1)
};

impl SettlementHooks for Rogue1 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        endings::settle(p.state, p.pkg, p.current, p.outer, p.brief, p.record, p.success, p.now)?;
        opening::sync_modes(p.pkg, p.outer, p.now);
        Ok(())
    }
    fn score_activity(&self, state: &mut PlayerState, _pkg: &Package, input: &ScoreInput<'_>, steps: i64) -> (i64, i64, i64) {
        let collected = ["capsuleList", "activeToolList"].into_iter()
            .filter_map(|field| input.record[field].as_array()).map(|items| items.len() as i64).sum::<i64>();
        let relics = crate::ext::ext_get_i64(state, &["rlv2", "run", "items"])
            .unwrap_or_else(|| progress_items(state, input.current));
        (steps, relics.saturating_add(collected), progress_recruits(state, input.current))
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, _current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        let percent = development::rogue_1_efficiency(pkg, outer.pointer("/buff/unlocked"));
        Ok(SampleMultiplier::percent(percent, matches!(mode, "NORMAL" | "EASY" | "HARD")))
    }
}
