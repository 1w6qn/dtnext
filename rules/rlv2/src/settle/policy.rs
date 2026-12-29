pub(crate) mod predefined;
mod rogue_1;
mod rogue_2;
mod rogue_3;
mod rogue_4;
mod rogue_5;
mod rogue_6;

use super::{BaseScoring, advance_buff_score, invalid};
use crate::runtime::profile::Topic;
use dtnext_rules_core::prelude::*;

pub(crate) use {
    rogue_1::RULES as ROGUE_1, rogue_2::RULES as ROGUE_2, rogue_3::RULES as ROGUE_3,
    rogue_4::RULES as ROGUE_4, rogue_5::RULES as ROGUE_5, rogue_6::RULES as ROGUE_6,
};

/// Immutable runtime capabilities; numeric scoring remains in BaseScoring.
pub(crate) struct SettlementRules {
    pub(super) hooks: &'static dyn SettlementHooks,
    modes: SettlementModes,
    pub(super) summary: SummaryStyle,
    pub(super) floors: FloorScore,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum GrowthCurrency { None, Candles, Score }

#[derive(Clone, Copy)]
enum ReportScore { ExceptMonthly, Normal, ExceptPresets }

struct SettlementModes {
    credit_only_normal: bool,
    reports_applied_count: bool,
    report: ReportScore,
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
        credit_only_normal: false, reports_applied_count: false, report: ReportScore::ExceptMonthly,
        budget_from_content: false, derive_remainder: false,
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
            floors: FloorScore::Columns,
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
    pub visited_zones: i64,
    pub success: i64,
    pub current: &'a Value,
}

pub(super) trait SettlementHooks: Sync {
    fn record(&self, _phase: RecordPhase<'_, '_, '_>) -> RuleResult { Ok(()) }
    fn archive(&self, p: RecordPhase<'_, '_, '_>) -> RuleResult {
        crate::archive::relics::record(
            p.state, p.pkg, p.current, p.outer, p.brief, p.record, p.success, p.now,
        )
    }
    fn after_medals(&self, _state: &mut PlayerState, _brief: &Value, _ordinary_win: bool) -> RuleResult { Ok(()) }
    fn growth_bonus(&self, _state: &mut PlayerState, _pkg: &Package, _outer: &mut Value, _detail: &Record<'_>) -> RuleResult { Ok(()) }
    fn score_zones(&self, _state: &mut PlayerState, _input: &ScoreInput<'_>, passed: i64) -> i64 { passed }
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
        if self.rules().modes.candles {
            // 古堡 2125 蜡烛已满仍累计本局 31 分，GpScoreRatio 为 0。
            before.saturating_add(score)
        } else if self.normal_score_budget() {
            before.saturating_add(if self.normal() { score } else { 0 })
        } else if self.rules().modes.freeze_special_accumulation && !self.normal() {
            before
        } else {
            advance_buff_score(before, score, cap)
        }
    }
}
