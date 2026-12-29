use super::*;
use crate::{development, rogue_1::{endings, opening}};

struct Rogue1;
pub(crate) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes { candles: true, use_live_predefined_mode: true, ..SettlementModes::DEFAULT },
    summary: SummaryStyle { authored_end_zone: true, show_explore_tools: true, ..SummaryStyle::DEFAULT },
    ..SettlementRules::new(&Rogue1)
};

impl SettlementHooks for Rogue1 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        endings::settle(p.state, p.pkg, p.current, p.outer, p.brief, p.success, p.now)?;
        opening::sync_modes(p.state, p.pkg, p.outer, p.now);
        Ok(())
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, _current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        let percent = development::rogue_1_efficiency(pkg, outer.pointer("/buff/unlocked"));
        Ok(SampleMultiplier::percent(percent, matches!(mode, "NORMAL" | "EASY" | "HARD")))
    }
}
