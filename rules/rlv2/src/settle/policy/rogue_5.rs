use super::*;
use crate::{development, rogue_5::{mechanics, progress}};

struct Rogue5;
pub(crate) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes { credit_only_normal: true, budget_from_content: true, reports_applied_count: true, ..SettlementModes::DEFAULT },
    ..SettlementRules::new(&Rogue5)
};

impl SettlementHooks for Rogue5 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        let seeded = crate::seed_mode::enabled(&p.current["game"]);
        let mode = p.brief["mode"].str_or_empty();
        if p.normal && p.success {
            let detail = crate::common::theme_detail(p.pkg, "rogue_5")?;
            let ending = p.brief["ending"].str_or_empty();
            if detail.dict_record("Endings", ending).is_some() {
                crate::endbook::project_clear(p.state, p.pkg, &detail, "rogue_5", p.outer, p.current, ending, p.now)?;
            }
        }
        if !seeded && p.success && matches!(mode, "NORMAL" | "MONTH_TEAM") {
            let ending = p.brief["ending"].as_str().filter(|id| !id.is_empty())
                .or_internal("界园结算缺少有效结局")?;
            crate::ExplorationCounts::record(
                p.state, "rogue_5", mode, p.normal.then_some(p.grade), Some(ending),
            )?;
        }
        if p.normal {
            progress::settle_normal(seeded, p.state, p.pkg, p.outer, p.brief, p.success, p.now)?;
        }
        Ok(())
    }
    fn after_medals(&self, state: &mut PlayerState, brief: &Value, ordinary_win: bool) -> RuleResult {
        if ordinary_win { mechanics::record_ending(state, brief)?; }
        Ok(())
    }
    fn score_zones(&self, state: &mut PlayerState, input: &ScoreInput<'_>, passed: i64) -> i64 {
        passed + i64::from(input.mode == "NORMAL" && crate::common::run_count(state, "leftFeishi") > 0)
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        Ok(if mode == "NORMAL" {
            let percent = development::rogue_5_settlement_percent(pkg, outer.pointer("/buff/unlocked"), &current["game"])?;
            SampleMultiplier::percent(percent, true)
        } else { SampleMultiplier::display_only(BaseScoring::ROGUE_5_SPECIAL_DISPLAY_EFFICIENCY) })
    }
}
