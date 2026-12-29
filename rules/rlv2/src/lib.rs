mod admin;
mod battle;
mod buffs;
pub mod catalog;
mod context;
mod economy;
mod events;
mod exploration;
mod progression;
mod recruit;
mod runtime;
pub mod settle;
mod themes;

pub use admin::{edit, inspection};
pub use battle::{
    BattleFinishOutcome, BattleOutcome, battle_finish, battle_finish_with_data,
    move_and_battle_start, start_queued_battle,
};
pub use battle::rewards::award::{choose_battle_reward, finish_battle_reward};
pub use catalog::pools;
pub use catalog::content::normal_band_id;
pub use context::{Context, Services, Settlement};
pub use economy::shop::{
    buy_goods, leave_shop, refresh_shop, repair_rogue_6_shop_prices, shop_action,
    shop_action_with_pushes, shop_battle_start,
};
pub use economy::trader::{bank_put, bank_withdraw, confirm_trader_return};
pub use events::choice::{SelectChoiceOutcome, repair_empty_stashed_ticket_choices, select_choice};
pub use events::dice::dice_choice;
pub use exploration::{
    confirm_predict, confirm_zone_reward, finish_event, map, move_to, read_ending_change,
    reroll_node,
};
pub use exploration::expedition::{confirm_expedition_return, expedition_choice};
pub use exploration::portal::{
    grid_empty_step, grid_move_and_battle_start, grid_move_to, grid_read_step_zero,
    leave_special_zone, repair_duel_node, reveal_walkable_from_cursor,
};
pub use progression::archive::collections::sync_collections;
pub use progression::archive::endbook::repair_ending_progress;
pub use progression::battle_pass::{claim_samples, purchase_levels, sample_cap};
pub use progression::development::{theme_developments, unlock_buff, unlock_difficulty_links};
pub use progression::monthly::refresh_month_mission;
pub use progression::records::{ExplorationCounts, sync_private_records};
pub use progression::training::training_progress;
pub use progression::training::effects::owned_at_start;
pub use recruit::{
    RecruitOutcome, active_recruit_ticket, choose_initial_recruit_set, close_recruit_ticket,
    get_ticket_assist_list, recruit_assist_char, recruit_char, repair_pending_reward_tickets,
    repair_recruit_skills, stash_recruit_ticket, use_stashed_ticket,
};
pub use runtime::common::completed_grade;
pub use runtime::opening::actions::{
    choose_initial_explore_tool, choose_initial_relic, create_game, give_up_game, set_pinned,
};
pub use runtime::opening::setup::ensure_outer_theme;
pub use runtime::opening::template::seed_template_mode_access;
pub use runtime::push::{PushSnapshot, newly_unlocked_challenge};
pub use runtime::seed::{expire_preset, preset_expired, set_seed};
pub use themes::rogue_2::commission::{NodeMissionAction, node_mission};
pub use themes::rogue_3::progress::sync as sync_rogue_3;
pub use themes::rogue_3::totem::{UseTotemOutcome, use_totem};
pub use themes::rogue_4::mechanics::{
    alchemy, alchemy_reward, lose_fragment, set_troop_carry, use_inspiration,
};
pub use themes::rogue_4::progress::{
    CheckedRogue4, run_count as rogue_4_run_count, sync as sync_rogue_4,
};
pub use themes::rogue_4::upgrade::{seed_template_rogue_4_node_upgrades, upgrade_node};
pub use themes::rogue_5::copper::{CopperCommand, copper_command};
pub use themes::rogue_5::progress::sync as sync_rogue_5;
pub use themes::rogue_6::progress::{
    CheckedRogue6, ending_clears as rogue_6_ending_clears, sync_cached as sync_rogue_6,
};
pub use themes::rogue_6::scrap::{
    ScrapIdentifyOutcome, scrap_change_vehicle, scrap_discard, scrap_identify,
    scrap_sacrifice_choice,
};

use dtnext_data::{Package, Record};
use dtnext_rules_core::ext;
use dtnext_rules_core::random::{RandomSource, SeededRng};
use dtnext_state::PlayerState;
use serde_json::{Map, Value, json};

use catalog::content;
use economy::{RunRewards, inventory, shop, trader};
use events::{choice, dice, kind as event_kind, scene};
use exploration::{expedition, portal};
use progression::{
    archive, bands as growth_bands, collection, development, difficulty as difficulty_effects,
    monthly, records, training,
};
use recruit::{
    add_recruit_ticket_entry, gain_recruit_ticket, mercenary, starting as starting_character,
};
use runtime::{common, push, random, seed as seed_mode, statistics};
use runtime::opening::setup as opening;
use themes::*;

use archive::{endbook, ending_details};
use battle::battle_id_for;
use battle::rewards::award as battle_reward;
use buffs::runes;
use choice::{
    CursorNode, advance_after_node_leave, cursor_node, dice_event_content, merge_generated_zones,
};
use common::{
    RunState, current_theme, default_ending, mode_id, next_event_index, pending_event,
    reserve_opening_events, run_counter_add, seed,
};
use content::{
    RelicBuff, active_relic_buffs, band_ref_rows, find_relic, relic_buffs, roguelike_item_type,
    vec_strings,
};
use dice::{
    challenge_group, free_reroll_available, group_for_choice, roll_dice_result, sancheck_group,
};
use inventory::{
    add_active_tool, add_explore_tool, add_hp, add_inventory_relic, add_property_i64,
    apply_resource_gain, clamp_hp_current, consumable_add, gain_exploration_relic, has_relic,
    next_slot_index,
};
use opening::{
    OpeningEvents, band_options, buff_unlocked, challenge_explore_tool_items, equivalent_grade,
    find_init_row, has_reached_zone3, init_gift_items, init_property, init_relic_items,
    module_state, pick_band_grant, recruit_groups, startbuff_choices,
};
use pools::{PoolKind, RunPoolConfig};
use random::{
    active_pool_config, pick_n, pick_pool_n, pool_index, pool_pick_indices, rng_below, rng_chance,
};
use recruit::effects::rules as recruit_effects;
use scene::{
    ChoiceRow, EV_BATTLE_SHOP, EV_EXPEDITION, EV_PORTAL, EV_REST, EV_SACRIFICE, EV_SHOP, EV_STORY,
    EV_STORY_HIDDEN, EV_WISH, build_scene_content, choice_costs_affordable, detail_choices,
    encounter, item_pool, item_pool_kind, scene_choice_available_id,
};
use shop::{
    build_shop_content, find_shop_event, pending_has_battle, rebuild_shop_for_event,
    replace_shop_content, shop_content,
};
use statistics::count_exploration_item;
use training::effects as training_effects;

fn authored_reopen_cooldown_active(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    mode: &str,
    now: i64,
) -> bool {
    let field = match mode {
        "NORMAL" => "OrdiModeReOpenCoolDown",
        "MONTH_TEAM" => "MonthModeReOpenCoolDown",
        _ => return false,
    };
    let last = state.get_i64_or_zero(&["rlv2", "outer", theme, "record", "last"]);
    last > 0
        && pkg.rogue_root()
            .and_then(|root| root.table("Constant")?.i64(field))
            .is_some_and(|seconds| seconds > 0 && now < last.saturating_add(seconds))
}

pub struct CreateGameArgs {
    pub theme: String,
    pub mode: String,
    pub mode_grade: i64,
    pub predefined_id: Option<String>,
    pub activity_id: Option<String>,
}

pub enum GiveUpOutcome {
    Cleared,
    NoRun,
    AlreadySettling,
}
