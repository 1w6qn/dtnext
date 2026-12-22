use crate::rlv2 as engine;
use dtnext_rules_core::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::rlv2) enum DiceHooks {
    Plain,
    Archive,
}

impl DiceHooks {
    pub(in crate::rlv2) fn track_archive(self) -> bool { self == Self::Archive }

    pub(in crate::rlv2) fn before_leave(
        self, state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value, dice: &Value, result: &Value,
    ) -> RuleResult<Option<i64>> {
        if !self.track_archive() {
            return Ok(None);
        }
        engine::rogue_2_progress::note_roll(state, result)?;
        if dice["_isSancheck"].as_bool() != Some(true) {
            let highest = dice["_history"].array_items().chain(std::iter::once(result))
                .filter_map(|entry| entry["diceRoll"].as_i64()).max().unwrap_or(0);
            engine::rogue_2_commission::rolled(pkg, player, highest);
        }
        Ok(engine::rogue_2_commission::resource(player, current))
    }

    pub(in crate::rlv2) fn virtue_rewards(
        self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, virtue: &str, index: &str,
    ) -> RuleResult<Vec<Value>> {
        if self.track_archive() {
            engine::rogue_2_modes::virtue_relics(state, pkg, detail, virtue, index)
        } else {
            Ok(Vec::new())
        }
    }

    pub(in crate::rlv2) fn after_grants(
        self, state: &mut PlayerState, player: &mut Value, current: &Value, before: Option<i64>,
    ) -> RuleResult {
        if self.track_archive() {
            engine::rogue_2_commission::resources(player, current, before);
            engine::rogue_2_progress::note_symbols(state, current)?;
        }
        Ok(())
    }

    pub(in crate::rlv2) fn continue_leave(
        self, state: &mut PlayerState, detail: &Record<'_>, pending: &mut [Value], index: &str, result: &Value,
    ) -> RuleResult {
        if self.track_archive() {
            engine::rogue_2_combat::finish_treasure_roll(state, detail, index, result, pending)?;
            engine::rogue_2_events::confirm_royal_roll(state, index)?;
            engine::rogue_2_events::confirm_story_dice(state, index, result)?;
            crate::ext::ext_remove(state, &["rlv2", "run", "wish", index])?;
        }
        Ok(())
    }

    pub(in crate::rlv2) fn on_empty_queue(
        self, state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value, dice: &Value,
    ) -> bool {
        self.track_archive() && dice["_isSancheck"] == true
            && engine::rogue_2_events::prepare_return(state, pkg, current, player)
    }

    pub(in crate::rlv2) fn read_wish(self, state: &mut PlayerState, event: &str) -> Option<Value> {
        self.track_archive().then(|| crate::ext::ext_get(state, &["rlv2", "run", "wish", event])).flatten()
    }

    pub(in crate::rlv2) fn before_reroll(self, pkg: &Package, current: &Value, player: &mut Value) -> Option<i64> {
        // Preserve progress-before-debit. The older topic-specific recorder
        // itself validates that the participant is on a compatible mission.
        let before = engine::rogue_2_commission::resource(player, current);
        engine::rogue_2_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", 1);
        before
    }

    pub(in crate::rlv2) fn after_reroll(
        self, pkg: &Package, current: &mut Value, player: &mut Value, before: Option<i64>,
    ) {
        if self.track_archive() {
            engine::rogue_2_combat::on_spend_dice(pkg, current, 1);
            engine::rogue_2_commission::resources(player, current, before);
        }
    }

    pub(in crate::rlv2) fn spend_from_choice(self, pkg: &Package, current: &mut Value, player: &mut Value, amount: i64) {
        if self.track_archive() {
            engine::rogue_2_combat::on_spend_dice(pkg, current, amount);
        }
        engine::rogue_2_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", amount);
    }
}

pub(in crate::rlv2) fn persist_mutation(
    state: &mut PlayerState, id: &str, gained: Vec<Value>,
) -> RuleResult {
    if id.starts_with("rogue_2_mutation_") {
        engine::rogue_2_progress::note_mutation(state, id, gained)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn enhanced_dice(current: &Value) -> bool {
    matches!(engine::rogue_2_modes::investigation(current), Some(5..=8))
}

pub(in crate::rlv2) use engine::rogue_2_combat::wish_rewards;
pub(in crate::rlv2) use engine::rogue_2_events::{is_story_dice_choice, royal_choice, royal_roll, story_dice_route};
