use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::{SeededRng, RandomSource};

mod event_kind;
pub mod edit;
pub mod inspection;
pub mod map;
pub use catalog::pools;
mod push;
pub mod settle;
pub use push::{PushSnapshot, newly_unlocked_challenge};

pub(crate) mod rogue_1;
use rogue_1::{battle as rogue_1_battle, endings as rogue_1_endings, opening as rogue_1_opening};
pub(crate) mod rogue_2;
use rogue_2::{
    archive as rogue_2_archive,
    combat as rogue_2_combat,
    commission as rogue_2_commission,
    difficulty as rogue_2_difficulty,
    events as rogue_2_events,
    modes as rogue_2_modes,
    progress as rogue_2_progress,
    story as rogue_2_story,
};
pub(crate) mod rogue_3;
use rogue_3::{chaos as rogue_3_chaos, exchange as rogue_3_exchange, modes as rogue_3_modes, progress as rogue_3_progress, story as rogue_3_story, totem as rogue_3_totem};
pub(crate) mod rogue_4;
use rogue_4::{
    challenge as rogue_4_challenge,
    era as rogue_4_era,
    mechanics as rogue_4_mechanics,
    progress as rogue_4_progress,
    refresh as rogue_4_refresh,
    relics as rogue_4_relics,
    rescue as rogue_4_rescue,
    story as rogue_4_story,
    upgrade as rogue_4_upgrade,
    weights as rogue_4_weights,
    wish as rogue_4_wish,
};
pub(crate) mod rogue_5;
use rogue_5::{combat as rogue_5_combat, copper as rogue_5_copper, mechanics as rogue_5_mechanics, progress as rogue_5_progress};
pub(crate) mod rogue_6;
use rogue_6::{
    bands as rogue_6_bands,
    battle as rogue_6_battle,
    difficulty as rogue_6_difficulty,
    effects as rogue_6_effects,
    mechanics as rogue_6_mechanics,
    opening as rogue_6_opening,
    progress as rogue_6_progress,
    relic_archive as rogue_6_relic_archive,
    relic_exchange as rogue_6_relic_exchange,
    relics as rogue_6_relics,
    scrap,
    story as rogue_6_story,
};

mod content;
pub(crate) mod economy;
mod runtime;
pub mod catalog;
mod buffs;
mod difficulty_effects;
mod growth_bands;
mod inventory;
mod opening;
mod starting_character;
mod troop;
pub use troop::sync_owned_troop;
mod random;
use buffs::runes;
#[path = "rlv2/choice/menu.rs"]
mod scene;

use content::{
    RogueTables,
    RelicBuff,
    active_relic_buffs, band_ref_rows,
    find_relic,
    relic_buffs,
    roguelike_item_type,
    vec_strings,
};
use inventory::{
    add_active_tool,
    add_explore_tool,
    add_hp,
    add_inventory_relic,
    add_property_i64,
    apply_resource_gain,
    clamp_hp_current,
    consumable_add,
    count_exploration_item,
    gain_exploration_relic,
    has_relic,
    next_slot_index,
};
use opening::{
    buff_unlocked,
    challenge_explore_tool_items,
    equivalent_grade,
    find_init_row,
    has_reached_zone3,
    init_gift_items,
    init_property,
    init_relic_items,
    module_state,
    pick_band_grant,
    startbuff_choices,
    band_options, recruit_groups, OpeningEvents,
};
pub use opening::ensure_outer_theme;
use random::{
    active_pool_config,
    pick_n,
    pick_pool_n,
    pool_index,
    pool_pick_indices,
    rng_below,
    rng_chance,
};
use scene::{
    ChoiceRow,
    EV_BATTLE_SHOP,
    EV_EXPEDITION,
    EV_PORTAL,
    EV_REST,
    EV_SACRIFICE,
    EV_SHOP,
    EV_STORY,
    EV_STORY_HIDDEN,
    EV_WISH,
    build_scene_content,
    choice_costs_affordable,
    detail_choices,
    item_pool,
    item_pool_kind,
    scene_choice_available_id,
};

