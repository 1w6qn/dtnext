mod cost;
mod exit;
mod items;
mod scenes;

use cost::{
    apply_choice_cost, ChoiceCostReceipt, DescribedCost, incident_has_cost, pay_choice_resource,
    tagged_loss, trade_failed,
};
use exit::advance_after_exit;
pub(crate) use exit::{
    advance_after_node_leave, advance_after_sky_entry, advance_after_sky_return, cursor_node,
    CursorNode, LeaveAdvance, merge_generated_zones, sky_return_if_exhausted,
};
use items::{add_choice_reward, choice_deterministic_items, ChoiceGrants, description_get_effects};
use scenes::{chain_scene_event_native, incident_battle_stage, portal_scene_destination};
pub use scenes::repair_empty_stashed_ticket_choices;
pub(crate) use scenes::{
    chain_scene_event, dice_event_content, pinned_scene_content, pinned_scene_content_native,
    stage_exists,
};

use crate::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use crate::exploration::{advance_zone_flow, node_position_is, refresh_cursor_fog, ZoneFlow};
use crate::economy::{ResourceQuote, SpendKind};
use crate::runtime::pending::{scene_content, BarrierPolicy, PendingQueue};
use crate::runtime::profile::{choice as selection, Topic};
use selection::{flow, grid, menu, rewards, rolls, routes, SceneStyle};
use crate::*;

const CHOICE_LEAVE: i64 = 1;
const CHOICE_TELEPORT: i64 = 7;
const CHOICE_EXPEDITION: i64 = 8;
const CHOICE_WISH: i64 = 9;
const CHOICE_WISH_ALL: i64 = 12;
pub(crate) const CHOICE_USE_STASHED_TICKET: i64 = 14;
const CHOICE_EXPEDITION_ALL: i64 = 15;
const CHOICE_EXPEDITION_RETURN_ALL: i64 = 16;
const CHOICE_JUMP_PROB: i64 = 22;
const CHOICE_JUMP: i64 = 23;
const CHOICE_ZONE_END: i64 = 24;

#[derive(Debug, Clone, Default)]
pub struct SelectChoiceOutcome {
    pub items: Vec<Value>,
    pub push_messages: Vec<Value>,
}

pub fn select_choice(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: &str,
) -> RuleResult<SelectChoiceOutcome> {
    common::resolve_event(state, pkg, now, |state| select_choice_inner(state, pkg, now, choice))
}

/// The accepted wire event, its original slot, and its already projected
/// option. Resolutions may choose new continuations but cannot rebuild this menu.
struct ChoicePlan {
    event: Value,
    position: usize,
    row: ChoiceRow,
    projected: encounter::ProjectedChoice,
}

impl ChoicePlan {
    fn read(
        theme: &str, current: &Value, player: &Value, detail: &Record<'_>, choice: &str,
    ) -> RuleResult<Self> {
        let pending = BarrierPolicy::for_theme(theme).first_scene(current, player)?;
        let row = scene::find_choice(detail, choice)
            .ok_or_else(|| RuleError::bad_request(format!("未知的场景选项：{choice}")))?;
        let projected = encounter::ProjectedChoice::select(
            pending.content()?, choice, scene::authored_choice_condition(current, detail, &row),
        )?;
        Ok(Self { event: pending.event.clone(), position: pending.position, row, projected })
    }
}

