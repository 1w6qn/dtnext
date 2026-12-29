use super::*;
use crate::{
    development::{self, effects::{self as native_growth, Effect as Growth}},
    rogue_6::{opening, progress, relics::archive, story},
    trader,
};

struct Rogue6;
pub(crate) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes { budget_from_content: true, reports_applied_count: true, ..SettlementModes::DEFAULT },
    summary: SummaryStyle { authored_end_zone: true, seed_and_failure: true, ..SummaryStyle::DEFAULT },
    floors: FloorScore::Grid,
    ..SettlementRules::new(&Rogue6)
};

impl SettlementHooks for Rogue6 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        progress::settle(p.state, p.pkg, p.outer, p.current, p.brief, p.success, p.now)?;
        if p.normal {
            opening::settle_normal_opening(p.state, p.pkg, p.current, p.outer, p.grade, p.success)?;
        }
        Ok(())
    }
    fn archive(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        archive::settle(p.state, p.pkg, p.outer, p.current, p.brief, p.record, p.success, p.now)
    }
    fn growth_bonus(&self, state: &mut PlayerState, pkg: &Package, outer: &mut Value, detail: &Record<'_>) -> RuleResult {
        let bonus = native_growth::run(state, pkg, "rogue_6", Growth::EndingInvestment);
        trader::credit_bank_bonus(outer, detail, bonus)
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        let percent = development::sample_efficiency(pkg, "rogue_6", &current["game"], outer.pointer("/buff/unlocked"));
        Ok(SampleMultiplier::percent(percent, mode == "NORMAL"))
    }
    fn verified_ending(&self, state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64) -> RuleResult<Option<String>> {
        // The prediction can change; the finishing stage, not the prediction, decides the ending.
        let stage = crate::ext::ext_get(state, &["rlv2", "battle", "stage"]);
        let ending = stage.as_ref().and_then(Value::as_str).and_then(|stage| story::stage_ending(pkg, stage, zone, current))
            .or_internal("黑流树海胜利结算没有结局关卡")?;
        let detail = pkg.rogue_detail("rogue_6").or_internal("黑流树海主题缺失")?;
        RuleError::internal_if(detail.dict_record("Endings", ending).is_none(), "黑流树海结局不在内容包中")?;
        Ok(Some(ending.to_owned()))
    }
    fn record_fields(&self, state: &mut PlayerState, _current: &Value, fields: &mut Map<String, Value>) {
        for (domain, key) in [("main", "cntWeatherMainGain"), ("sub", "cntWeatherSubGain"), ("clear", "cntWeatherMainClear")] {
            let counts = crate::ext::ext_get(state, &["rlv2", "run", "domains", domain]).unwrap_or_else(|| json!({}));
            fields.insert(key.into(), counts);
        }
    }
}
