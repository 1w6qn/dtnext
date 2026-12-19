//! 集成战略 V2 规则门面。业务阶段按 run、exploration、battle、shop、recruit 等模块划分。
//! 跨阶段事件序号、确定性种子和运行计数器由 common 维护；状态仍由所属 shard 独占。
//! 地图生成、抽取权重与结算分别归入 map、pools、settle；共享节点类型及内容表键由本领域统一维护。

use dtnext_data::{Package, Record};
use dtnext_rules_core::tables::RLV2_TABLE;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use pools::{PoolKind, RunPoolConfig};
use dtnext_rules_core::random::{SeededRng, RandomSource};
use crate::RuleError;

mod event_kind;
pub mod inspection;
pub mod map;
pub mod pools;
mod push;
pub mod settle;
pub use push::{PushSnapshot, newly_unlocked_challenge};

pub(crate) mod blackstream;
use blackstream::{
    bands as blackstream_bands,
    battle as blackstream_battle,
    difficulty as blackstream_difficulty,
    effects as blackstream_effects,
    expedition as blackstream_expedition,
    mechanics as blackstream_mechanics,
    opening as blackstream_opening,
    progress as blackstream_progress,
    relic_archive as blackstream_relic_archive,
    relic_exchange as blackstream_relic_exchange,
    relics as blackstream_relics,
    scrap,
    story as blackstream_story,
};
pub(crate) mod caerula;
use caerula::{
    archive as caerula_archive,
    combat as caerula_combat,
    commission as caerula_commission,
    difficulty as caerula_difficulty,
    events as caerula_events,
    modes as caerula_modes,
    progress as caerula_progress,
    story as caerula_story,
};
pub(crate) mod jiyuan;
use jiyuan::{combat as jiyuan_combat, copper as jiyuan_copper, mechanics as jiyuan_mechanics, progress as jiyuan_progress};
pub(crate) mod phantom;
use phantom::{battle as phantom_battle, endings as phantom_endings, opening as phantom_opening};
pub(crate) mod sami;
use sami::{chaos as sami_chaos, exchange as sami_exchange, modes as sami_modes, progress as sami_progress, story as sami_story, totem as sami_totem};
pub(crate) mod sarkaz;
use sarkaz::{
    challenge as sarkaz_challenge,
    era as sarkaz_era,
    mechanics as sarkaz_mechanics,
    progress as sarkaz_progress,
    refresh as sarkaz_refresh,
    relics as sarkaz_relics,
    rescue as sarkaz_rescue,
    story as sarkaz_story,
    upgrade as sarkaz_upgrade,
    weights as sarkaz_weights,
    wish as sarkaz_wish,
};

mod content;
mod inventory;
mod opening;
mod random;
mod scene;

use content::{
    RelicBuff,
    band_ref_rows,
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
    inventory_obj,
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
    normalize_mode_name,
    pick_band_grant,
    startbuff_choices,
    startbuff_scene,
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
    scene_choice_available,
    scene_choice_available_id,
    theme_number,
};

mod battle;
mod battle_pass;
pub use battle_pass::sample_cap;
pub use battle_pass::{claim_samples, purchase_levels};
mod battle_reward;
pub(crate) mod collection;
pub use blackstream_expedition::{confirm_expedition_return, expedition_choice};
mod choice;
pub use choice::repair_empty_stashed_ticket_choices;
pub use caerula_commission::{node_mission, NodeMissionAction};
pub(crate) mod common;
pub(crate) mod development;
mod dice;
mod encounter;
mod endbook;
pub use endbook::repair_ending_progress;
mod template_access;
pub use template_access::seed_template_mode_access;
mod exploration;
pub use jiyuan_copper::{copper_command, CopperCommand};
mod mercenary;
pub(crate) mod monthly;
pub use monthly::refresh_month_mission;
mod portal;
pub use portal::{repair_duel_node, reveal_walkable_from_cursor};
mod recruit;
pub use recruit::{repair_pending_reward_tickets, repair_recruit_skills};
mod recruit_effects;
/// 由分片在实时请求前持久化；重放旧日志不会提前启用新定价。
pub fn enable_hope_pricing(state: &mut PlayerState) -> Result<(), RuleError> {
    recruit_effects::enable_hope_pricing(state)
}

mod run;
pub use sami_totem::{use_totem, UseTotemOutcome};
mod shop;
pub use shop::repair_rl06_shop_prices;
mod trader;
pub(crate) mod training;
mod training_effects;
pub use training::training_progress;

use battle::battle_id_for;
use battle_reward::grant_reward_item;
use common::{
    current_theme, default_ending, mode_id, next_event_index, pending_event, run_counter_add, seed,
    set_event_seq,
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
    advance_after_node_leave, cursor_node, cursor_node_with_index, dice_event_content,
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
use recruit::{add_recruit_ticket_entry, gain_recruit_ticket};
pub use run::{
    choose_initial_explore_tool, choose_initial_relic, create_game, give_up_game, set_pinned,
};
pub use sarkaz::mechanics::{alchemy, alchemy_reward, lose_fragment, set_troop_carry, use_inspiration};
pub use sarkaz_upgrade::{seed_template_sarkaz_node_upgrades, upgrade_node};
pub use scrap::{
    scrap_change_vehicle, scrap_discard, scrap_identify, scrap_sacrifice_choice,
    ScrapIdentifyOutcome,
};
pub use shop::shop_action_with_pushes;
use shop::{
    build_shop_content, find_shop_event, pending_has_battle, rebuild_shop_for_event,
    replace_shop_content, shop_content,
};
pub use shop::{buy_goods, leave_shop, refresh_shop, shop_action, shop_battle_start};
pub use trader::{bank_put, bank_withdraw, confirm_trader_return};

const RLV2_DETAILS: &str = "Details";
const RLV2_MODULES: &str = "Modules";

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
    let last = state
        .get_i64(&["rlv2", "outer", theme, "record", "last"])
        .unwrap_or_default();
    last > 0
        && pkg
            .root_record(RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
            .and_then(|root| root.table("Constant")?.i64(field))
            .is_some_and(|seconds| seconds > 0 && now < last.saturating_add(seconds))
}

/// 黑流奖励算法在建局时钉住，避免重放旧 WAL 时重新抽出不同奖励。
#[derive(Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum BlackstreamPoolRevision {
    Legacy,
    RarityV1,
}

/// createGame 请求（契约 RoguelikeTopicCreateGameRequest）。
pub struct CreateGameArgs {
    pub theme: String,
    pub mode: String,
    pub mode_grade: i64,
    pub predefined_id: Option<String>,
    pub activity_id: Option<String>,
    pub blackstream_pool_revision: BlackstreamPoolRevision,
}

/// 放弃请求是否改变了对局。
pub enum GiveUpOutcome {
    Cleared,
    NoRun,
    AlreadySettling,
}

pub use training::owned_at_start;
pub use development::{theme_developments, unlock_difficulty_links};
pub use jiyuan::mechanics::record_ending as record_jiyuan_ending;
pub use blackstream::progress::{CheckedBlackstream, sync_cached as sync_blackstream, ending_clears as blackstream_ending_clears};
pub use sarkaz::progress::{CheckedSarkaz, sync as sync_sarkaz, run_count as sarkaz_run_count, best_normal_grade as sarkaz_best_normal_grade};
pub use sami::progress::sync as sync_sami;
pub use jiyuan::progress::sync as sync_jiyuan;
pub use caerula::progress::{progress as caerula_progress_value, conditionally_unlocked_band as caerula_band_unlocked, best_normal_grade as caerula_best_normal_grade};
