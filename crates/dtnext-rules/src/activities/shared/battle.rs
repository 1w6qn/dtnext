use super::sidestory::SideStory;
use dtnext_rules_core::prelude::*;
use serde::{de::DeserializeOwned, Serialize};
use crate::ext::{ext_read, ext_remove, ext_write};
use dtnext_rules_core::activity::boss_rush_stage_belongs;

use crate::{
    act5d0, act9d0, act12side, act19side, act24side, act25side, act29side, act32side,
    act36side, act38side, act42side, act44side, act46side, act_dp,
    football, vec_break, RewardBundle,
};

pub struct BattleStarted {
    pub battle_id: String,
}

pub(in crate::activities) struct BattleSlot<'a, const N: usize = 2> {
    pending: [&'a str; N],
    receipt: [&'a str; N],
    preload: bool,
}

pub(in crate::activities) enum Report<B, F> {
    Pending(B, Value),
    Retry(Option<F>),
}

impl<'a, const N: usize> BattleSlot<'a, N> {
    pub const fn new(pending: [&'a str; N], receipt: [&'a str; N]) -> Self {
        Self { pending, receipt, preload: false }
    }

    pub fn preload_receipt(mut self) -> Self {
        self.preload = true;
        self
    }

    pub fn start(&self, state: &mut PlayerState, battle: &impl Serialize) -> RuleResult {
        ext_write(state, &self.pending, battle)?;
        Ok(())
    }

    pub fn resolve<B: DeserializeOwned, R: DeserializeOwned, F>(
        &self,
        state: &mut PlayerState,
        verify: impl Fn(&B) -> Option<Value>,
        unpack: impl FnOnce(R) -> Option<(B, F)>,
    ) -> RuleResult<Report<B, F>> {
        let pending = ext_read::<B>(state, &self.pending)?;
        let saved = self.preload.then(|| ext_read::<R>(state, &self.receipt)).transpose()?;
        if let Some(battle) = pending {
            if let Some(report) = verify(&battle) {
                return Ok(Report::Pending(battle, report));
            }
        }
        let receipt = match saved {
            Some(saved) => saved,
            None => ext_read(state, &self.receipt)?,
        };
        Ok(Report::Retry(receipt.and_then(unpack)
            .and_then(|(battle, result)| verify(&battle).map(|_| result))))
    }

    pub fn settle<R: Serialize>(&self, state: &mut PlayerState, receipt: R) -> RuleResult<R> {
        ext_write(state, &self.receipt, &receipt)?;
        ext_remove(state, &self.pending)?;
        Ok(receipt)
    }
}

pub(crate) struct GrantedBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub now: i64,
    pub squad: &'a Value,
    pub stats: &'a Value,
    pub first_rewards: &'a [RewardBundle],
    pub drop_rewards: &'a [RewardBundle],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BattleStage {
    Act5d0,
    Act12Side,
    Act19Side,
    Act24Side,
    Act25Side,
    Act29Side,
    Act32Side,
    Act36Side,
    Act38Side,
    Act42Side,
    Act44Side,
    Act46Side,
    ArkOdc,
    Act54Side,
    Act55Side,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BattleReport {
    Standard,
    MergeStats,
    MergeStatsAndKills,
}

impl BattleStage {
    pub fn classify(stage: &str) -> Self {
        use BattleStage::*;
        match stage {
            id if act5d0::stage_belongs(id) => Act5d0,
            id if act12side::is_stage(id) => Act12Side,
            id if act19side::stage_belongs(id) => Act19Side,
            id if act24side::is_stage(id) => Act24Side,
            id if act25side::content::stage_belongs(id) => Act25Side,
            id if act29side::stage_belongs(id) => Act29Side,
            id if act32side::stage_belongs(id) => Act32Side,
            id if act36side::is_stage(id) => Act36Side,
            id if act38side::stage_belongs(id) => Act38Side,
            id if act42side::stage_belongs(id) => Act42Side,
            id if act44side::stage_belongs(id) => Act44Side,
            id if act46side::stage_belongs(id) => Act46Side,
            _ => SideStory::for_stage(stage)
                .filter(|story| story.standard_stage(stage))
                .map_or(Other, |story| story.kind),
        }
    }

    pub fn report(self) -> BattleReport {
        use BattleStage::*;
        match self {
            Act32Side | ArkOdc => BattleReport::MergeStatsAndKills,
            Act5d0 | Act19Side | Act25Side | Act29Side | Act36Side | Act38Side | Act42Side
            | Act46Side | Act55Side => BattleReport::MergeStats,
            Act12Side | Act24Side | Act44Side | Act54Side | Other => BattleReport::Standard,
        }
    }
}

pub(crate) struct MedalEvent {
    pub time: i64,
    pub single_time: i64,
    /// 无专属窗口时由勋章域按关卡归属和共享勋章组判断。
    pub open: Option<bool>,
    pub partial_stages: bool,
    pub partial_counters: bool,
}

impl MedalEvent {
    pub fn resolve(
        package: &Package,
        stage: &str,
        stage_activity: Option<&str>,
        rank: i64,
        started_at: i64,
        now: i64,
    ) -> Option<Self> {
        use BattleStage::*;
        let act_dp = act_dp::stage_belongs(package, stage);
        if !rank_passed(rank) && !(act_dp && rank == 1) {
            return None;
        }
        let kind = BattleStage::classify(stage);
        let shared = act9d0::uses_shared_stages(package, stage);
        let vec_break = vec_break::stage_belongs(package, stage);
        let (time, open) = if shared {
            let edition = act9d0::edition_for_stage(package, stage, started_at);
            (started_at, Some(edition.is_some()))
        } else {
            let at_start = |open| (started_at, Some(open));
            match kind {
                Act19Side => at_start(act19side::edition_at(package, started_at, false).is_some()),
                Act25Side => at_start(act25side::content::edition_at(package, started_at, false).is_some()),
                Act29Side => at_start(act29side::active_id(package, started_at).is_some()),
                Act38Side => at_start(act38side::edition_at(package, started_at, false).is_some()),
                Act42Side => at_start(act42side::content::edition_at(package, started_at, false).is_some()),
                Act44Side => at_start(act44side::edition_at(package, started_at, false).is_some()),
                Act46Side => at_start(act46side::edition_at(package, started_at, false).is_some()),
                ArkOdc | Act54Side | Act55Side => {
                    let story = SideStory::for_stage(stage).expect("classified Side Story");
                    at_start((story.open)(package, stage, started_at))
                }
                Act24Side => {
                    let at = if stage_activity == Some(act24side::COLLAB_SEQUEL) { started_at } else { now };
                    (at, act24side::stage_open(package, stage, at))
                }
                Act12Side => (now, Some(act12side::active_id(package, now).is_some())),
                Act36Side => (started_at, None),
                Act5d0 | Act32Side | Other => {
                    let mode = vec_break || act_dp || boss_rush_stage_belongs(package, stage)
                        || football::stage_belongs(package, stage);
                    (if mode { started_at } else { now }, None)
                }
            }
        };
        Some(Self {
            time,
            // 单场活动统计沿用结算时间，共用别传关卡才按开战时的期次门控。
            single_time: if shared { started_at } else { now },
            open,
            partial_stages: vec_break || matches!(kind, Act19Side | ArkOdc | Act55Side),
            partial_counters: vec_break || act_dp || kind == ArkOdc,
        })
    }
}
