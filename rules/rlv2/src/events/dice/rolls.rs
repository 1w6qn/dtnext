use dtnext_rules_core::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DiceHooks {
    Plain,
    Archive,
}

impl DiceHooks {
    pub(crate) fn track_archive(self) -> bool { self == Self::Archive }

    pub(crate) fn before_leave(
        self, state: &mut PlayerState, pkg: &Package, current: &Value, player: &mut Value, dice: &Value, result: &Value,
    ) -> RuleResult<Option<i64>> {
        if !self.track_archive() {
            return Ok(None);
        }
        crate::rogue_2_progress::note_roll(state, result)?;
        if dice["_isSancheck"].as_bool() != Some(true) {
            let highest = dice["_history"].array_items().chain(std::iter::once(result))
                .filter_map(|entry| entry["diceRoll"].as_i64()).max().unwrap_or(0);
            crate::rogue_2_commission::rolled(pkg, player, highest);
        }
        Ok(crate::rogue_2_commission::resource(player, current))
    }

    pub(crate) fn after_grants(
        self, state: &mut PlayerState, player: &mut Value, current: &Value, before: Option<i64>,
    ) -> RuleResult {
        if self.track_archive() {
            crate::rogue_2_commission::resources(player, current, before);
            crate::archive::collections::note_symbols(state, current)?;
        }
        Ok(())
    }

    pub(crate) fn continue_leave(
        self, state: &mut PlayerState, detail: &Record<'_>, pending: &mut [Value], index: &str, result: &Value,
    ) -> RuleResult {
        if self.track_archive() {
            crate::rogue_2_battle::finish_treasure_roll(state, detail, index, result, pending)?;
            crate::rogue_2_events::confirm_story_dice(state, index, result)?;
            crate::ext::ext_remove(state, &["rlv2", "run", "wish", index])?;
        }
        Ok(())
    }

    pub(crate) fn on_empty_queue(
        self, state: &mut PlayerState, pkg: &Package, current: &mut Value, player: &Value, dice: &Value,
    ) -> bool {
        self.track_archive() && dice["_isSancheck"] == true
            && crate::rogue_2_events::prepare_return(state, pkg, current, player)
    }

    pub(crate) fn read_wish(self, state: &mut PlayerState, event: &str) -> Option<Value> {
        self.track_archive().then(|| crate::ext::ext_get(state, &["rlv2", "run", "wish", event])).flatten()
    }

    pub(crate) fn before_reroll(self, pkg: &Package, current: &Value, player: &mut Value) -> Option<i64> {
        // Preserve progress-before-debit. The older topic-specific recorder
        // itself validates that the participant is on a compatible mission.
        let before = crate::rogue_2_commission::resource(player, current);
        crate::rogue_2_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", 1);
        before
    }

    pub(crate) fn after_reroll(
        self, pkg: &Package, current: &mut Value, player: &mut Value, before: Option<i64>,
    ) {
        if self.track_archive() {
            crate::rogue_2_battle::on_spend_dice(pkg, current, 1);
            crate::rogue_2_commission::resources(player, current, before);
        }
    }

    pub(crate) fn spend_from_choice(self, pkg: &Package, current: &mut Value, player: &mut Value, amount: i64) {
        if self.track_archive() {
            crate::rogue_2_battle::on_spend_dice(pkg, current, amount);
        }
        crate::rogue_2_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", amount);
    }
}

pub(crate) fn persist_mutation(
    state: &mut PlayerState, id: &str, gained: Vec<Value>,
) -> RuleResult {
    if id.starts_with("rogue_2_mutation_") {
        crate::rogue_2_progress::note_mutation(state, id, gained)?;
    }
    Ok(())
}

pub(crate) fn enhanced_dice(current: &Value) -> bool {
    matches!(crate::rogue_2_modes::investigation(current), Some(5..=8))
}

pub(crate) use crate::rogue_2_battle::wish_rewards;
pub(crate) use crate::rogue_2_events::{is_story_dice_choice, royal_choice, royal_roll, story_dice_route};
