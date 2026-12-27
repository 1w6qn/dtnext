//! One candidate state for an action. The shard, not the rule engine, owns durable commit and delivery.
use dtnext_rules_core::prelude::*;

pub(in crate::rlv2) mod opening;
pub(in crate::rlv2) mod profile {
    //! Static engine capabilities. Authored quantities, IDs, dates and grade rows stay in the selected package.
    use super::opening::{self, OpeningRecipe};
    use crate::rlv2::{battle, economy, expedition, exploration, settle};
    use dtnext_rules_core::prelude::*;

    pub(in crate::rlv2) use crate::rlv2::choice::policy as choice;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    #[repr(u8)]
    pub(in crate::rlv2) enum Topic {
        Rogue1,
        Rogue2,
        Rogue3,
        Rogue4,
        Rogue5,
        Rogue6,
    }

    impl Topic {
        pub(in crate::rlv2) const ALL: [Self; 6] = [
            Self::Rogue1,
            Self::Rogue2,
            Self::Rogue3,
            Self::Rogue4,
            Self::Rogue5,
            Self::Rogue6,
        ];

        pub(in crate::rlv2) fn parse(id: &str) -> Option<Self> {
            Self::ALL.into_iter().find(|topic| topic.id() == id)
        }

        pub(in crate::rlv2) const fn id(self) -> &'static str {
            [
                "rogue_1", "rogue_2", "rogue_3", "rogue_4", "rogue_5", "rogue_6",
            ][self as usize]
        }

        pub(in crate::rlv2) const fn profile(self) -> &'static Profile {
            &PROFILES[self as usize]
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(in crate::rlv2) enum Mode {
        Easy,
        Normal,
        Monthly,
        Challenge,
    }

    impl Mode {
        pub(in crate::rlv2) fn parse(input: &str) -> Option<Self> {
            match input.trim().to_ascii_uppercase().as_str() {
                "EASY" | "1" => Some(Self::Easy),
                "NORMAL" | "2" => Some(Self::Normal),
                "MONTH_TEAM" | "5" => Some(Self::Monthly),
                "CHALLENGE" | "6" => Some(Self::Challenge),
                _ => None,
            }
        }

        pub(in crate::rlv2) const fn id(self) -> &'static str {
            match self {
                Self::Easy => "EASY",
                Self::Normal => "NORMAL",
                Self::Monthly => "MONTH_TEAM",
                Self::Challenge => "CHALLENGE",
            }
        }

