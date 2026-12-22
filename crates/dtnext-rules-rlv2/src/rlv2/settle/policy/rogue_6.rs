use super::*;
use crate::rlv2::content::RogueTables;
use crate::rlv2::{
    development::{self, effects::{self as native_growth, Effect as Growth}},
    rogue_6::{opening, progress, relic_archive, story},
    trader,
};

struct Rogue6;
pub(in crate::rlv2) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes { track_monthly: true, budget_from_content: true, ..SettlementModes::DEFAULT },
    summary: SummaryStyle { authored_end_zone: true, seed_and_failure: true, ..SummaryStyle::DEFAULT },
    floors: FloorScore::Grid,
    ..SettlementRules::new(&Rogue6)
};

impl SettlementHooks for Rogue6 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        progress::settle(p.state, p.pkg, p.outer, p.current, p.brief, p.success, p.now)?;
        if p.normal {
            opening::settle_normal_opening(p.state, p.pkg, p.current, p.outer, p.grade, p.success)?;
            if let Some(Value::Object(discovered)) = crate::ext::ext_get(p.state, &["rlv2", "run", "scrapDiscovered"]) {
                for id in discovered.keys() {
                    p.outer["collect"]["scrap"][id] = json!({"state":2,"progress":[]});
                }
            }
        }
        Ok(())
    }
    fn archive(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        relic_archive::settle(p.state, p.pkg, p.outer, p.current, p.brief, p.record, p.success, p.now)
    }
    fn growth_bonus(&self, state: &mut PlayerState, pkg: &Package, outer: &mut Value, detail: &Record<'_>) -> RuleResult {
        let bonus = native_growth::run(state, pkg, "rogue_6", Growth::EndingInvestment);
        trader::credit_bank_bonus(outer, detail, bonus)
    }
    fn score_activity(&self, state: &mut PlayerState, _pkg: &Package, _input: &ScoreInput<'_>, steps: i64) -> (i64, i64, i64) {
        let get = |state: &mut PlayerState, key| crate::ext::ext_get_i64(state, &["rlv2", "run", key]).unwrap_or(0);
        (steps.saturating_add(get(state, "emptySteps")), get(state, "items"), get(state, "recruits"))
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        Ok(SampleMultiplier::percent(development::sample_efficiency(pkg, current, outer.pointer("/buff/unlocked")), mode == "NORMAL"))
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