mod route;
mod battle;
mod battle_pass;
pub use battle_pass::sample_cap;
pub use battle_pass::{claim_samples, purchase_levels};
use battle::rewards::award as battle_reward;
pub(crate) mod collection;
mod expedition;
pub use expedition::{confirm_expedition_return, expedition_choice};
mod choice;
pub use choice::repair_empty_stashed_ticket_choices;
pub use rogue_2_commission::{node_mission, NodeMissionAction};
pub(crate) mod common;
pub(crate) mod development;
mod dice;
use scene::encounter;
mod archive;
use archive::{endbook, ending_details};
pub use endbook::repair_ending_progress;
mod template_access;
pub use template_access::seed_template_mode_access;
mod exploration;
pub use rogue_5_copper::{copper_command, CopperCommand};
mod mercenary;
pub(crate) mod monthly;
pub use monthly::refresh_month_mission;
pub use runtime::opening::activity::{set_activity_seed, seed_expiry_due, seed_needs_recovery, expire_seed_activity, sync_seed_activities};
mod portal;
pub use portal::{repair_duel_node, reveal_walkable_from_cursor};
mod recruit;
pub use recruit::{repair_pending_reward_tickets, repair_recruit_skills};
use recruit::effects::rules as recruit_effects;
pub use recruit_effects::enable_hope_pricing;

use runtime::opening::actions as run;
pub use rogue_3_totem::{use_totem, UseTotemOutcome};
mod shop;
mod trader;
pub(crate) mod training;
pub(in crate::rlv2) mod training_effects;
pub use training::training_progress;

use battle::battle_id_for;
use economy::RunRewards;
use common::{
    current_theme, default_ending, mode_id, next_event_index, pending_event, run_counter_add, seed,
    set_event_seq, RunState,
};
use dice::{
    challenge_group, free_reroll_available, group_for_choice, roll_dice_result, sancheck_group,
};

pub use battle::{
    battle_finish, battle_finish_with_data, move_and_battle_start, start_queued_battle,
    BattleFinishOutcome, BattleOutcome,
};
pub use battle_reward::{choose_battle_reward, finish_battle_reward};
use choice::{
    advance_after_node_leave, cursor_node, CursorNode, dice_event_content,
    merge_generated_zones,
};
pub use choice::{select_choice, SelectChoiceOutcome};
pub use development::unlock_buff;
pub use dice::dice_choice;
pub use exploration::{
    confirm_predict, confirm_zone_reward, finish_event, move_to, read_ending_change, reroll_node,
};
pub use portal::{
    grid_empty_step, grid_move_and_battle_start, grid_move_to, grid_read_step_zero,
    leave_special_zone,
};
pub use recruit::{
    active_recruit_ticket, choose_initial_recruit_set, close_recruit_ticket,
    get_ticket_assist_list, recruit_assist_char, recruit_char, stash_recruit_ticket,
    use_stashed_ticket, RecruitOutcome,
};
use recruit::add_recruit_ticket_entry;
pub use run::{
    choose_initial_explore_tool, choose_initial_relic, create_game, give_up_game, set_pinned,
};
pub use rogue_4::mechanics::{alchemy, alchemy_reward, lose_fragment, set_troop_carry, use_inspiration};
pub use rogue_4_upgrade::{seed_template_rogue_4_node_upgrades, upgrade_node};
pub use scrap::{
    scrap_change_vehicle, scrap_discard, scrap_identify, scrap_sacrifice_choice,
    ScrapIdentifyOutcome,
};
pub use shop::shop_action_with_pushes;
use shop::{
    build_shop_content, rebuild_shop_for_event,
    shop_content,
};
pub use shop::{buy_goods, leave_shop, refresh_shop, shop_action, shop_battle_start};
pub use trader::{bank_put, bank_withdraw, confirm_trader_return};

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

/// 黑流奖励算法在建局时固定，同一局沿用相同版本。
#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Rogue6PoolRevision {
    Legacy,
    RarityV1,
}

pub struct CreateGameArgs {
    pub theme: String,
    pub mode: String,
    pub mode_grade: i64,
    pub predefined_id: Option<String>,
    pub activity_id: Option<String>,
    pub rogue_6_pool_revision: Rogue6PoolRevision,
}

pub enum GiveUpOutcome {
    Cleared,
    NoRun,
    AlreadySettling,
}

pub use training_effects::owned_at_start;
pub use development::{theme_developments, unlock_difficulty_links};
pub use rogue_6::progress::{CheckedRogue6, sync_cached as sync_rogue_6, ending_clears as rogue_6_ending_clears};
pub use rogue_4::progress::{CheckedRogue4, sync as sync_rogue_4, run_count as rogue_4_run_count, best_normal_grade as rogue_4_best_normal_grade};
pub use rogue_3::progress::sync as sync_rogue_3;
pub use rogue_5::progress::sync as sync_rogue_5;
pub use rogue_2::progress::{progress as rogue_2_progress_value, conditionally_unlocked_band as rogue_2_band_unlocked, best_normal_grade as rogue_2_best_normal_grade};