fn select_choice_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: &str,
) -> RuleResult<SelectChoiceOutcome> {
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    if theme == Topic::Rogue6.id() {
        crate::rogue_6_story::repair_wish_pending(&detail, &mut current);
    } else if theme == Topic::Rogue2.id() {
        crate::rogue_2_events::repair_safe_house_pending(&detail, &mut current);
    }
    if let Some(choose_support) = selection::for_theme(&theme).opening
        .filter(|_| current["player"]["state"] == "INIT")
    {
        let outcome = choose_support(
            state, pkg, &detail, current, choice, now, pool_config.as_ref(),
        )?;
        crate::ext::ext_set(state, &["rlv2", "run", "initial", "support"], json!(choice))?;
        return Ok(outcome);
    }
    let player = &current["player"];
    common::ensure_active(player)?;
    let ChoicePlan {
        event,
        position,
        row,
        projected,
    } = ChoicePlan::read(&theme, &current, player, &detail, choice)?;
    // 旧随机事件池可能在第八层之外发出“谋定”。保留原场景，移除无法生效的终局选择。
    if theme == Topic::Rogue5.id() && choice.starts_with("choice_ro5_end4_")
        && player["cursor"]["zone"].as_i64().is_some_and(|zone| zone != 8)
        && matches!(event["content"]["scene"]["id"].as_str(), Some("scene_ro5_end4_enter" | "scene_ro5_end4_1"))
    {
        let scene = &mut current["player"]["pending"][position]["content"]["scene"];
        for (id, flag) in scene["choices"].as_object_mut().or_internal("谋定选项缺失")? {
            if id.starts_with("choice_ro5_end4_") {
                *flag = json!(0);
            }
        }
        scene::ensure_exit(scene);
        state.save_part("player", current["player"].take())?;
        return Ok(SelectChoiceOutcome::default());
    }
    let selected = SceneChoice {
        pkg,
        now,
        theme: &theme,
        detail: &detail,
        pool: pool_config.as_ref(),
        id: choice,
        rules: selection::for_theme(&theme),
        event: &event,
        event_type: event.field_str("type").unwrap_or_default(),
        event_index: event.field_str("index").unwrap_or_default(),
        scene: scene_content(&event).or_bad_request("当前场景事件内容缺失")?,
        row,
    };
    let draft = ChoiceDraft::open(state, current)?;
    selected.apply(draft, position, projected)
}

struct SceneChoice<'a> {
    pkg: &'a crate::Context<'a>,
    now: i64,
    theme: &'a str,
    detail: &'a Record<'a>,
    pool: Option<&'a RunPoolConfig>,
    id: &'a str,
    rules: selection::ChoiceRules,
    event: &'a Value,
    event_type: &'a str,
    event_index: &'a str,
    scene: &'a Value,
    row: ChoiceRow,
}

type ChoiceDraft<'a> = crate::runtime::ActionContext<'a, SelectChoiceOutcome>;

struct SceneRoute {
    trial_failed: bool,
    finale_scene: bool,
    incident: bool,
    authored_chance: bool,
    quiet_room: bool,
    grid_quest: bool,
}

