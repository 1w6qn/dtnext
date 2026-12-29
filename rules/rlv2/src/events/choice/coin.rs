use crate::{rogue_5_copper as copper, rogue_5_mechanics as garden};
use crate::{pools::RunPoolConfig, scene::ChoiceRow};
use dtnext_rules_core::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct CoinChoices;

pub(crate) enum CoinPrompt<'p> {
    Completed,
    Continue(Option<copper::agent::BoxOutcome<'p>>),
    Draw(Value),
    Gild { event: Value, all: bool },
}

pub(crate) fn is_borrowed_ticket(ticket: &Value) -> bool {
    ticket["id"] == garden::BORROW_TICKET
}

impl CoinChoices {
    pub(crate) fn before_choice<'p>(
        self, state: &mut PlayerState, pkg: &'p crate::Context<'_>, detail: &Record<'_>,
        current: &Value, player: &Value, scene: &Value, event: &Value, choice: &mut ChoiceRow,
        slot: usize, index: &str,
    ) -> RuleResult<CoinPrompt<'p>> {
        if copper::agent::jump(state, pkg, detail, current, player, &choice.id, slot, index)? {
            return Ok(CoinPrompt::Completed);
        }
        let result = copper::agent::box_outcome(state, pkg, detail, current, &choice.id, index)?;
        if let Some(outcome) = &result {
            choice.next_scene.clone_from(&outcome.scene_id);
        } else if let Some(next) = copper::divine_next_scene(state, current, &choice.id, index) {
            choice.next_scene = next.to_owned();
        }
        if let Some(draw) = copper::begin_divine(state, pkg, detail, current, scene, &choice.id, &choice.next_scene)? {
            return Ok(CoinPrompt::Draw(draw));
        }
        let kind = pkg.enum_name("enum__Torappu_RoguelikeGameChoiceType", choice.ty);
        if matches!(kind, Some("GILD_COPPER" | "GILD_COPPER_ALL")) {
            let all = kind == Some("GILD_COPPER_ALL");
            let event = copper::gild_event(state, pkg, &choice.description, all, event, &choice.next_scene)?;
            return Ok(CoinPrompt::Gild { event, all });
        }
        Ok(CoinPrompt::Continue(result))
    }

    pub(crate) fn after_gild_prompt(
        self, state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, all: bool,
    ) -> RuleResult {
        if all {
            copper::copper_command(state, pkg, now, &copper::CopperCommand::Gild { choice: None, leave: false })?;
        }
        Ok(())
    }

    pub(crate) fn show(
        self, state: &mut PlayerState, pkg: &Package, current: &Value, id: &str, select: bool,
    ) -> bool {
        garden::show_choice(state, pkg, current, id)
            && (!select || crate::portal::sky_trade_available(state, id))
    }

    pub(crate) fn project_followups(
        self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value,
        player: &Value, choice: &ChoiceRow, events: &mut [Value],
        pool: Option<&RunPoolConfig>, result: Option<copper::agent::BoxOutcome<'_>>,
    ) -> RuleResult {
        crate::portal::record_sky_trade(state, &choice.id, &choice.description)?;
        for event in events.iter_mut() {
            if let Some(scene) = event.pointer_mut("/content/scene") {
                garden::filter_scene(state, pkg, current, scene);
                copper::divine_project_options(state, pkg, detail, current, player, scene, pool);
                copper::agent::add_entry(pkg, detail, current, player, scene)?;
            }
        }
        if let Some(outcome) = result {
            let scene = events.iter_mut().filter_map(|event| event.pointer_mut("/content/scene"))
                .find(|scene| scene["id"].as_str() == Some(outcome.scene_id.as_str()))
                .or_internal("代理人宝盒未建立唯一结果场景")?;
            copper::agent::project_box(scene, &outcome);
        }
        Ok(())
    }
}

pub(crate) use copper::{
    divine_battle_stage as trial_battle, divine_followup as resolve_trial,
    divine_trial_failure as failed_trial, draw_for_transition as transition_draw,
    finish_node as finish_node_draw,
};
pub(crate) use garden::{
    choice_battle as requires_battle, choice_stage as trial_choice_stage,
    entry_ap as sky_entry_ap, expedition_spec as expedition_from_choice, final_roster as finalize_roster,
    story_choice_rewards as story_rewards,
};
