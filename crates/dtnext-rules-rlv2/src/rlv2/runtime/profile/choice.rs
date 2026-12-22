//! Encounter policy is composed by capability, not by protocol request type.
//! The engine owns transactions, projected choices and pending positions; the
//! selected profile supplies native theme state/effects at those boundaries.
use dtnext_rules_core::prelude::*;

use crate::rlv2::{self as engine, choice::SelectChoiceOutcome, pools::RunPoolConfig};
use super::Topic;

pub(in crate::rlv2) mod coin;
pub(in crate::rlv2) mod flow;
pub(in crate::rlv2) mod grid;
pub(in crate::rlv2) mod menu;
pub(in crate::rlv2) mod rewards;
pub(in crate::rlv2) mod rolls;
pub(in crate::rlv2) mod routes;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::rlv2) enum SceneStyle {
    Plain,
    Rogue1,
    Commission,
    BadgeRest,
    CoinRest,
    Grid,
}

#[derive(Clone, Copy)]
pub(in crate::rlv2) enum ExchangeBarrier {
    Copper,
    Relic,
}

impl ExchangeBarrier {
    pub(in crate::rlv2) fn blocks(self, event: &Value) -> bool {
        match self {
            Self::Copper => matches!(
                event.field_str("type"),
                Some("DRAW_COPPER" | "CHANGE_COPPER" | "GILD_COPPER" | "SACRIFICE")
            ),
            Self::Relic => event["type"] == "SACRIFICE" && grid::is_relic_exchange(event),
        }
    }

    pub(in crate::rlv2) fn message(self) -> &'static str {
        match self {
            Self::Copper => "请先处理当前界园事件",
            Self::Relic => "请先处理当前收藏品交换",
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(in crate::rlv2) struct SceneBarriers {
    pub stash: bool,
    pub expedition: bool,
    pub exchange: Option<ExchangeBarrier>,
}

impl SceneBarriers {
    pub(in crate::rlv2) fn is_stash_prompt(self, current: &Value, event: &Value) -> bool {
        self.stash && (
            event["type"] == "USE_STASHED_TICKET"
                || engine::recruit::pending_ticket_index(event).is_some_and(|index| {
                    let ticket = &current["inventory"]["recruit"][index];
                    ticket["from"] == "stash" || coin::is_borrowed_ticket(ticket)
                })
        )
    }
}

type OpeningPick = fn(
    &mut PlayerState, &crate::Context<'_>, &Record<'_>, Value, &str, i64, Option<&RunPoolConfig>,
) -> RuleResult<SelectChoiceOutcome>;

#[derive(Clone, Copy)]
pub(in crate::rlv2) struct ChoiceRules {
    pub scene: SceneStyle,
    pub barriers: SceneBarriers,
    pub opening: Option<OpeningPick>,
    pub coin: Option<coin::CoinChoices>,
    pub grid: Option<grid::GridChoices>,
    pub relics: rewards::RelicSelection,
    pub dice: rolls::DiceHooks,
    pub story: routes::StorySelection,
    pub exchange: flow::ExchangeRules,
    pub finish: flow::FinishRules,
}

pub(in crate::rlv2) fn for_theme(theme: &str) -> ChoiceRules {
    Topic::parse(theme).map(|topic| topic.profile().choice).unwrap_or(DEFAULT)
}

const NO_BARRIER: SceneBarriers = SceneBarriers { stash: false, expedition: false, exchange: None };
const EXPEDITION: SceneBarriers = SceneBarriers { expedition: true, ..NO_BARRIER };

pub(in crate::rlv2) const DEFAULT: ChoiceRules = ChoiceRules {
    scene: SceneStyle::Plain,
    barriers: NO_BARRIER,
    opening: None,
    coin: None,
    grid: None,
    relics: rewards::RelicSelection::Native,
    dice: rolls::DiceHooks::Plain,
    story: routes::StorySelection::NONE,
    exchange: flow::ExchangeRules::None,
    finish: flow::FinishRules::DEFAULT,
};
pub(in crate::rlv2) const ROGUE_1: ChoiceRules = ChoiceRules {
    scene: SceneStyle::Rogue1, opening: Some(engine::rogue_1_opening::choose_support),
    story: routes::StorySelection::FINALE, finish: flow::FinishRules::ROGUE_1, ..DEFAULT
};
pub(in crate::rlv2) const ROGUE_2: ChoiceRules = ChoiceRules {
    scene: SceneStyle::Commission, barriers: EXPEDITION,
    relics: rewards::RelicSelection::Archive, dice: rolls::DiceHooks::Archive,
    exchange: flow::ExchangeRules::Chest, finish: flow::FinishRules::ARCHIVE, ..DEFAULT
};
pub(in crate::rlv2) const ROGUE_3: ChoiceRules = ChoiceRules {
    barriers: EXPEDITION, relics: rewards::RelicSelection::Collapse, story: routes::StorySelection::OMEN,
    exchange: flow::ExchangeRules::Totem, finish: flow::FinishRules::COLLAPSE, ..DEFAULT
};
pub(in crate::rlv2) const ROGUE_4: ChoiceRules = ChoiceRules {
    scene: SceneStyle::BadgeRest, story: routes::StorySelection::BADGE,
    exchange: flow::ExchangeRules::Badge, finish: flow::FinishRules::BADGE, ..DEFAULT
};
pub(in crate::rlv2) const ROGUE_5: ChoiceRules = ChoiceRules {
    scene: SceneStyle::CoinRest, coin: Some(coin::CoinChoices), relics: rewards::RelicSelection::Copper,
    barriers: SceneBarriers { stash: true, expedition: true, exchange: Some(ExchangeBarrier::Copper) },
    story: routes::StorySelection::COIN, exchange: flow::ExchangeRules::Copper,
    finish: flow::FinishRules::COPPER, ..DEFAULT
};
pub(in crate::rlv2) const ROGUE_6: ChoiceRules = ChoiceRules {
    scene: SceneStyle::Grid, grid: Some(grid::GridChoices), relics: rewards::RelicSelection::Grid,
    opening: Some(engine::rogue_6_opening::choose_support),
    barriers: SceneBarriers { stash: true, expedition: true, exchange: Some(ExchangeBarrier::Relic) },
    exchange: flow::ExchangeRules::Grid, ..DEFAULT
};