impl SceneChoice<'_> {
    fn apply(
        mut self,
        mut draft: ChoiceDraft<'_>,
        position: usize,
        projected: encounter::ProjectedChoice,
    ) -> RuleResult<SelectChoiceOutcome> {
        let safe_house = if self.theme == Topic::Rogue2.id() {
            crate::rogue_2_events::safe_house_selection(
                self.detail,
                &draft.current,
                self.scene["id"].as_str().unwrap_or_default(),
                self.id,
            )?
        } else {
            None
        };
        let route = self.prepare(&mut draft)?;
        if self.event_type == "SCENE" && self.theme != Topic::Rogue2.id() {
            crate::settle::record_scene(draft.state, &draft.current, self.scene, self.id)?;
        }
        if self.theme == Topic::Rogue5.id() && self.event_type == "SCENE" {
            use crate::rogue_5_copper::exchange;
            if scene::garden_hp_copper_exchange(&self.row) {
                let prompt = exchange::prompt(draft.state, self.event, &self.row)?;
                draft.save_prompt(position, prompt)?;
                return Ok(draft.outcome);
            }
            if let Some(coin) = exchange::pickup(draft.state, self.pkg, self.event, &self.row, self.now)? {
                draft.outcome.items.push(json!({"id":coin, "count":1}));
                return Ok(draft.outcome);
            }
        }
        let agent_box = if let Some(coin) = self.rules.coin {
            match coin.before_choice(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                &draft.player,
                self.scene,
                self.event,
                &mut self.row,
                position,
                self.event_index,
            )? {
                coin::CoinPrompt::Completed => return Ok(draft.outcome),
                coin::CoinPrompt::Continue(continuation) => continuation,
                coin::CoinPrompt::Draw(draw) => return self.draw_coin(draft, position, draw),
                coin::CoinPrompt::Gild { event, all } => {
                    draft.save_prompt(position, event)?;
                    coin.after_gild_prompt(draft.state, self.pkg, self.now, all)?;
                    return Ok(draft.outcome);
                }
            }
        } else {
            None
        };
        // 选项记录归属原游标，铜钱子菜单不计入已选场景。
        if self.event_type == "SCENE" {
            if let Some(scene_id) = self.scene["id"].as_str() {
                crate::ending_details::note_scene_choice(
                    draft.state,
                    self.pkg,
                    &draft.current,
                    scene_id,
                    self.id,
                    self.now,
                )?;
            }
        }
        if route.grid_quest {
            return self.grid_quest(draft);
        }
        if let Some(grid) = self.rules.grid.filter(|grid| grid.resolves_story(self.id)) {
            return self.grid_story(draft, grid, projected.first_reward_id());
        }

        self.resolve(draft, route, projected, safe_house, agent_box)
    }

    fn resolve(
        mut self,
        mut draft: ChoiceDraft<'_>,
        route: SceneRoute,
        projected: encounter::ProjectedChoice,
        safe_house: Option<Vec<(String, i64)>>,
        agent_box: Option<crate::rogue_5_copper::agent::BoxOutcome<'_>>,
    ) -> RuleResult<SelectChoiceOutcome> {
        let vision_choice_fee =
            routes::vision_choice_allows(self.pkg, self.theme, &draft.current, self.id).is_some()
                && incident_has_cost(&self.row.description);
        let portal = self.plan_portal(&mut draft)?;
        let dequantization = routes::choice_dequantization(
            self.pkg,
            self.theme,
            &draft.current,
            self.event_type,
            self.event_index,
            self.id,
        );
        let before = self.begin(&mut draft)?;
        let (cost, dice) = self.settle(
            &mut draft,
            &route,
            portal.as_ref(),
            vision_choice_fee,
            projected,
            safe_house,
        )?;
        if self.theme == Topic::Rogue5.id() && self.event_type == "SCENE" {
            if let Some(scene_id) = self.scene["id"].as_str() {
                crate::rogue_5::battle::record_choice_layers(
                    self.pkg,
                    &mut draft.current,
                    scene_id,
                    self.id,
                );
            }
        }
        let map_changed = self.rules.story.apply(routes::AfterSelection {
            state: draft.state,
            pkg: self.pkg,
            detail: self.detail,
            current: &mut draft.current,
            player: &mut draft.player,
            choice: &self.row,
            now: self.now,
            finale_scene: route.finale_scene,
            pushes: &mut draft.outcome.push_messages,
        })?;
        if let Some(dequantization) = dequantization {
            dequantization.finish(
                draft.state,
                self.pkg,
                &mut draft.current,
                &mut draft.player,
                cost.paid_gold_or_hope,
                cost.collapse_growth_already_rewarded,
            )?;
        }

        let mut next = Continuation::new(map_changed);
        let sky_entry = matches!(portal, Some(Portal::Sky));
        self.queue(&mut draft, &route, portal, dice, &mut next)?;
        self.finish(
            draft,
            before,
            next,
            agent_box,
            sky_entry,
            route.trial_failed,
        )
    }
}

mod battle;
mod continuation;
mod destination;
mod finish;
mod grants;
mod prompt;
mod roll;
mod settlement;

use continuation::Continuation;
use destination::Portal;
use settlement::DiceRewards;

pub(crate) mod policy;
pub(crate) mod coin;
pub(crate) mod story;
