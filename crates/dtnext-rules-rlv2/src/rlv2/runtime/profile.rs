//! Static engine capabilities. Authored quantities, IDs, dates and grade rows stay in the selected package.
use super::opening::{self, OpeningRecipe};
use dtnext_rules_core::prelude::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(in crate::rlv2) enum Topic {
    Rogue1, Rogue2, Rogue3, Rogue4, Rogue5, Rogue6,
}

impl Topic {
    pub(in crate::rlv2) const ALL: [Self; 6] = [
        Self::Rogue1, Self::Rogue2, Self::Rogue3, Self::Rogue4, Self::Rogue5, Self::Rogue6,
    ];

    pub(in crate::rlv2) fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|topic| topic.id() == id)
    }

    pub(in crate::rlv2) const fn id(self) -> &'static str {
        ["rogue_1", "rogue_2", "rogue_3", "rogue_4", "rogue_5", "rogue_6"][self as usize]
    }

    pub(in crate::rlv2) const fn profile(self) -> &'static Profile {
        &PROFILES[self as usize]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::rlv2) enum Mode {
    Easy, Normal, Monthly, Challenge,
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

#[derive(Clone, Copy)]
pub(in crate::rlv2) enum AbortOpening {
    NeedsSettlement,
    Clear,
    RestoreLegacy,
}

pub(in crate::rlv2) struct Profile {
    pub opening: &'static OpeningRecipe,
    pub stash_recruit: bool,
    pub band_order: BandOrder,
    pub abort_opening: AbortOpening,
    pub refresh_mission: Option<fn(&mut PlayerState, &Package) -> RuleResult>,
}

const PROFILES: [Profile; 6] = [
    Profile {
        opening: &opening::ROGUE_1, stash_recruit: false,
        band_order: BandOrder::RequireFront, abort_opening: AbortOpening::Clear,
        refresh_mission: None,
    },
    Profile {
        opening: &opening::ROGUE_2, stash_recruit: false,
        band_order: BandOrder::WaitForFront, abort_opening: AbortOpening::NeedsSettlement,
        refresh_mission: None,
    },
    Profile {
        opening: &opening::ROGUE_3, stash_recruit: false,
        band_order: BandOrder::WaitForFront, abort_opening: AbortOpening::Clear,
        refresh_mission: Some(crate::rlv2::rogue_3_modes::refresh_investigation_tasks),
    },
    Profile {
        opening: &opening::ROGUE_4, stash_recruit: false,
        band_order: BandOrder::Any, abort_opening: AbortOpening::NeedsSettlement,
        refresh_mission: Some(crate::rlv2::rogue_4_challenge::update),
    },
    Profile {
        opening: &opening::ROGUE_5, stash_recruit: true,
        band_order: BandOrder::Any, abort_opening: AbortOpening::NeedsSettlement,
        refresh_mission: Some(crate::rlv2::rogue_5_progress::update_challenge),
    },
    Profile {
        opening: &opening::ROGUE_6, stash_recruit: true,
        band_order: BandOrder::GridOpening, abort_opening: AbortOpening::RestoreLegacy,
        refresh_mission: None,
    },
];
