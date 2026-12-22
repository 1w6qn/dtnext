use super::*;
use crate::rlv2::content::RogueTables;
use crate::rlv2::rogue_2::{combat, modes, progress, story};

struct Rogue2;
pub(in crate::rlv2) const RULES: SettlementRules = SettlementRules {
    modes: SettlementModes { track_monthly: true, reports_applied_count: false, derive_remainder: true, freeze_special_accumulation: true, ..SettlementModes::DEFAULT },
    summary: SummaryStyle { from_last_visited_on_win: true, mission_addition: false, trace_recruit_record: false, ..SummaryStyle::DEFAULT },
    ..SettlementRules::new(&Rogue2)
};

impl SettlementHooks for Rogue2 {
    fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        if p.success {
            let detail = p.pkg.rogue_detail("rogue_2").or_internal("水月与深蓝之树主题缺失")?;
            story::record_clear(p.state, p.pkg, &detail, p.outer, p.brief, p.now)?;
        }
        Ok(())
    }
    fn collection_samples(&self, p: RecordPhase<'_, '_, '_>, available: i64) -> RuleResult<i64> {
        let collected = progress::settle(p.state, p.pkg, p.outer, p.current, p.brief, p.record, p.success, p.now)?;
        let samples = collected.saturating_mul(progress::COLLECTION_SAMPLES).min(available);
        modes::sync_outer(p.pkg, p.outer, p.now);
        Ok(samples)
    }
    fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, _current: &Value, outer: &Value, _mode: &str) -> RuleResult<SampleMultiplier> {
        Ok(SampleMultiplier::percent(progress::sample_efficiency(pkg, outer), true))
    }
    fn verified_ending(&self, state: &mut PlayerState, pkg: &Package, current: &Value, zone: i64) -> RuleResult<Option<String>> {
        let detail = pkg.rogue_detail(story::THEME).or_internal("水月与深蓝之树主题缺失")?;
        let stage = crate::ext::ext_get(state, &["rlv2", "battle", "stage"]);
        let ending = stage.as_ref().and_then(Value::as_str).and_then(|stage| story::stage_ending(&detail, current, zone, stage))
            .or_internal("水月与深蓝之树胜利结算没有结局关卡")?;
        Ok(Some(ending.to_owned()))
    }
    fn end_property(&self, current: &Value, fields: &mut Map<String, Value>) {
        fields.insert("san".into(), json!(combat::light(current)));
    }
    fn record_fields(&self, _state: &mut PlayerState, current: &Value, fields: &mut Map<String, Value>) {
        fields.insert("squadBuff".into(), current["buff"].get("squadBuff").cloned().unwrap_or_else(|| json!([])));
        fields.insert("charBuff".into(), json!(super::super::char_buff_list(&current["troop"])));
    }
    fn history(&self, state: &mut PlayerState, brief: &Value, record: &Value, fields: &mut Map<String, Value>) -> bool {
        let san_end = brief["endProperty"]["san"].i64_or_zero();
        let virtue = record.get("squadBuff").filter(|value| value.is_array()).cloned().unwrap_or_else(|| json!([]));
        progress::history(state, san_end, fields);
        fields.insert("virtue".into(), virtue);
        fields.insert("special".into(), json!({}));
        true
    }
}
