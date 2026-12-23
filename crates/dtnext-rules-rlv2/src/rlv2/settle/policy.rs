use super::{BaseScoring, advance_buff_score, invalid, progress_items, progress_recruits};
use crate::rlv2::runtime::profile::Topic;
use dtnext_rules_core::prelude::*;

mod rogue_1 {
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
}
mod rogue_2 {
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
}
mod rogue_3 {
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
}
mod rogue_4 {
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
}
mod rogue_5 {
    use super::*;
    use crate::rlv2::content::RogueTables;
    use crate::rlv2::{development, rogue_5::{mechanics, progress}, training};

    struct Rogue5;
    pub(in crate::rlv2) const RULES: SettlementRules = SettlementRules {
        modes: SettlementModes { credit_only_normal: true, track_monthly: true, budget_from_content: true, ..SettlementModes::DEFAULT },
        exchange_receipts: Some(&["rlv2", "run", "jiyuan", "exchangeScore"]),
        ..SettlementRules::new(&Rogue5)
    };

    impl SettlementHooks for Rogue5 {
        fn record(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
            if p.normal { progress::settle_normal(p.state, p.pkg, p.outer, p.brief, p.success, p.now)?; }
            Ok(())
        }
        fn after_medals(&self, state: &mut PlayerState, brief: &Value, ordinary_win: bool) -> RuleResult {
            if ordinary_win { mechanics::record_ending(state, brief)?; }
            Ok(())
        }
        fn score_zones(&self, state: &mut PlayerState, pkg: &Package, input: &ScoreInput<'_>, passed: i64) -> i64 {
            if input.mode == "NORMAL" { passed_with_sky_return(state, pkg, input.current, input.brief, input.success).unwrap_or(passed) }
            else { passed }
        }
        fn score_activity(&self, state: &mut PlayerState, pkg: &Package, input: &ScoreInput<'_>, steps: i64) -> (i64, i64, i64) {
            if input.mode == "NORMAL" { traded_activity(state, pkg, input, steps) } else {
                (steps, progress_items(state, input.current), progress_recruits(state, input.current))
            }
        }
        fn sample_multiplier(&self, _state: &mut PlayerState, pkg: &Package, current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier> {
            Ok(if mode == "NORMAL" {
                let percent = development::rogue_5_settlement_percent(pkg, outer.pointer("/buff/unlocked"), &current["game"])?;
                SampleMultiplier::percent(percent, true)
            } else { SampleMultiplier::display_only(BaseScoring::ROGUE_5_SPECIAL_DISPLAY_EFFICIENCY) })
        }
    }

