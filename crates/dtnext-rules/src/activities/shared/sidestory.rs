pub(in crate::activities) mod battle;
mod stages;

pub(in crate::activities) use stages::{
    Archive, SideStoryStages, archive_open, archive_unlocked, edition_suffix,
    seed_player_entries, seed_resolved_stage, seed_stage_entries, seed_static_entries, stage_cleared,
    stage_state, stage_valid, valid_at,
};

macro_rules! story_stages {
    ($prefix:expr, $zones:expr, $archive:expr;
        active: $active:expr, entered: $entered:expr, allowed: $allowed:expr,
        $(entries: $entries:expr,)? $(favor: $favor:expr,)?
    ) => {
        pub(in crate::activities) const STAGES: $crate::activities::shared::sidestory::SideStoryStages =
            $crate::activities::shared::sidestory::SideStoryStages {
                prefix: $prefix, zone_prefixes: $zones, retro: $archive,
                active_id: $active, entered: $entered, allowed: $allowed,
            };

        pub fn stage_belongs(stage: &str) -> bool {
            STAGES.belongs(stage)
        }

        $(pub(crate) fn seed_stage_entries(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
            STAGES.seed_entries(state, package, now, $entries)
        })?

        $(pub(crate) fn favor_bonus(package: &Package, stage: &str, started: i64, character: &str) -> bool {
            stage_belongs(stage) && (STAGES.active_id)(package, started).is_some() && $favor.contains(&character)
        })?
    };
}

pub(in crate::activities) use story_stages;

use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
use super::battle::BattleStage;
use dtnext_rules_core::activity::wallet::ActivityWallet;
use dtnext_rules_core::prelude::*;
use crate::{act54side, act55side, arkodc};

/// 固定商店按代币和商店 ID 双向查找，故事集的钱包仍由内容包动态构造。
pub(crate) struct SideStory {
    pub kind: BattleStage,
    belongs: fn(&str) -> bool,
    pub open: fn(&Package, &str, i64) -> bool,
    pub favor_bonus: fn(&Package, &str, i64, &str) -> bool,
    pub allow_retro: bool,
    pub wallet: ActivityWallet<'static>,
    rewarding: fn(&Package, i64) -> bool,
    entered: fn(&mut PlayerState) -> bool,
}

const STORIES: &[SideStory] = &[
    SideStory {
        kind: BattleStage::ArkOdc,
        belongs: arkodc::stage_belongs,
        open: arkodc::stage_open,
        favor_bonus: arkodc::favor_bonus,
        allow_retro: false,
        wallet: arkodc::WALLET,
        rewarding: arkodc::rewarding,
        entered: arkodc::entered,
    },
    SideStory {
        kind: BattleStage::Act54Side,
        belongs: act54side::stage_belongs,
        open: act54side::stage_open,
        favor_bonus: act54side::favor_bonus,
        allow_retro: true,
        wallet: act54side::WALLET,
        rewarding: act54side::rewarding,
        entered: act54side::entered,
    },
    SideStory {
        kind: BattleStage::Act55Side,
        belongs: act55side::stage_belongs,
        open: act55side::stage_open,
        favor_bonus: act55side::favor_bonus,
        allow_retro: false,
        wallet: act55side::WALLET,
        rewarding: act55side::rewarding,
        entered: act55side::entered,
    },
];

impl SideStory {
    pub fn for_stage(stage: &str) -> Option<&'static Self> {
        STORIES.iter().find(|entry| (entry.belongs)(stage))
    }

    pub fn standard_stage(&self, stage: &str) -> bool {
        // 两场专属战斗也属于活动，但不能通过普通关卡入口发起。
        self.kind != BattleStage::ArkOdc || arkodc::standard_stage(stage)
    }

    pub fn can_start(&self, state: &mut PlayerState, stage: &str) -> bool {
        self.standard_stage(stage) && (self.entered)(state)
    }

    pub fn for_shop(shop: &str) -> Option<&'static Self> {
        STORIES.iter().find(|entry| entry.wallet.shop == shop)
    }

    pub fn can_purchase(&self, state: &mut PlayerState, package: Option<&Package>, now: i64) -> bool {
        package.is_some_and(|package| (self.rewarding)(package, now)) && (self.entered)(state)
    }

    pub fn grant(state: &mut PlayerState, reward: &RewardBundle) -> RuleResult<bool> {
        let entry = some_or!(STORIES.iter().find(|entry| entry.wallet.token == reward.id), return Ok(false));
        entry.wallet.credit(state, reward.count)?;
        Ok(true)
    }
}

pub(in crate::activities) fn lucky_furniture(
    package: &Package,
    sample: u64,
    theme_ids: &[&str],
) -> Option<RewardBundle> {
    let themes = package
        .root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?
        .table("CustomData")?
        .list("Themes")?;
    // Retain table order, including repeated furniture entries, for replay stability.
    let mut pool = Vec::new();
    for theme in themes.records() {
        if !theme.str("Key").is_some_and(|id| theme_ids.contains(&id)) {
            continue;
        }
        if let Some(items) = theme.table("Value").and_then(|row| row.list("Furnitures")) {
            pool.extend((0..items.len()).filter_map(|index| items.str(index)));
        }
    }
    let index = sample.checked_rem(pool.len() as u64)? as usize;
    Some(RewardBundle::new(pool[index], 1, "FURN"))
}