        pub(in crate::rlv2) const fn preset(self) -> bool {
            matches!(self, Self::Monthly | Self::Challenge)
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(in crate::rlv2) enum BandOrder {
        Any,
        RequireFront,
        WaitForFront,
        GridOpening,
    }

    pub(in crate::rlv2) struct Profile {
        pub opening: &'static OpeningRecipe,
        pub choice: choice::ChoiceRules,
        pub exploration: &'static exploration::policy::ExplorationRules,
        pub expedition: expedition::policy::ExpeditionRules,
        pub economy: &'static economy::policy::EconomyRules,
        pub battle: &'static battle::policy::BattleRules,
        pub settlement: &'static settle::policy::SettlementRules,
        pub stash_recruit: bool,
        pub band_order: BandOrder,
        pub abort_opening: Option<fn(&mut PlayerState) -> RuleResult>,
        pub refresh_mission: Option<fn(&mut PlayerState, &Package) -> RuleResult>,
        refresh_after_trade: bool,
    }

    const PROFILES: [Profile; 6] = [
        Profile {
            opening: &opening::ROGUE_1,
            choice: choice::ROGUE_1,
            exploration: &exploration::policy::ROGUE_1,
            expedition: expedition::policy::ROGUE_1,
            economy: &economy::policy::ROGUE_1,
            battle: &battle::policy::ROGUE_1,
            settlement: &settle::policy::ROGUE_1,
            stash_recruit: false,
            band_order: BandOrder::RequireFront,
            abort_opening: Some(crate::rlv2::settle::clear_current),
            refresh_after_trade: false,
            refresh_mission: None,
        },
        Profile {
            opening: &opening::ROGUE_2,
            choice: choice::ROGUE_2,
            exploration: &exploration::policy::ROGUE_2,
            expedition: expedition::policy::ROGUE_2,
            economy: &economy::policy::ROGUE_2,
            battle: &battle::policy::ROGUE_2,
            settlement: &settle::policy::ROGUE_2,
            stash_recruit: false,
            band_order: BandOrder::WaitForFront,
            abort_opening: None,
            refresh_after_trade: false,
            refresh_mission: None,
        },
        Profile {
            opening: &opening::ROGUE_3,
            choice: choice::ROGUE_3,
            exploration: &exploration::policy::ROGUE_3,
            expedition: expedition::policy::ROGUE_3,
            economy: &economy::policy::ROGUE_3,
            battle: &battle::policy::ROGUE_3,
            settlement: &settle::policy::ROGUE_3,
            stash_recruit: false,
            band_order: BandOrder::WaitForFront,
            abort_opening: Some(crate::rlv2::settle::clear_current),
            refresh_after_trade: true,
            refresh_mission: Some(crate::rlv2::rogue_3_modes::refresh_investigation_tasks),
        },
        Profile {
            opening: &opening::ROGUE_4,
            choice: choice::ROGUE_4,
            exploration: &exploration::policy::ROGUE_4,
            expedition: expedition::policy::ROGUE_4,
            economy: &economy::policy::ROGUE_4,
            battle: &battle::policy::ROGUE_4,
            settlement: &settle::policy::ROGUE_4,
            stash_recruit: false,
            band_order: BandOrder::Any,
            abort_opening: Some(crate::rlv2::settle::clear_current),
            refresh_after_trade: false,
            refresh_mission: Some(crate::rlv2::rogue_4_challenge::update),
        },
        Profile {
            opening: &opening::ROGUE_5,
            choice: choice::ROGUE_5,
            exploration: &exploration::policy::ROGUE_5,
            expedition: expedition::policy::ROGUE_5,
            economy: &economy::policy::ROGUE_5,
            battle: &battle::policy::ROGUE_5,
            settlement: &settle::policy::ROGUE_5,
            stash_recruit: true,
            band_order: BandOrder::Any,
            abort_opening: Some(crate::rlv2::settle::clear_current),
            refresh_after_trade: true,
            refresh_mission: Some(crate::rlv2::rogue_5_progress::update_challenge),
        },
        Profile {
            opening: &opening::ROGUE_6,
            choice: choice::ROGUE_6,
            exploration: &exploration::policy::ROGUE_6,
            expedition: expedition::policy::ROGUE_6,
            economy: &economy::policy::ROGUE_6,
            battle: &battle::policy::ROGUE_6,
            settlement: &settle::policy::ROGUE_6,
            stash_recruit: true,
            band_order: BandOrder::GridOpening,
            abort_opening: Some(crate::rlv2::rogue_6_opening::abort),
            refresh_after_trade: false,
            refresh_mission: None,
        },
    ];

    pub(in crate::rlv2) fn refresh_trade_missions(
        state: &mut PlayerState,
        pkg: &Package,
    ) -> RuleResult {
        if let Some(refresh) = crate::rlv2::common::current_theme(state)
            .as_deref()
            .and_then(Topic::parse)
            .map(Topic::profile)
            .filter(|profile| profile.refresh_after_trade)
            .and_then(|profile| profile.refresh_mission)
        {
            refresh(state, pkg)?;
        }
        Ok(())
    }
}
pub(in crate::rlv2) mod pending;
mod action;
pub(in crate::rlv2) use action::{ActionContext, take_player};

/// A module acting on the full run takes ownership of the live player until it returns.
/// The preceding projection is used only for reads about the originating node.
pub(in crate::rlv2) fn with_player<T>(
    current: &mut Value,
    player: &mut Value,
    apply: impl FnOnce(&mut Value) -> T,
) -> T {
    std::mem::swap(&mut current["player"], player);
    let result = apply(current);
    std::mem::swap(&mut current["player"], player);
    result
}


pub(in crate::rlv2) enum Decision<T> {
    Commit(T),
    Unchanged(T),
}

pub(in crate::rlv2) struct RunTxn;

impl RunTxn {
    // Some commands reject a choice with Ok(unchanged). A savepoint is necessary
    // only there: errors already abort the enclosing shard request.
    pub(in crate::rlv2) fn decide<T>(
        state: &mut PlayerState,
        apply: impl FnOnce(&mut PlayerState) -> RuleResult<Decision<T>>,
    ) -> RuleResult<T> {
        let mut candidate = state.fork();
        match apply(&mut candidate)? {
            Decision::Commit(result) => {
                *state = candidate;
                Ok(result)
            }
            Decision::Unchanged(result) => Ok(result),
        }
    }

    pub(in crate::rlv2) fn resolve<T>(
        state: &mut PlayerState,
        pkg: &Package,
        apply: impl FnOnce(&mut PlayerState) -> RuleResult<T>,
    ) -> RuleResult<T> {
        super::common::require_current_settlement_policy(state, pkg)?;
        let result = apply(state)?;
        super::common::refresh_missions(state, pkg)?;
        Ok(result)
    }
}
