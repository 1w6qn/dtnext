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
        Hard,
        Monthly,
        Challenge,
    }

    impl Mode {
        pub(in crate::rlv2) fn parse(input: &str) -> Option<Self> {
            match input.trim().to_ascii_uppercase().as_str() {
                "EASY" | "1" => Some(Self::Easy),
                "NORMAL" | "2" => Some(Self::Normal),
                "HARD" | "3" => Some(Self::Hard),
                "MONTH_TEAM" | "5" => Some(Self::Monthly),
                "CHALLENGE" | "6" => Some(Self::Challenge),
                _ => None,
            }
        }

        pub(in crate::rlv2) const fn id(self) -> &'static str {
            match self {
                Self::Easy => "EASY",
                Self::Normal => "NORMAL",
                Self::Hard => "HARD",
                Self::Monthly => "MONTH_TEAM",
                Self::Challenge => "CHALLENGE",
            }
        }

        pub(in crate::rlv2) const fn preset(self) -> bool {
            matches!(self, Self::Monthly | Self::Challenge)
        }
    }

    /// Base action mode and selected preset identify a run. Activity policy is
    /// independent: selecting a seed does not create a seventh mode.
    #[derive(Clone, Copy)]
    pub(in crate::rlv2) struct ModePolicy {
        pub month_tasks: bool,
        pub unlock_items: bool,
    }

    impl ModePolicy {
        pub(in crate::rlv2) fn from_row(detail: &Record<'_>, mode: Mode, grade: i64) -> Option<Self> {
            let row = detail.records("Difficulties").find(|row| {
                row.i64("ModeDifficulty") == Some(crate::rlv2::mode_id(mode.id()))
                    && row.i64_or_zero("Grade") == grade
            })?;
            Some(Self { month_tasks: row.bool("DoMonthTask") == Some(true), unlock_items: row.bool("CanUnlockItem") == Some(true) })
        }
        pub(in crate::rlv2) fn for_game(detail:&Record<'_>, game:&Value) -> Option<Self> {
            Self::from_row(detail, Mode::parse(game["mode"].as_str()?)?, game["modeGrade"].as_i64()?)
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
            abort_opening: None,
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
            abort_opening: None,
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

pub(in crate::rlv2) enum Decision<T> {
    Commit(T),
    Unchanged(T),
}

pub(in crate::rlv2) struct RunTxn;

impl RunTxn {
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

}

/// The action owns one candidate and one package/time view. Rules only receive
/// the arguments they need; the shard still owns the durable commit/response.
pub(in crate::rlv2) struct ActionContext<'s,'p,P:?Sized=Package> {
    state:&'s mut PlayerState, rules:&'p P, clock:i64,
}
impl<'s,'p,P:?Sized> ActionContext<'s,'p,P> {
    pub(in crate::rlv2) fn new(state:&'s mut PlayerState,rules:&'p P,clock:i64)->Self{
        Self{state,rules,clock}
    }
    pub(in crate::rlv2) fn decide<T>(self,f:impl FnOnce(&mut PlayerState,&'p P,i64)->RuleResult<Decision<T>>)->RuleResult<T>{
        let Self{state,rules,clock}=self;
        RunTxn::decide(state,|candidate|f(candidate,rules,clock))
    }
    pub(in crate::rlv2) fn apply<T>(self,f:impl FnOnce(&mut PlayerState,&'p P,i64)->RuleResult<T>)->RuleResult<T>{
        self.decide(|candidate,rules,clock|f(candidate,rules,clock).map(Decision::Commit))
    }
}
impl ActionContext<'_,'_,Package>{
    pub(in crate::rlv2) fn resolve_scene<T>(self,apply:impl FnOnce(&mut PlayerState)->RuleResult<T>)->RuleResult<T>{
        self.apply(|candidate,package,now|{
            super::common::require_current_settlement_policy(candidate,package)?;
            let result=apply(candidate)?;
            super::endbook::note_current_scene(candidate,package,now)?;
            super::common::refresh_missions(candidate,package)?;
            Ok(result)
        })
    }
}
