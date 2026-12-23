//! Encounter policy is composed by capability, not by protocol request type.
//! The engine owns transactions, projected choices and pending positions; the
//! selected profile supplies native theme state/effects at those boundaries.
use dtnext_rules_core::prelude::*;

use crate::rlv2::{self as engine, choice::SelectChoiceOutcome, pools::RunPoolConfig};
use crate::rlv2::runtime::profile::Topic;

pub(in crate::rlv2) use crate::rlv2::choice::coin;
pub(in crate::rlv2) mod flow {
    use crate::rlv2::{
        self as engine, common::RunState, development::effects::{self as growth, Effect},
        scene::ChoiceRow,
    };
    use dtnext_rules_core::prelude::*;

    pub(in crate::rlv2) enum ExchangeAction {
        Append(Value),
        PrefixWhileKeepingScene(Value),
        Finish,
    }

    pub(in crate::rlv2) struct ExchangeRequest<'a, 'p> {
        pub state: &'a mut PlayerState,
        pub pkg: &'a Package,
        pub detail: &'a Record<'p>,
        pub current: &'a Value,
        pub player: &'a Value,
        pub event: &'a Value,
        pub row: &'a ChoiceRow,
    }

    #[derive(Clone, Copy)]
    pub(in crate::rlv2) enum ExchangeRules {
        None,
        Chest,
        Totem,
        Badge,
        Copper,
        Grid,
    }

    impl ExchangeRules {
        pub(in crate::rlv2) fn plan(self, q: ExchangeRequest<'_, '_>) -> RuleResult<Option<ExchangeAction>> {
            use ExchangeAction::{Append, Finish, PrefixWhileKeepingScene};
            let id = q.row.id.as_str();
            let icon = q.row.func_icon.as_str();
            let action = match (self, q.row.ty) {
                (Self::Chest, 6) if id == "choice_ro2_sacrifice_1" =>
                    Append(engine::rogue_2_events::begin_exchange(q.state, q.event, q.player)?),
                (Self::Totem, 6 | 11) if engine::rogue_3_exchange::is_exchange(id) =>
                    Append(engine::rogue_3_exchange::enqueue(q.state, q.event, id)?),
                (Self::Badge, 6) if id == "choice_ro4_sacrifice1_1" =>
                    Append(engine::rogue_4_mechanics::enqueue_exchange(q.state, q.current, q.event)?),
                (Self::Copper, 6) if icon == "sacrifice" =>
                    Append(engine::rogue_5_copper::relic_exchange::enqueue(q.state, q.detail, q.current, q.event, id)?),
                (Self::Grid, 6) if icon == "sacrifice_scrap" => Append(grid_scrap_exchange(q)?),
                (Self::Grid, 6) if icon == "sacrifice" =>
                    PrefixWhileKeepingScene(engine::rogue_6_relic_exchange::enqueue(q.state, q.pkg, q.detail, q.current, q.event, id)?),
                (Self::Grid, 10) if engine::rogue_6_relic_exchange::finish_after_reward(q.state, q.pkg, id) => Finish,
                _ => return Ok(None),
            };
            Ok(Some(action))
        }
    }

    fn grid_scrap_exchange(q: ExchangeRequest<'_, '_>) -> RuleResult<Value> {
        let seq = engine::next_event_index(q.state)?;
        let unlocked = engine::development::run_unlocked(q.state);
        RuleError::reject_if(
            growth::amount(q.pkg, "rogue_6", unlocked.as_ref(), Effect::ScrapExchange, None) == 0,
            "尚未解锁零件交换",
        )?;
        let count = 1 + growth::amount(q.pkg, "rogue_6", unlocked.as_ref(), Effect::ExchangeExtra, None);
        let id = format!("e_{seq}");
        crate::ext::ext_set_i64(q.state, &["rlv2", "run", "scrapExchangeRemaining", &id], count)?;
        let event = engine::pending_event(crate::rlv2::runtime::pending::EventKind::Sacrifice, seq, json!({
            "sacrifice":{"type":3,"priceId":"","cost":0,"_choiceId":q.row.id},
        }));
        engine::set_event_seq(q.state, seq + 1)?;
        Ok(event)
    }

    type BeforePlayer = fn(&mut PlayerState, &Package, &mut Value);
    type BeforeModule = fn(&mut PlayerState, &Package, &Value, i64) -> RuleResult;

    #[derive(Clone, Copy)]
    pub(in crate::rlv2) struct FinishRules {
        pub implicit_exit: bool,
        pub tail_holds_move: bool,
        compare_map: bool,
        before_player: Option<BeforePlayer>,
        before_module: Option<BeforeModule>,
        late_troop: bool,
    }

