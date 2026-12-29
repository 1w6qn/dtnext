//! Encounter policy is composed by capability, not by protocol request type.
//! The engine owns transactions, projected choices and pending positions; the
//! selected profile supplies native theme state/effects at those boundaries.

pub(crate) mod flow;
pub(crate) mod rewards;

use dtnext_rules_core::prelude::*;

use crate::{choice::SelectChoiceOutcome, pools::RunPoolConfig};
use crate::runtime::profile::Topic;

pub(crate) use crate::choice::coin;
pub(crate) use crate::choice::story::grid;
pub(crate) use crate::scene::menu;
pub(crate) use crate::dice::rolls;
pub(crate) use crate::choice::story::routes;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SceneStyle {
    Plain,
    Rogue1,
    Commission,
    BadgeRest,
    CoinRest,
    Grid,
}

#[derive(Clone, Copy)]
pub(crate) enum ExchangeBarrier {
    Copper,
    Relic,
}

impl ExchangeBarrier {
    pub(crate) fn blocks(self, event: &Value) -> bool {
        match self {
            Self::Copper => matches!(
                event.field_str("type"),
                Some("DRAW_COPPER" | "CHANGE_COPPER" | "GILD_COPPER" | "SACRIFICE")
            ),
            Self::Relic => event["type"] == "SACRIFICE" && grid::is_relic_exchange(event),
        }
    }

    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Copper => "请先处理当前界园事件",
            Self::Relic => "请先处理当前收藏品交换",
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct SceneBarriers {
    pub stash: bool,
    pub expedition: bool,
    pub exchange: Option<ExchangeBarrier>,
}

impl SceneBarriers {
    pub(crate) fn is_stash_prompt(self, current: &Value, event: &Value) -> bool {
        self.stash && (
            event["type"] == "USE_STASHED_TICKET"
                || crate::recruit::pending_ticket_index(event).is_some_and(|index| {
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
pub(crate) struct ChoiceRules {
    pub scene: SceneStyle,
    pub barriers: SceneBarriers,
    pub opening: Option<OpeningPick>,
    pub coin: Option<coin::CoinChoices>,
    pub grid: Option<grid::GridChoices>,
    pub dice: rolls::DiceHooks,
    pub story: routes::StorySelection,
    pub exchange: flow::ExchangeRules,
    pub finish: flow::FinishRules,
}

pub(crate) fn for_theme(theme: &str) -> ChoiceRules {
    Topic::parse(theme).map(|topic| topic.profile().choice).unwrap_or(DEFAULT)
}

const NO_BARRIER: SceneBarriers = SceneBarriers { stash: false, expedition: false, exchange: None };
const EXPEDITION: SceneBarriers = SceneBarriers { expedition: true, ..NO_BARRIER };

pub(crate) const DEFAULT: ChoiceRules = ChoiceRules {
    scene: SceneStyle::Plain,
    barriers: NO_BARRIER,
    opening: None,
    coin: None,
    grid: None,
    dice: rolls::DiceHooks::Plain,
    story: routes::StorySelection::NONE,
    exchange: flow::ExchangeRules::None,
    finish: flow::FinishRules::DEFAULT,
};
pub(crate) const ROGUE_1: ChoiceRules = ChoiceRules {
    scene: SceneStyle::Rogue1, opening: Some(crate::rogue_1_opening::choose_support),
    story: routes::StorySelection::FINALE, finish: flow::FinishRules::ROGUE_1, ..DEFAULT
};
pub(crate) const ROGUE_2: ChoiceRules = ChoiceRules {
    scene: SceneStyle::Commission, barriers: EXPEDITION,
    dice: rolls::DiceHooks::Archive,
    exchange: flow::ExchangeRules::Chest, finish: flow::FinishRules::ARCHIVE, ..DEFAULT
};
pub(crate) const ROGUE_3: ChoiceRules = ChoiceRules {
    barriers: EXPEDITION, story: routes::StorySelection::OMEN,
    exchange: flow::ExchangeRules::Totem, finish: flow::FinishRules::COLLAPSE, ..DEFAULT
};
pub(crate) const ROGUE_4: ChoiceRules = ChoiceRules {
    scene: SceneStyle::BadgeRest, story: routes::StorySelection::BADGE,
    exchange: flow::ExchangeRules::Badge, finish: flow::FinishRules::BADGE, ..DEFAULT
};
pub(crate) const ROGUE_5: ChoiceRules = ChoiceRules {
    scene: SceneStyle::CoinRest, coin: Some(coin::CoinChoices),
    barriers: SceneBarriers { stash: true, expedition: true, exchange: Some(ExchangeBarrier::Copper) },
    story: routes::StorySelection::COIN, exchange: flow::ExchangeRules::Copper,
    ..DEFAULT
};
pub(crate) const ROGUE_6: ChoiceRules = ChoiceRules {
    scene: SceneStyle::Grid, grid: Some(grid::GridChoices),
    opening: Some(crate::rogue_6_opening::choose_support),
    barriers: SceneBarriers { stash: true, expedition: true, exchange: Some(ExchangeBarrier::Relic) },
    exchange: flow::ExchangeRules::Grid, ..DEFAULT
};
