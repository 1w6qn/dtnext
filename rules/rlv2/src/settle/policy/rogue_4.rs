use super::*;
use crate::{development, rogue_4::{mechanics, progress, rescue}};

struct Rogue4;
pub(crate) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes {
        report: ReportScore::ExceptPresets, budget_from_content: true,
        derive_remainder: true, growth_cost_score_cap: true, ..SettlementModes::DEFAULT
    },
    summary: SummaryStyle { authored_end_zone: true, seed_and_failure: true, show_explore_tools: true, ..SummaryStyle::DEFAULT },
    ..SettlementRules::new(&Rogue4)
};

impl SettlementHooks for Rogue4 {
    fn record_fields(&self, _state: &mut PlayerState, current: &Value, fields: &mut Map<String, Value>) {
        let fragments = super::super::slot_ids(current.pointer("/module/fragment/fragments"));
        fields.insert("fragmentList".into(), json!(fragments));
    }
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        progress::settle(p.state, p.pkg, p.outer, p.current, p.brief, p.success, p.now)
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        let percent = development::sample_efficiency(pkg, mechanics::THEME, &current["game"], outer.pointer("/buff/unlocked"));
        Ok(SampleMultiplier::percent(percent, mode == "NORMAL"))
    }
    fn failure_ending(&self, state: &mut PlayerState) -> &'static str { rescue::fail_ending(state) }
}
