//! Registration points for battle lifecycle capabilities.

pub(crate) mod experience;
pub(crate) mod finish;
pub(crate) mod start;

use crate::runtime::profile::Topic;

pub(crate) use super::rewards::claim;
pub(crate) use super::outcome::report;
use {finish::FinishRules, start::StartRules};
use super::rewards::RewardRules;

pub(crate) struct BattleRules {
    pub(super) start: &'static dyn StartRules,
    pub(super) finish: &'static dyn FinishRules,
    pub(crate) claim: &'static dyn claim::ClaimRules,
    pub(super) rewards: &'static dyn RewardRules,
    pub(super) report: &'static dyn report::ReportRules,
}

impl BattleRules {
    const fn new<T: FinishRules + RewardRules + claim::ClaimRules + report::ReportRules + 'static>(
        start: &'static dyn StartRules,
        hooks: &'static T,
    ) -> Self {
        Self { start, finish: hooks, claim: hooks, rewards: hooks, report: hooks }
    }

    pub(crate) fn for_theme(theme: &str) -> &'static Self {
        Topic::parse(theme).map_or(&LEGACY, |topic| topic.profile().battle)
    }
}

const LEGACY: BattleRules = BattleRules::new(&start::Legacy, &finish::Legacy);
pub(crate) const ROGUE_1: BattleRules = BattleRules::new(&start::Rogue1, &finish::Rogue1);
pub(crate) const ROGUE_2: BattleRules = BattleRules::new(&start::Rogue2, &finish::Rogue2);
pub(crate) const ROGUE_3: BattleRules = BattleRules::new(&start::Rogue3, &finish::Rogue3);
pub(crate) const ROGUE_4: BattleRules = BattleRules::new(&start::Rogue4, &finish::Rogue4);
pub(crate) const ROGUE_5: BattleRules = BattleRules::new(&start::Rogue5, &finish::Rogue5);
pub(crate) const ROGUE_6: BattleRules = BattleRules::new(&start::Rogue6, &finish::Rogue6);