    fn passed_with_sky_return(
        state: &mut PlayerState, pkg: &Package, current: &Value, brief: &Value, success: i64,
    ) -> Option<i64> {
        if current["game"]["mode"].as_str() != Some("NORMAL")
            || brief["mode"].as_str() != Some("NORMAL")
            || brief["over"].as_bool() != Some(true)
            || brief["success"].as_i64() != Some(success)
            || !matches!(success, 0 | 1)
        {
            return None;
        }
        let zone = current.pointer("/player/cursor/zone")?.as_i64()?;
        let key = zone.to_string();
        let base_id = format!("zone_{zone}");
        let map = current.pointer("/map/zones")?.as_object()?;
        let ordinary = map.get(&key)?;
        let id = ordinary["id"].as_str()?;
        if zone <= 0
            || ordinary["index"].as_i64() != Some(zone)
            || ordinary.get("type").is_some()
            || (id != base_id.as_str() && id != format!("{base_id}_b").as_str())
            || brief["endZoneId"].as_str() != Some(base_id.as_str())
        {
            return None;
        }

        // 天途额外层分只计入已核实的返回路径。
        let sky = current.pointer("/module/sky/zones")?.as_object()?;
        let private = crate::ext::ext_get(state, &["rlv2", "run", "sky"])?;
        let private_maps = private.get("maps")?.as_object()?;
        if private.get("entry").is_some() || sky.is_empty() || sky.len() != private_maps.len()
            || sky.contains_key(&key)
        {
            return None;
        }
        let mut sky_ids = Vec::with_capacity(sky.len());
        for (key, row) in sky {
            let authored_id = row["id"].as_str()?;
            let visible = map.get(key)?;
            let index = key.parse::<i64>().ok()?;
            let origin = private_maps.get(key)?["origin"].as_i64()?.to_string();
            if visible["id"].as_str() != Some(authored_id)
                || visible["type"].as_str() != Some("SP")
                || visible["index"].as_i64() != Some(index)
                || row["ap"].as_i64() != Some(0)
                || !row["nodes"].get(origin.as_str()).is_some_and(Value::is_object)
                || !visible["nodes"].get(origin.as_str()).is_some_and(Value::is_object)
            {
                return None;
            }
            sky_ids.push(authored_id);
        }

        let detail = pkg.rogue_detail("rogue_5")?;
        if sky_ids.iter().any(|id| !BaseScoring::FEISHI_RETURN_ZONES.contains(id)
            || detail.dict_record("Zones", id).and_then(|row| row.str("Id")) != Some(*id)) {
            return None;
        }
        let bonus = BaseScoring::FEISHI_RETURN_BONUS;
        let entered = crate::ext::ext_get(state, &["rlv2", "run", "enteredZones"])?;
        let entered = entered.as_object()?;
        let passed = match crate::ext::ext_get(state, &["rlv2", "run", "passedZones"]) {
            Some(value) => value.as_i64()?,
            None if zone == 1 => 0,
            None => return None,
        };
        if entered.len() != usize::try_from(passed).ok()?.checked_add(1)?
            || !entered.contains_key("zone_1")
            || !entered.contains_key(&base_id)
            || entered.values().any(|n| n.as_i64() != Some(1))
        {
            return None;
        }
        if success == 1 {
            let node = crate::rlv2::cursor_node(current)?.node;
            if node["zone_end"].as_bool() != Some(true)
                || mechanics::continues(current, zone)
                || training::rogue_5_ending(pkg, node["stage"].as_str()?)?.as_str()
                    != brief["ending"].as_str()?
            {
                return None;
            }
        }
        Some(passed.saturating_add(success).saturating_add(bonus))
    }
}
mod rogue_6 {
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
}
pub(in crate::rlv2) use {
    rogue_1::RULES as ROGUE_1, rogue_2::RULES as ROGUE_2, rogue_3::RULES as ROGUE_3,
    rogue_4::RULES as ROGUE_4, rogue_5::RULES as ROGUE_5, rogue_6::RULES as ROGUE_6,
};

/// Immutable runtime capabilities; numeric scoring remains in BaseScoring.
pub(in crate::rlv2) struct SettlementRules {
    pub(super) hooks: &'static dyn SettlementHooks,
    modes: SettlementModes,
    pub(super) summary: SummaryStyle,
    pub(super) floors: FloorScore,
    pub(super) exchange_receipts: Option<&'static [&'static str]>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum GrowthCurrency { None, Candles, Score }

#[derive(Clone, Copy)]
enum ReportScore { ExceptMonthly, Normal, ExceptPresets }

struct SettlementModes {
    credit_only_normal: bool,
    reports_applied_count: bool,
    report: ReportScore,
    track_monthly: bool,
    budget_from_content: bool,
    derive_remainder: bool,
    save_remainder: bool,
    growth_cost_score_cap: bool,
    freeze_special_accumulation: bool,
    candles: bool,
    pub(super) use_live_predefined_mode: bool,
}

impl SettlementModes {
    const DEFAULT: Self = Self {
        credit_only_normal: false, reports_applied_count: true, report: ReportScore::ExceptMonthly,
        track_monthly: false, budget_from_content: false, derive_remainder: false,
        save_remainder: true, growth_cost_score_cap: false, freeze_special_accumulation: false,
        candles: false, use_live_predefined_mode: false,
    };
}

pub(super) struct SummaryStyle {
    pub authored_end_zone: bool,
    pub from_last_visited_on_win: bool,
    pub seed_and_failure: bool,
    pub mission_addition: bool,
    pub show_explore_tools: bool,
    pub trace_recruit_record: bool,
}

impl SummaryStyle {
    const DEFAULT: Self = Self {
        authored_end_zone: false, from_last_visited_on_win: false, seed_and_failure: false,
        mission_addition: true, show_explore_tools: false, trace_recruit_record: true,
    };
}

#[derive(Clone, Copy)]
pub(super) enum FloorScore { Columns, Grid }

impl SettlementRules {
    const fn new(hooks: &'static dyn SettlementHooks) -> Self {
        Self {
            hooks, modes: SettlementModes::DEFAULT, summary: SummaryStyle::DEFAULT,
            floors: FloorScore::Columns, exchange_receipts: None,
        }
    }
}

pub(super) struct RecordPhase<'a, 'p, 'c> {
    pub state: &'a mut PlayerState,
    pub pkg: &'a crate::Context<'p>,
    pub current: &'c Value,
    pub outer: &'a mut Value,
    pub brief: &'c Value,
    pub record: &'c Value,
    pub normal: bool,
    pub success: bool,
    pub grade: i64,
    pub now: i64,
}