    impl FinishRules {
        pub(in crate::rlv2) const DEFAULT: Self = Self {
            implicit_exit: false, tail_holds_move: false, compare_map: false,
            before_player: None, before_module: None, late_troop: false,
        };
        pub(in crate::rlv2) const ROGUE_1: Self = Self {
            tail_holds_move: true, before_player: Some(engine::rogue_1_opening::refresh_mission),
            ..Self::DEFAULT
        };
        pub(in crate::rlv2) const ARCHIVE: Self = Self {
            tail_holds_move: true, late_troop: true, ..Self::DEFAULT
        };
        pub(in crate::rlv2) const COLLAPSE: Self = Self {
            tail_holds_move: true, before_module: Some(engine::rogue_3_chaos::record_changes),
            ..Self::DEFAULT
        };
        pub(in crate::rlv2) const BADGE: Self = Self {
            implicit_exit: true, compare_map: true, ..Self::DEFAULT
        };
        pub(in crate::rlv2) const COPPER: Self = Self {
            tail_holds_move: true, ..Self::DEFAULT
        };

        pub(in crate::rlv2) fn old_troop_for_tail(self, current: &Value) -> Option<Value> {
            self.late_troop.then(|| current["troop"].clone())
        }

        pub(in crate::rlv2) fn before_player_save(
            self, state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value,
            map_before: Option<&Value>, troop_before: Option<&Value>,
        ) -> RuleResult<bool> {
            if self.compare_map && current.get("troop") != troop_before {
                state.save_part(crate::rlv2::common::RunSection::Troop, &current["troop"])?;
            }
            if let Some(hook) = self.before_player {
                hook(state, pkg, player);
            }
            Ok(self.compare_map && current.get("map") != map_before)
        }

        pub(in crate::rlv2) fn before_module_save(
            self, state: &mut PlayerState, pkg: &Package, current: &Value, now: i64,
        ) -> RuleResult {
            if let Some(hook) = self.before_module {
                hook(state, pkg, current, now)?;
            }
            Ok(())
        }
    }
}
pub(in crate::rlv2) use crate::rlv2::choice::story::grid;
pub(in crate::rlv2) use crate::rlv2::scene::menu;
pub(in crate::rlv2) mod rewards {
    use crate::rlv2::{self as engine, choice::cursor_node};
    use dtnext_rules_core::prelude::*;

    #[derive(Clone, Copy, PartialEq, Eq)]
    pub(in crate::rlv2) enum RelicSelection {
        Native,
        Archive,
        Collapse,
        Copper,
        Grid,
    }

    #[derive(Clone, Copy)]
    pub(in crate::rlv2) enum PoolPhase<'a> {
        Preview,
        Resolve(&'a str),
        Support,
    }

    impl RelicSelection {
        pub(in crate::rlv2) fn pool(
            self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
            theme: &str, kind: &str, now: i64, phase: PoolPhase<'_>,
        ) -> RuleResult<Vec<String>> {
            let pool = match (self, kind, phase) {
                (Self::Archive, _, _) => engine::rogue_2_archive::pool(state, pkg, detail, current, kind),
                (Self::Collapse, "relic", PoolPhase::Resolve(_)) =>
                    engine::rogue_3_chaos::relic_pool(state, detail, current, now),
                (Self::Copper, "relic", PoolPhase::Preview | PoolPhase::Resolve(_)) =>
                    engine::rogue_5_mechanics::relic_pool(state, detail, current, false),
                (Self::Grid, "relic", PoolPhase::Preview) => Vec::new(),
                (Self::Grid, "relic", PoolPhase::Resolve(choice)) => {
                    let source = if choice.starts_with("choice_ro6_startbuff_") { choice }
                        else { engine::rogue_6_relics::encounter_pool("", choice) };
                    return Err(engine::rogue_6::reward_pools::missing(source));
                }
                (Self::Grid, "relic", PoolPhase::Support) => engine::rogue_6_relics::random_pool(state, detail, current),
                _ => engine::scene::item_pool(detail, theme, kind),
            };
            Ok(pool)
        }
    }

    pub(in crate::rlv2) fn project_item(pkg: &Package, theme: &str, current: &Value, item: &mut Value) {
        if let Some(variant) = item["id"].as_str()
            .and_then(|id| engine::rogue_6_difficulty::relic_variant(pkg, current, id))
        {
            item["id"] = json!(variant);
        }
        if theme == engine::rogue_3_story::THEME {
            if let (Some(cursor), Some(id), Some(count)) =
                (cursor_node(current), item["id"].as_str(), item["count"].as_i64())
            {
                item["count"] = json!(engine::rogue_3_totem::scale_node_reward(pkg, cursor.node, id, count));
            }
        }
    }

