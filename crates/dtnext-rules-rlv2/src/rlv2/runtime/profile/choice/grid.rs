use crate::rlv2::{
    self as engine, rogue_6_difficulty as difficulty, rogue_6_mechanics as mechanics,
    rogue_6_relic_exchange as exchange, rogue_6_relics as relics, rogue_6_story as story,
    scene::ChoiceRow,
};
use dtnext_rules_core::prelude::*;

#[derive(Clone, Copy)]
pub(in crate::rlv2) struct GridChoices;

pub(in crate::rlv2) struct StoryFollowup {
    pub events: Vec<Value>,
    pub pushes: Vec<Value>,
    pub map_changed: bool,
}

impl GridChoices {
    pub(in crate::rlv2) fn prepare_quiet_room(
        self, pkg: &Package, scene: &Value, row: &mut ChoiceRow, now: i64, event: &str,
    ) -> RuleResult<bool> {
        let quiet = scene["id"].as_str().is_some_and(|id| id.starts_with("scene_ro6_surprise_"));
        if quiet {
            if let Some(next) = relics::surprise::next_scene(pkg, &row.id, now, event)? {
                row.next_scene = next.to_owned();
            } else if row.id == "choice_ro6_surprise_1" {
                row.item_id = relics::SOURCE_KEY.into();
            }
        }
        Ok(quiet)
    }

    pub(in crate::rlv2) fn show(
        self, state: &mut PlayerState, detail: &Record<'_>, current: &Value, choice: &str, now: i64,
    ) -> bool {
        story::show_choice(state, detail, current, choice, now)
    }

    pub(in crate::rlv2) fn resolves_story(self, choice: &str) -> bool {
        story::handles(choice)
    }

    pub(in crate::rlv2) fn resolve_story(
        self, state: &mut PlayerState, pkg: &crate::Context<'_>, detail: &Record<'_>, current: &mut Value,
        player: &mut Value, now: i64, choice: &ChoiceRow, saved_preview: Option<&str>,
        scene: &Value, event: &str,
    ) -> RuleResult<StoryFollowup> {
        if story::apply_wish_upgrade(state, detail, current, player, scene, &choice.id, event)? {
            engine::portal::resolve_scene_node(current);
            return Ok(StoryFollowup { events: Vec::new(), pushes: Vec::new(), map_changed: false });
        }
        let saved_preview = if choice.id.starts_with("choice_ro6_wish_") {
            Some(story::saved_wish_reward(detail, current, scene, &choice.id)
                .or_bad_request("没有可兑现的无人商店奖励")?)
        } else { saved_preview };
        engine::portal::resolve_scene_node(current);
        let change = story::resolve(
            state, pkg, detail, current, player, now, &choice.id, &choice.next_scene, &choice.item_id, saved_preview,
        )?;
        Ok(StoryFollowup { events: change.events, pushes: change.pushes, map_changed: change.map_changed })
    }

    pub(in crate::rlv2) fn project_followup(
        self, state: &mut PlayerState, pkg: &Package, detail: &Record<'_>,
        current: &Value, events: &mut [Value], now: i64, story_override: bool,
    ) {
        for event in events {
            if let Some(scene) = event.pointer_mut("/content/scene") {
                if !story_override {
                    difficulty::project_exit_choices(pkg, current, scene);
                }
                story::filter_options(state, detail, current, scene, now);
                engine::scene::ensure_exit(scene);
            }
        }
    }

    pub(in crate::rlv2) fn after_action(
        self, state: &mut PlayerState, pkg: &crate::Context<'_>, now: i64, current: &mut Value,
        player: &mut Value, pushes: &mut Vec<Value>,
    ) -> RuleResult<bool> {
        mechanics::after_action(state, pkg, now, current, player, pushes)
    }
}

/// These two authored stories use literal offer and follow-up scene IDs; their
/// terminal actions are the only native MOVE/VISION pairs in the topic.
pub(in crate::rlv2) fn authored_task_menu(detail: &Record<'_>, scene: &str) -> Option<Vec<String>> {
    let (title, options): (&str, &[&str]) = match scene {
        "scene_ro6_task1_enter" => ("和平守卫者", &["choice_ro6_task1_1", "choice_ro6_task1_2"]),
        "scene_ro6_task1_1" => ("和平守卫者", &["choice_ro6_task1_3", "choice_ro6_task1_4"]),
        "scene_ro6_task1_2" => ("和平守卫者", &["choice_leave"]),
        "scene_ro6_task2_enter" => ("独活", &["choice_ro6_task2_1", "choice_ro6_task2_2"]),
        "scene_ro6_task2_1" => ("独活", &["choice_ro6_task2_3", "choice_ro6_task2_4"]),
        "scene_ro6_task2_2" => ("独活", &["choice_leave"]),
        "scene_ro6_hire1_1" | "scene_ro6_hire1_2" | "scene_ro6_hire1_3" => ("临时中介所", &["choice_leave"]),
        _ => return None,
    };
    (detail.dict_record("ChoiceScenes", scene)?.str("Title") == Some(title))
        .then(|| options.iter().map(|id| (*id).to_owned()).collect())
}

pub(in crate::rlv2) use exchange::is_relic as is_relic_exchange;
pub(in crate::rlv2) use difficulty::exit_scrap_disabled;
pub(in crate::rlv2) use relics::{grant_effect as grant_encounter_effect, instances as relic_instances, SOURCE_KEY};
pub(in crate::rlv2) use relics::surprise::rare_vehicle as rare_room_vehicle;

pub(in crate::rlv2) fn queue_marked_hunt(
    state: &mut PlayerState, current: &mut Value, detail: &Record<'_>, stage: &str, seq: i64,
) -> RuleResult<Value> {
    let event = story::queue_battle(state, current, detail, stage, seq)?;
    crate::ext::ext_set(state, relics::HUNT_MARK_EVENT, event["index"].clone())?;
    Ok(event)
}
