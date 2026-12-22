//! Registration points for battle lifecycle capabilities.
use crate::rlv2::runtime::profile::Topic;

pub(in crate::rlv2) mod claim;
pub(super) mod start;
pub(super) mod finish;
pub(super) mod report;
use {finish::FinishRules, start::StartRules};
use super::rewards::RewardRules;

pub(in crate::rlv2) struct BattleRules {
    pub(super) start: &'static dyn StartRules,
    pub(super) finish: &'static dyn FinishRules,
    pub(in crate::rlv2) claim: &'static dyn claim::ClaimRules,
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

    pub(in crate::rlv2) fn for_theme(theme: &str) -> &'static Self {
        Topic::parse(theme).map_or(&LEGACY, |topic| topic.profile().battle)
    }
}

const LEGACY: BattleRules = BattleRules::new(&start::Legacy, &finish::Legacy);
pub(in crate::rlv2) const ROGUE_1: BattleRules = BattleRules::new(&start::Rogue1, &finish::Rogue1);
pub(in crate::rlv2) const ROGUE_2: BattleRules = BattleRules::new(&start::Rogue2, &finish::Rogue2);
pub(in crate::rlv2) const ROGUE_3: BattleRules = BattleRules::new(&start::Rogue3, &finish::Rogue3);
pub(in crate::rlv2) const ROGUE_4: BattleRules = BattleRules::new(&start::Rogue4, &finish::Rogue4);
pub(in crate::rlv2) const ROGUE_5: BattleRules = BattleRules::new(&start::Rogue5, &finish::Rogue5);
pub(in crate::rlv2) const ROGUE_6: BattleRules = BattleRules::new(&start::Rogue6, &finish::Rogue6);
