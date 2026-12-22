use super::*;
use crate::rlv2::rogue_3::{progress, story};

struct Rogue3;
pub(in crate::rlv2) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes { track_monthly: true, report: ReportScore::Normal, derive_remainder: true, save_remainder: false, ..SettlementModes::DEFAULT },
    summary: SummaryStyle { show_explore_tools: true, ..SummaryStyle::DEFAULT },
    ..SettlementRules::new(&Rogue3)
};

impl SettlementHooks for Rogue3 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        progress::settle(p.state, p.pkg, p.outer, p.current, p.brief, p.success, p.now)
    }
    fn score_zones(&self, _state: &mut PlayerState, _pkg: &Package, input: &ScoreInput<'_>, passed: i64) -> i64 {
        if input.mode == "NORMAL" { passed } else {
            super::super::record_i64(input.record, "cntZone") - i64::from(input.success != 1)
        }
    }
    fn sample_multiplier(&self, state: &mut PlayerState, pkg: &Package, _current: &Value, _outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
        Ok(SampleMultiplier::percent(progress::sample_efficiency(state, pkg), mode == "NORMAL"))
    }
    fn verified_ending(&self, state: &mut PlayerState, _pkg: &Package, current: &Value, zone: i64) -> RuleResult<Option<String>> {
        let stage = crate::ext::ext_get(state, &["rlv2", "battle", "stage"]);
        let ending = stage.as_ref().and_then(Value::as_str).and_then(|stage| story::stage_ending(stage, zone, current))
            .or_internal("萨米胜利结算没有结局关卡")?;
        Ok(Some(ending.to_owned()))
    }
    fn end_property(&self, current: &Value, fields: &mut Map<String, Value>) {
        fields.insert("vision".into(), json!(current["module"]["vision"]["value"].i64_or_zero()));
        fields.insert("chaos".into(), current.pointer("/module/chaos/chaosList").cloned().unwrap_or_else(|| json!([])));
    }
    fn record_fields(&self, _state: &mut PlayerState, current: &Value, fields: &mut Map<String, Value>) {
        let totems: Vec<_> = current["module"]["totem"]["totemPiece"].array_items()
            .filter_map(|piece| piece.get("id")).collect();
        fields.insert("totemList".into(), json!(totems));
    }
}