pub(super) struct ScoreInput<'a> {
    pub mode: &'a str,
    pub record: &'a Value,
    pub brief: &'a Value,
    pub success: i64,
    pub current: &'a Value,
}

pub(super) trait SettlementHooks: Sync {
    fn record(&self, _phase: RecordPhase<'_, '_, '_>) -> RuleResult { Ok(()) }
    /// Collection rewards precede predefined settlement; archival writes follow it.
    fn collection_samples(&self, _phase: RecordPhase<'_, '_, '_>, _available: i64) -> RuleResult<i64> { Ok(0) }
    fn archive(&self, _phase: RecordPhase<'_, '_, '_>) -> RuleResult { Ok(()) }
    fn after_medals(&self, _state: &mut PlayerState, _brief: &Value, _ordinary_win: bool) -> RuleResult { Ok(()) }
    fn growth_bonus(&self, _state: &mut PlayerState, _pkg: &Package, _outer: &mut Value, _detail: &Record<'_>) -> RuleResult { Ok(()) }
    fn score_zones(&self, _state: &mut PlayerState, _pkg: &Package, _input: &ScoreInput<'_>, passed: i64) -> i64 { passed }
    fn score_activity(&self, state: &mut PlayerState, _pkg: &Package, input: &ScoreInput<'_>, steps: i64) -> (i64, i64, i64) {
        (steps, progress_items(state, input.current), progress_recruits(state, input.current))
    }
    fn sample_multiplier(&self, state: &mut PlayerState, pkg: &Package, current: &Value, outer: &Value, mode: &str) -> RuleResult<SampleMultiplier>;
    fn verified_ending(&self, _state: &mut PlayerState, _pkg: &Package, _current: &Value, _zone: i64) -> RuleResult<Option<String>> { Ok(None) }
    fn failure_ending(&self, _state: &mut PlayerState) -> &'static str { "" }
    fn end_property(&self, _current: &Value, _fields: &mut Map<String, Value>) {}
    fn record_fields(&self, _state: &mut PlayerState, _current: &Value, _fields: &mut Map<String, Value>) {}
    fn history(&self, _state: &mut PlayerState, _brief: &Value, _record: &Value, _fields: &mut Map<String, Value>) -> bool { false }
}

/// Integer sample calculation is kept separate from the wire display ratio.
pub(super) struct SampleMultiplier { ratio: f64, percent: i64 }
impl SampleMultiplier {
    fn percent(percent: i64, eligible: bool) -> Self {
        Self { ratio: percent as f64 / 100.0, percent: if eligible { percent } else { 0 } }
    }
    fn display_only(ratio: f64) -> Self { Self { ratio, percent: 0 } }
    pub(super) fn apply(self, score: i64) -> (f64, i64) { (self.ratio, score.saturating_mul(self.percent) / 100) }
}

#[derive(Clone, Copy)]
pub(super) struct SettlementPolicy<'a> {
    pub topic: Topic,
    pub mode: &'a str,
}

impl<'a> SettlementPolicy<'a> {
    pub(super) fn new(theme: &str, mode: &'a str) -> RuleResult<Self> {
        Ok(Self { topic: Topic::parse(theme).ok_or_else(invalid)?, mode })
    }
    pub(super) fn rules(self) -> &'static SettlementRules { self.topic.profile().settlement }
    pub(super) fn normal(self) -> bool { self.mode == "NORMAL" }
    pub(super) fn monthly(self) -> bool { self.mode == "MONTH_TEAM" }
    pub(super) fn credits_regular_samples(self) -> bool { !self.rules().modes.credit_only_normal || self.normal() }
    pub(super) fn reports_applied_sample_count(self) -> bool { self.rules().modes.reports_applied_count }
    pub(super) fn growth_currency(self) -> GrowthCurrency {
        if self.rules().modes.candles { GrowthCurrency::Candles }
        else if self.normal() { GrowthCurrency::Score }
        else { GrowthCurrency::None }
    }
    pub(super) fn tracks_monthly_objectives(self, pkg: &Package, game: &Value) -> bool {
        self.rules().modes.track_monthly && crate::rlv2::monthly::mode_tracks_objectives(pkg, game)
    }
    pub(super) fn normal_score_budget(self) -> bool { self.rules().modes.budget_from_content }
    pub(super) fn uses_score_remainder(self) -> bool { self.rules().modes.derive_remainder }
    pub(super) fn save_operator_remainder(self) -> bool { self.rules().modes.save_remainder }
    pub(super) fn growth_cost_score_cap(self) -> bool { self.rules().modes.growth_cost_score_cap }
    pub(super) fn uses_live_predefined_mode(self) -> bool { self.rules().modes.use_live_predefined_mode }

    pub(super) fn reports_score(self) -> bool {
        self.credits_regular_samples() && match self.rules().modes.report {
            ReportScore::ExceptMonthly => !self.monthly(),
            ReportScore::Normal => self.normal(),
            ReportScore::ExceptPresets => !matches!(self.mode, "MONTH_TEAM" | "CHALLENGE"),
        }
    }

    pub(super) fn accumulate(self, before: i64, score: i64, cap: Option<i64>) -> i64 {
        if self.normal_score_budget() {
            before.saturating_add(if self.normal() { score } else { 0 })
        } else if self.rules().modes.freeze_special_accumulation && !self.normal() {
            before
        } else {
            advance_buff_score(before, score, cap)
        }
    }
}

fn traded_activity(state: &mut PlayerState, pkg: &Package, input: &ScoreInput<'_>, steps: i64) -> (i64, i64, i64) {
    // Equipment collections are not interchangeable with actual tool grants or spent relics.
    let obtained = crate::ext::ext_get_i64(state, &["rlv2", "record", "items"]).unwrap_or_else(|| {
        let held = input.record["relicList"].as_array().map_or_else(
            || super::relic_and_band(&input.current["inventory"]).1.len(), Vec::len,
        ) as i64;
        let tools = super::run_counter(state, &["rlv2", "run", "activeTools"]);
        let lost = super::lost_traded_relic_count(state, pkg, input.current);
        held.saturating_add(tools).saturating_add(lost)
    });
    (steps, obtained, progress_recruits(state, input.current))
}

pub(in crate::rlv2) mod predefined {
    use dtnext_rules_core::prelude::*;
    use crate::rlv2::*;

    pub(in crate::rlv2) struct Predefined<'a> {
        pub state: &'a mut PlayerState,
        pub pkg: &'a crate::Context<'a>,
        pub current: &'a Value,
        pub outer: &'a mut Value,
        pub theme: &'a str,
        pub now: i64,
    }

    fn grant(
        state: &mut PlayerState, pkg: &crate::Context<'_>, theme: &str, now: i64,
        row: &Record<'_>, field: &str,
    ) -> RuleResult<Vec<Value>> {
        let rewards = row.list(field)
            .map(|list| RewardBundle::from_list(pkg, list))
            .unwrap_or_default();
        let granted = (pkg.services.grant)(state, pkg, now, &rewards)?;
        if theme == "rogue_1" {
            return Ok(granted.reward_items);
        }
        Ok(rewards.into_iter().map(|item| match theme {
            "rogue_3" => json!({"id":item.id,"type":item.item_type,"count":item.count}),
            _ => json!({"id":item.id,"count":item.count,"type":item.item_type}),
        }).collect())
    }

    impl Predefined<'_> {
        pub(in crate::rlv2) fn challenge(self, brief: &Value, won: bool) -> RuleResult<Option<Value>> {
            let Self { state, pkg, current, outer, theme, now } = self;
            let id = match theme {
                "rogue_2" => some_or!(brief["predefined"].as_str(), return Ok(None)),
                "rogue_1" | "rogue_3" => some_or!(current["game"]["predefined"].as_str(), return Ok(None)),
                "rogue_4" | "rogue_5" => current["game"]["predefined"].str_or_empty(),
                _ => return Ok(None),
            };
            let detail = pkg.rogue_detail(theme);
            let (detail, row) = if theme == "rogue_4" {
                let detail = detail.or_internal("深入探索内容缺失")?;
                (detail, detail.dict_record("Challenges", id).or_bad_request("深入探索条目无效")?)
            } else {
                let detail = some_or!(detail, return Ok(None));
                (detail, some_or!(detail.dict_record("Challenges", id), return Ok(None)))
            };
            let before = if theme == "rogue_4" {
                outer["challenge"]["grade"][id].as_i64() == Some(2)
            } else {
                common::challenge_completed(outer, id)
            };
            let tasks = match theme {
                "rogue_4" => {
                    let ending = if won { brief["ending"].as_str() } else { None };
                    let missions = rogue_4_challenge::tasks(state, pkg, current, ending)?;
                    missions.array_items().map(|mission| {
                        json!({"taskId":mission["id"],"progress":mission["progress"]})
                    }).collect()
                }
                "rogue_5" => rogue_5_progress::settled_tasks(state, &row),
                "rogue_3" if !before => rogue_3_modes::challenge_tasks(state, pkg, current, &detail),
                "rogue_3" => Vec::new(),
                _ => {
                    let progress = if theme == "rogue_1" {
                        let (_, value, target) = some_or!(
                            rogue_1_opening::challenge_progress(state, &row, &current["player"]), return Ok(None)
                        );
                        json!([value, target])
                    } else {
                        brief["innerMissionProcess"].clone()
                    };
                    if before || progress.is_null() {
                        Vec::new()
                    } else {
                        vec![json!({"taskId":row.str("DefaultTaskId"),"progress":progress})]
                    }
                }
            };
            let repeat = matches!(theme, "rogue_4" | "rogue_5");
            let complete = (before && repeat) || (!tasks.is_empty() && tasks.iter().all(|task| {
                let value = task["progress"][0].as_i64();
                let target = task["progress"][1].as_i64();
                match theme {
                    "rogue_4" | "rogue_5" => value == target,
                    _ => value.zip(target).is_some_and(|(v, t)| t > 0 && v >= t),
                }
            }));
            let mut items = Vec::new();
            if theme == "rogue_4" && complete {
                outer["challenge"]["grade"][id] = json!(2);
                if outer["challenge"]["reward"][id].i64_or_zero() == 0 {
                    items = grant(state, pkg, theme, now, &row, "Rewards")?;
                    outer["challenge"]["reward"][id] = json!(1);
                }
                rogue_4_progress::sync_challenges(outer, &detail, now);
            } else if complete && !before {
                items = grant(state, pkg, theme, now, &row, "Rewards")?;
                if theme == "rogue_3" {
                    outer["challenge"]["grade"][id] = json!(2);
                    outer["challenge"]["reward"][id] = json!(1);
                    rogue_3_modes::sync_outer(pkg, &detail, outer, true, now);
                } else {
                    outer["challenge"]["reward"][id] = json!(1);
                    outer["challenge"]["grade"][id] = json!(2);
                }
            }
            match theme {
                "rogue_2" => rogue_2_modes::sync_outer(pkg, outer, now),
                "rogue_5" => rogue_5_progress::sync_challenges(&detail, outer),
                _ => {}
            }
            let mut score = 0;
            let mut record = false;
            if theme == "rogue_3" {
                score = crate::ext::ext_get_i64(state, &["rlv2", "run", "samiExp"]).unwrap_or(0).max(0);
                let best = &mut outer["challenge"]["highScore"][id];
                record = score > best.i64_or_zero();
                if record {
                    *best = json!(score);
                }
            }
            let mut result = json!({"items":items,"before":before,"complete":complete,"tasks":tasks,
                "score":score,"isHighScore":record});
            if !repeat {
                result["mission"] = json!({"before":before,"complete":complete,"process":result["tasks"][0]["progress"]});
            }
            Ok(Some(result))
        }

        pub(in crate::rlv2) fn month_team(self, points: i64, cap: i64) -> RuleResult<Option<Value>> {
            let Self { state, pkg, current, outer, theme, now } = self;
            let id = match theme {
                "rogue_1" | "rogue_2" | "rogue_3" => some_or!(current["game"]["predefined"].as_str(), return Ok(None)),
                _ => current["game"]["predefined"].str_or_empty(),
            };
            let detail = some_or!(pkg.rogue_detail(theme), return Ok(None));
            let row = some_or!(detail.dict_record("MonthSquad", id), return Ok(None));
            let start = current["game"]["start"].as_i64().unwrap_or(now);
            if monthly::month_available(pkg, theme, &row, start) {
                monthly::project_chat(state, pkg, theme, &detail, &row, current, outer);
            }
            let floor = || current["map"]["zones"].object_values()
                .filter_map(|zone| zone["id"].as_str()?.strip_prefix("zone_")?.parse::<i64>().ok())
                .max().unwrap_or(0);
            let practitioner = matches!(theme, "rogue_4" | "rogue_5" | "rogue_6");
            let (progress, target) = if practitioner {
                some_or!(monthly::practitioner_progress(state, pkg, &detail, start, theme, id, outer), return Ok(None))
            } else if theme == "rogue_3" {
                let target = some_or!(monthly::month_objective(pkg, &detail, theme, id, start), return Ok(None)).goal;
                let delta = crate::ext::ext_get_i64(state, &["rlv2", "run", "samiInterviewTask"]).unwrap_or(0);
                let previous = outer["monthTeam"]["mission"][id][0].i64_or_zero().max(0);
                let progress = if outer["monthTeam"]["reward"][id].as_i64() == Some(1) {
                    previous
                } else {
                    previous.saturating_add(delta).max(0)
                };
                outer["monthTeam"]["mission"][id] = json!([progress, target]);
                (progress, target)
            } else {
                let target = row.str("ZoneId").and_then(|id| id.strip_prefix("zone_")?.parse::<i64>().ok()).unwrap_or(3);
                let reached = if theme == "rogue_1" { current["player"]["cursor"]["zone"].i64_or_zero() } else { floor() };
                if theme == "rogue_2" {
                    rogue_2_modes::sync_outer(pkg, outer, now);
                }
                (reached, target)
            };
            let before = outer["monthTeam"]["reward"][id].as_i64() == Some(1);
            let complete = if before { practitioner } else { progress >= target };
            let mut items = Vec::new();
            let mut to = points;
            if complete && !before {
                items = grant(state, pkg, theme, now, &row, "Items")?;
                outer["monthTeam"]["reward"][id] = json!(1);
                let active = match theme {
                    "rogue_1" | "rogue_3" => pkg.rogue_topic(theme).and_then(|topic| topic.i64("FullStoredTime"))
                        .is_some_and(|end| now < end) && row.i64("EndTime").is_some_and(|end| now < end),
                    "rogue_2" => rogue_2_modes::awards_samples(pkg, &row, now),
                    _ => monthly::update_id(pkg, &detail, theme, now).is_some()
                        && row.i64("EndTime").is_some_and(|end| now < end),
                };
                if active {
                    let limit = if theme == "rogue_1" { sample_cap(pkg, theme, now).unwrap_or(i64::MAX) } else { cap };
                    to = points.saturating_add(row.i64_or_zero("TokenRewardNum")).min(limit).max(points);
                }
            }
            let process = if theme == "rogue_6" { json!([progress]) } else { json!([progress, target]) };
            if practitioner {
                outer["monthTeam"]["mission"][id] = process.clone();
            }
            Ok(Some(json!({
                "bp":{"cnt":to-points,"from":points,"to":to},"gp":0,"items":items,
                "mission":{"before":before,"complete":complete,"process":process},
            })))
        }
    }
}
