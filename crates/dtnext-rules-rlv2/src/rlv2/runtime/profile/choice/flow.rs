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
    let event = engine::pending_event("SACRIFICE", seq, json!({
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
            state.save_part("troop", &current["troop"])?;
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
