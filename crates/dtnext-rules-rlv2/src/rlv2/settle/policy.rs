use super::{advance_buff_score, invalid};
use crate::rlv2::runtime::profile::Topic;
use dtnext_rules_core::prelude::*;

#[derive(Clone, Copy)]
pub(super) struct SettlementPolicy<'a> {
    pub topic: Topic,
    pub mode: &'a str,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum GrowthCurrency {
    None,
    Candles,
    Score,
}

impl<'a> SettlementPolicy<'a> {
    pub(super) fn new(theme: &str, mode: &'a str) -> RuleResult<Self> {
        Ok(Self {
            topic: Topic::parse(theme).ok_or_else(invalid)?,
            mode,
        })
    }

    pub(super) fn normal(self) -> bool {
        self.mode == "NORMAL"
    }
    pub(super) fn monthly(self) -> bool {
        self.mode == "MONTH_TEAM"
    }
    pub(super) fn challenge(self) -> bool {
        self.mode == "CHALLENGE"
    }
    pub(super) fn credits_regular_samples(self) -> bool {
        self.topic != Topic::Rogue5 || self.normal()
    }
    pub(super) fn reports_applied_sample_count(self) -> bool {
        self.topic != Topic::Rogue2
    }

    pub(super) fn growth_currency(self) -> GrowthCurrency {
        if self.topic == Topic::Rogue1 {
            GrowthCurrency::Candles
        } else if self.normal() {
            GrowthCurrency::Score
        } else {
            GrowthCurrency::None
        }
    }

    pub(super) fn tracks_monthly_objectives(self) -> bool {
        matches!(self.topic, Topic::Rogue4 | Topic::Rogue5 | Topic::Rogue6) && self.normal()
    }

    pub(super) fn normal_score_budget(self) -> bool {
        matches!(self.topic, Topic::Rogue4 | Topic::Rogue5 | Topic::Rogue6)
    }

    pub(super) fn uses_score_remainder(self) -> bool {
        matches!(self.topic, Topic::Rogue2 | Topic::Rogue3 | Topic::Rogue4)
    }

    pub(super) fn save_operator_remainder(self) -> bool {
        self.topic != Topic::Rogue3
    }

    pub(super) fn reports_score(self) -> bool {
        if !self.credits_regular_samples() {
            return false;
        }
        match self.topic {
            Topic::Rogue1 | Topic::Rogue2 | Topic::Rogue6 => !self.monthly(),
            Topic::Rogue3 => self.normal(),
            Topic::Rogue4 => !(self.monthly() || self.challenge()),
            Topic::Rogue5 => true,
        }
    }

    pub(super) fn accumulate(self, before: i64, score: i64, cap: Option<i64>) -> i64 {
        if self.normal_score_budget() {
            before.saturating_add(if self.normal() { score } else { 0 })
        } else if self.topic == Topic::Rogue2 && !self.normal() {
            before
        } else {
            advance_buff_score(before, score, cap)
        }
    }
}