    pub(in crate::rlv2) fn dual_recruit_choice(theme: &str, row: &engine::scene::ChoiceRow) -> bool {
        matches!((theme, row.id.as_str()),
            ("rogue_1", "choice_recruit1_1" | "choice_recruit2_1")
            | ("rogue_2", "choice_ro2_recruit1_1" | "choice_ro2_recruit2_1" | "choice_ro2_8_7")
            | ("rogue_3", "choice_ro3_rec1_1")
            | ("rogue_4", "choice_ro4_rec1_1"))
            && row.ty == 5 && row.func_icon == "recruit" && row.item_id.is_empty()
            && row.description.contains("招募一名干员（从随机2个职业中选择）")
    }

    pub(in crate::rlv2) fn valid_dual_recruit_offer(
        pkg: &Package, detail: &Record<'_>, theme: &str, rewards: &[Value],
    ) -> bool {
        let [reward] = rewards else { return false; };
        let Some(id) = reward["id"].as_str() else { return false; };
        let Some(suffix) = id.strip_prefix(theme).and_then(|s| s.strip_prefix("_recruit_ticket_double_")) else {
            return false;
        };
        let Some(ticket) = detail.dict_record("RecruitTickets", id) else { return false; };
        matches!(suffix, "1" | "2" | "3" | "4")
            && reward.get("count").is_none_or(|n| n.as_i64() == Some(1))
            && reward.get("type").is_none_or(|kind| kind == "ITEM")
            && engine::content::roguelike_item_type(pkg, detail, id).as_deref() == Some("RECRUIT_TICKET")
            && ticket.list("ProfessionList").is_some_and(|professions| {
                professions.len() == 2
                    && professions.i64(0).is_some() && professions.i64(1).is_some()
                    && professions.i64(0) != professions.i64(1)
            })
            && detail.dict_record("Items", id).and_then(|item| item.str("Usage"))
                .is_some_and(|copy| copy.starts_with("招募一个") && copy.ends_with("干员") && copy.contains('或'))
    }

    /// These compound choices describe one recruitment in addition to the resource
    /// in DisplayData. The original ticket catalogue confirms the exact subtype.
    pub(in crate::rlv2) fn authored_compound_recruit(
        detail: &Record<'_>, row: &crate::rlv2::scene::ChoiceRow,
    ) -> RuleResult<Option<&'static str>> {
        let (phrase, ticket, usage) = match row.id.as_str() {
            "choice_ro3_rec2_3" | "choice_ro3_month7_3" =>
                ("招募任意一名干员", "rogue_3_recruit_ticket_all", "招募一个任意干员"),
            "choice_ro3_month7_4" =>
                ("部分干员直接就是已进阶的状态", "rogue_3_recruit_ticket_all_discount", "部分干员招募时直接就是已进阶的状态"),
            "choice_ro6_hire1_1" =>
                ("招募1名直升的5星及以下先锋或近卫干员", "rogue_6_recruit_ticket_5star_double_1_vip", "5星及以下的先锋或近卫干员"),
            "choice_ro6_hire1_4" =>
                ("招募1名直升的5星及以下重装或辅助干员", "rogue_6_recruit_ticket_5star_double_2_vip", "5星及以下的重装或辅助干员"),
            "choice_ro6_hire1_5" =>
                ("招募1名直升的5星及以下医疗或狙击干员", "rogue_6_recruit_ticket_5star_double_3_vip", "5星及以下的医疗或狙击干员"),
            "choice_ro6_hire1_6" =>
                ("招募1名直升的5星及以下术师或特种干员", "rogue_6_recruit_ticket_5star_double_4_vip", "5星及以下的术师或特种干员"),
            _ => return Ok(None),
        };
        RuleError::reject_if(!row.description.contains(phrase)
            || detail.dict_record("RecruitTickets", ticket).is_none()
            || !detail.dict_record("Items", ticket).and_then(|item| item.str("Usage"))
                .is_some_and(|text| text.contains(usage)),
            "原包无法确认这一选项的招募奖励")?;
        Ok(Some(ticket))
    }

    pub(in crate::rlv2) use engine::rogue_2_events::encounter_relic;
    pub(in crate::rlv2) use engine::rogue_2_commission::reward_items as add_commission_rewards;
    pub(in crate::rlv2) use engine::rogue_1_battle::scene_rewards as theater_rewards;
    pub(in crate::rlv2) use engine::rogue_4_story::handles_reward as grants_story_reward;
    pub(in crate::rlv2) use engine::rogue_4_upgrade::rest_reward as badge_rest_reward;
    pub(in crate::rlv2) use engine::rogue_3_story::choice_rewards as encounter_fixed_rewards;
    pub(in crate::rlv2) use engine::rogue_3_exchange::reward as exchange_reward;
}
pub(in crate::rlv2) use crate::rlv2::dice::rolls;
pub(in crate::rlv2) use crate::rlv2::choice::story::routes;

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
