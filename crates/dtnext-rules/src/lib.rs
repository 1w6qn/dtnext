//! 业务规则（纯函数 + 显式状态读写，不做 IO）。
//!
//! 规则层只依赖 (内容包, 玩家状态)，不碰网络/日志/时间：时间由调用方传入，
//! 便于回放与确定性测试。M0 只接 useItem；后续模块按同一形状叠加。

pub mod accrue;
pub mod act11d0;
pub mod act12side;
pub mod act24side;
pub mod act25side;
pub mod act13d5;
pub mod act13side;
pub mod act17side;
pub mod act19side;
pub mod act20side;
pub mod act21side;
pub mod act27side;
pub mod act29side;
pub mod act32side;
pub mod act3d0;
pub mod act35side;
pub mod act36side;
pub mod act38side;
pub mod act42side;
pub mod act44side;
pub mod act45side;
pub mod act46side;
pub mod act54side;
pub mod act55side;
pub mod activity_checkin;
pub mod april_fool;
pub mod arcade;
pub mod arkhub;
pub mod arkodc;
pub mod autochess;
pub mod battle;
pub mod blob_source;
pub mod building_skills;
pub mod business_card;
pub mod cg_gallery;
mod calendar;
pub mod campaign;
pub mod char_grant;
pub mod char_growth;
pub mod char_ops;
pub mod char_rotation;
pub mod checkin;
pub mod clue;
pub mod construction;
pub mod credit_shop;
pub mod crisis;
pub mod depot;
pub mod diy;
pub mod equip;
pub mod equipment_mission;
pub mod ext;
pub mod formula_unlock;
pub mod furniture;
pub mod gacha;
pub mod grant;
pub mod gallery;
pub mod home;
pub mod housing;
pub mod intimacy;
pub mod invite;
pub mod item;
pub mod labor;
pub mod limited_shop;
pub mod mainline_clue;
pub mod manufacture;
pub mod medal;
pub mod medal_progress;
pub mod meeting_board;
pub mod mission;
pub mod mood;
pub mod open_server;
pub mod pay;
pub mod performance_story;
pub mod preset;
pub mod quest;
mod random;
pub mod recal_rune;
pub mod recruit;
pub mod recycle;
pub mod reset;
pub mod reslock;
pub mod resource_points;
pub mod retro;
pub mod retro_refresh;
pub mod retro_pass;
pub mod rlv2;
pub mod rlv2_map;
pub mod rlv2_pools;
pub mod rlv2_settle;
pub mod rune;
pub mod room;
pub mod room_speed;
pub mod save_repair;
pub mod settings;
pub mod shop;
pub mod shop_buy;
mod shop_items;
pub mod six_star;
pub mod social_ops;
pub mod social_profile;
pub mod social_credit;
pub mod social_events;
pub mod building_events;
pub mod social_sort;
pub mod sp_char;
pub mod special_operator;
pub mod specialization;
pub mod story_collection;
pub mod story_review;
pub mod sync_refresh;
pub mod template_shop;
pub mod template_trap;
pub mod tower;
pub mod trading;
pub mod training_ground;
pub mod user_profile;
pub mod vec_break;
pub mod workshop;
pub mod workshop_synth;

pub use accrue::{
    accrue_char_ap, accrue_passive, accrue_training, accrue_warmup, load_building_constants,
    BuildingConstants, PassiveAccrual, TrainingAccrual, DEFAULT_BASIC_FAVOR_PER_DAY,
    DEFAULT_LABOR_RECOVER_TIME, MAX_CHAR_AP,
};
pub use battle::{
    battle_finish_with_stats as standard_battle_finish_with_stats,
    battle_finish as standard_battle_finish, battle_finish_replay as standard_battle_finish_replay,
    battle_start as standard_battle_start, battle_start_replay as standard_battle_start_replay,
    load_battle_replay as quest_get_battle_replay, mini_battle_start, minimal_battle_start,
    paradox_meta, replay_stage_for_battle as quest_replay_stage_for_battle,
    resolve_stage as resolve_battle_stage, save_battle_replay as quest_save_battle_replay,
    save_battle_replay_replay as quest_save_battle_replay_replay, BattleStartOptions,
    FinishReplay as StandardBattleFinishReplay, MiniBattleStart, ParadoxAddon, ParadoxMeta,
    StandardBattleFinishOutcome, StandardBattleStage, StandardBattleStartOutcome,
    StartWrites as StandardBattleStartWrites,
};
pub use blob_source::{BlobSource, DirSource, MemorySource};
pub use business_card::{edit_name_card, NameCardKind};
pub use campaign::{
    battle_sweep, break_reward, ex_mission_reward, BreakRewardOutcome, SweepOutcome,
};
pub use char_grant::{grant_char, CharGetOutcome, CharPotent};
pub use char_growth::{
    evolve_char, evolve_char_use_item, upgrade_char, upgrade_char_level_max_use_item,
    upgrade_specialized_skill_use_item, GrowthOutcome,
};
pub use char_ops::{
    batch_set_char_voice_lan, boost_potential, change_char_skin, change_char_template,
    change_mark_star, change_skin_sp_state, set_char_voice_lan, set_default_skill, upgrade_skill,
    validate_char_instances, CharCostItem, CharOutcome,
};
pub use char_rotation::{
    create_preset, delete_preset, set_current, update_preset, DEFAULT_BACKGROUND,
    DEFAULT_PRESET_NAME, DEFAULT_PROFILE, DEFAULT_PROFILE_INST, DEFAULT_THEME,
};
pub use cg_gallery::{add_cg_collection, cg_collection, remove_cg_collection};
pub use checkin::{check_in, long_term_check_in_reward, team_collection_reward, CheckInOutcome};
pub use clue::{
    accrue_meeting, delete_own_clue, delete_receive_clue, get_clue_box, get_daily_clue,
    get_meetingroom_reward, load_clue_constants, meeting_speed, put_clue_to_the_board,
    put_clue_to_the_board_auto, receive_clue_to_stock, send_clue, send_clue_auto,
    take_clue_from_board, BoardOutcome, ClueBoxOutcome, ClueConstants, DailyClueOutcome,
    DeleteClueOutcome, MeetingAccrual, MeetingRewardOutcome, MeetingSpeed, ReceiveClueOutcome,
    SendClueOutcome, CLUE_BASE_SECONDS, CLUE_TABLE, MEETING_PHASE_EFFICIENCY,
};
pub use construction::{
    build_room, complete_upgrade_room, degrade_room, room_can_level_down, room_max_level,
    room_phase, room_type_flag, upgrade_room, BuildCost, BuildCostItem, BuildReject,
    BuildRoomOutcome, CompleteOutcome, DegradeOutcome, DegradeReject, RoomPhase, UpgradeOutcome,
    UpgradeReject, ITEM_TYPE_GOLD, ROOM_TYPE_FUNCTIONAL,
};
pub use crisis::{
    v1_battle_finish, v1_battle_start, v1_buy_goods, v1_challenge_reward_all,
    v1_challenge_reward_point, v1_challenge_reward_task, v1_get_all_items,
    v1_get_info, v1_unlock_map_rank, v1_unlock_rune, v2_battle_finish, v2_battle_finish_replay,
    v2_battle_start, v2_buy_good, v2_confirm_missions, v2_get_info,
    v2_get_snapshot, CrisisBattleStart, CrisisEmptyOutcome, CrisisTables, CrisisV1Finish,
    CrisisV1Info, CrisisV2Finish, CrisisV2Info, CRISIS_V1_DIR, CRISIS_V2_DIR,
};
pub use depot::{
    apply_char_voucher, apply_material_voucher, char_info_json, detail_json, full_potential_count,
    material_info_json, material_pool, plan_char_voucher, plan_material_voucher,
    use_full_potential, use_option_voucher, voucher_gacha, voucher_info, voucher_seed, VoucherInfo,
    VoucherItem, VoucherRng, VoucherTable,
};
pub use diy::{
    change_diy_solution, save_diy_preset_solution, upgrade_diy_level, ChangeDiyOutcome,
    DiyLevelOutcome, SavePresetOutcome,
};
pub use equip::{set_equipment, unlock_equipment, upgrade_equipment, EquipOutcome};
pub use equipment_mission::{
    apply_equip_mission_progress, record_battle_progress as record_equip_mission_progress,
    EquipBattleInput, EquipMissionAdvance,
};
pub use ext::{ext_get, ext_object_keys, ext_remove, ext_set, migrate as migrate_extensions, EXT};
pub use furniture::{
    decompose_furniture, load_furniture_index, DecomposeReject, DecompositionOutcome,
    FurnitureIndex, FurnitureInfo,
};
pub use gacha::{
    advanced_gacha, choose_pool_up, claim_free_char, pool_detail, pool_rule_type, rule_container,
    ten_advanced_gacha, GachaTables, PoolInfo, GACHA_DETAIL_FILE, GACHA_TABLE,
};
pub use grant::{grant_reward, grant_rewards, merge_item, merge_items, RewardBundle};
pub use home::{
    background_known, char_known, npc_audio_change_lan, set_background, set_home_theme,
    set_low_power, theme_known, NpcAudioOutcome, VOICE_LANGS,
};
pub use housing::{
    clean_room_slot, set_private_dorm_owner, CleanRoomOutcome, CleanRoomReject, DormReject,
    SetDormOwnerOutcome,
};
pub use intimacy::{
    add_favor, confirm_private_dorm_intimacy, gain_all_intimacy, gain_assist_intimacy,
    gain_intimacy, intimacy_gain, load_max_favor, AllIntimacyOutcome, AssistIntimacyOutcome,
    IntimacyOutcome, PrivateDormIntimacyOutcome, DEFAULT_MAX_FAVOR,
};
pub use invite::{process_invite, switch_invite_accept};
pub use item::{check_use_item, grant_ap, use_item, GrantedItem, UseItemOutcome, UseItemRequest};
pub use labor::{buy_labor, BuyLaborOutcome, BuyLaborReject};
pub use manufacture::{
    accelerate_solution, accelerate_solution_with, accrue_manufacture, accrue_manufacture_with,
    change_manufacture_solution, load_manufact_formulas, manufact_capacity,
    manufact_input_capacity, manufact_reduce_time_unit, settle_manufacture,
    AccelerateSolutionOutcome, ChangeSolutionOutcome, ManufactCost, ManufactFormula,
    ManufactureAccrual, SettleOutcome, DEFAULT_MANUFACT_REDUCE_TIME_UNIT, MANUFACT_INPUT_CAPACITY,
};
pub use mainline_clue::{
    claim_mainline_clue_rewards, mark_mainline_clue_read, unlocked_clue_count,
};
pub use medal::{normalize_custom_layout, reward_medal, set_custom_data, MedalRewardOutcome};
pub use medal_progress::{
    apply_battle_counters, apply_battle_medal_vals, apply_battle_medals, record_battle_stats,
    record_checkin, refresh_medals, BattleMedalOutcome, BattleMedalStats, MedalRefresh,
};
pub use meeting_board::{
    confirm_message_board_reward, default_message_leave, empty_board, get_info_share_reward,
    get_message_board_content, load_meeting_board_constants, meeting_credit_per_visit,
    others_message_board_content, start_info_share, visit_building, BoardContent,
    BoardRewardOutcome, InfoShareOutcome, MeetingBoardConstants, VisitOutcome,
    DEFAULT_CREDIT_GUARANTEED, DEFAULT_CREDIT_INITIATIVE_LIMIT, DEFAULT_CREDIT_PASSIVE_LIMIT,
    DEFAULT_VISITOR_BONUS, DEFAULT_VISITOR_BONUS_LIMIT,
};
pub use mission::{
    add_progress as mission_add_progress, auto_confirm_missions, confirm_mission,
    confirm_mission_group, confirm_mission_list, confirm_multi_group_missions, daily_reward_group,
    exchange_mission_rewards, load_group, load_mission, load_period_reward,
    on_accelerate_order as mission_on_accelerate_order,
    on_battle_finish as mission_on_battle_finish, on_boost_potential as mission_on_boost_potential,
    on_change_squad_name as mission_on_change_squad_name,
    on_char_upgrade as mission_on_char_upgrade,
    on_complete_break_reward as mission_on_complete_break_reward, on_cost_ap as mission_on_cost_ap,
    on_delivery_order as mission_on_delivery_order, on_diy_comfort as mission_on_diy_comfort,
    on_edit_business_card as mission_on_edit_business_card,
    on_evolve_char as mission_on_evolve_char, on_gain_intimacy as mission_on_gain_intimacy,
    on_gain_team_char as mission_on_gain_team_char,
    on_manufacture_settle as mission_on_manufacture_settle,
    on_receive_social_point as mission_on_receive_social_point,
    on_recover_char_base_ap as mission_on_recover_char_base_ap,
    on_recruit_start as mission_on_recruit_start, on_send_clue as mission_on_send_clue,
    on_set_assist_char_list as mission_on_set_assist_char_list,
    on_set_building_assist as mission_on_set_building_assist,
    on_shop_purchase as mission_on_shop_purchase, on_squad_formation as mission_on_squad_formation,
    on_stage_cleared as mission_on_stage_cleared,
    on_start_info_share as mission_on_start_info_share,
    on_upgrade_skill as mission_on_upgrade_skill,
    on_upgrade_specialization as mission_on_upgrade_specialization,
    on_visit_building as mission_on_visit_building,
    on_workshop_ex_bonus as mission_on_workshop_ex_bonus,
    on_workshop_synthesis as mission_on_workshop_synthesis, refresh_missions, sync_sub_missions,
    weekly_reward_group, BattleMissionCtx as BattleMissionContext, GroupDef, MissionDef,
    MissionOutcome, PeriodRewardDef,
};
pub use mood::{
    active_buffs, apply_dorm_mood_exchange, apply_room_ap_cost_projection, buff_group_key,
    classify_dorm_scope, headcount_relief, normalize_room_type, parse_control_dorm_points,
    parse_mood_cost_points, parse_mood_eliminate, parse_room_wide_relief_points, parse_vup_values,
    points_to_scale, recompute_char_scales, recompute_char_scales_at, recompute_control_projection,
    split_dorm_buffs, sum_by_group_max, work_consumes, ActiveBuff, ControlProjection,
    DormBuffEntry, DormBuffSplit, DormScope, MoodOutcome, DORM_BASE_POINTS,
    DORM_PER_COMFORT_POINTS, DORM_PER_LEVEL_POINTS, MAX_AP, WORK_BASE_SCALE,
};
pub use open_server::{
    chain_login_final_rewards, chain_login_reward, open_server_checkin_reward, CHAIN_FINAL_INDEX,
    CHAIN_LOGIN_CONTAINER, CHECKIN_CONTAINER, DATA_MAP_FIELD, OPEN_SERVER_ROOT_CLASS,
    OPEN_SERVER_TABLE, SCHEDULE_FIELD,
};
pub use pay::{
    confirm_order as pay_confirm_order, create_order as pay_create_order, gen_order_id,
    items_json as pay_items_json, load_orders as pay_load_orders,
    replay_confirm as pay_replay_confirm, save_orders as pay_save_orders,
    unconfirmed_order_ids as pay_unconfirmed_order_ids, PayConfirmOutcome, PayCreateOutcome,
    PayOrder, PayProduct, PayTables,
};
pub use performance_story::{performance_story_ids, start_story};
pub use preset::{change_preset_name, edit_lock_queue, LockQueueOutcome, PresetNameOutcome};
pub use quest::{
    change_squad_name, char_profession, cow_level_reward, finish_story_stage, mainline_cache,
    mainline_record_rewards, parse_slots, squad_formation, stage_known, unlock_hide_stage,
    FinishStoryOutcome, SquadSlot, PROFESSION_ENUM as QUEST_PROFESSION_ENUM,
};
pub use recal_rune::{
    battle_finish as recal_rune_battle_finish,
    battle_finish_replay as recal_rune_battle_finish_replay,
    battle_start as recal_rune_battle_start, battle_start_replay as recal_rune_battle_start_replay,
    gain_season_reward as recal_rune_gain_season_reward,
    gain_season_reward_replay as recal_rune_gain_season_reward_replay, RecalBattleFinish,
    RecalRuneTables, RecalSeasonReward,
};
pub use recruit::{
    boost_normal_gacha, buy_recruit_slot, cancel_normal_gacha, finish_normal_gacha, normal_gacha,
    sync_normal_gacha, FinishOutcome, FinishRecord, RefreshOutcome,
};
pub use reset::{next_daily_boundary, GAME_RESET_UTC_OFFSET_SECONDS};
pub use reslock::{
    apply_reslock, assert_reslockable, lock_consumable, lock_inventory, unlock_consumable,
    unlock_inventory, ReslockKind,
};
pub use resource_points::{
    apply_resource_point_projection, apply_transformations, resource_point_produce,
    resource_pool_from_active, resource_pool_from_state, stationed_chars, write_from_active,
    ResourcePointCtx, StationedChar,
};
pub use retro::{
    retro_pass_reward, retro_trail_reward, retro_unlock_cost, unlock_retro_block,
    RetroUnlockOutcome,
};
pub use room::{
    add_preset_queue, assign_char, batch_change_work_char, batch_rest_char, delete_preset_queue,
    edit_preset_queue, room_capacity, use_one_preset_queue, AssignOutcome, AssignReject,
    BatchOutcome, PresetQueueOutcome, RestOutcome, UsePresetOutcome, FULL_AP,
};
pub use room_speed::apply_room_speed_projection;
pub use settings::{
    change_bgm, char_inst_exists, music_known, set_building_assist, AssistReject, ChangeBgmOutcome,
    ChangeBgmReject, SetAssistOutcome,
};
pub use social_ops::{
    receive_social_point, set_assist_char_list, set_card_show_medal, AssistOutcome, MedalOutcome,
    SocialPointOutcome,
};
pub use social_profile::social_profile;
pub use six_star::{
    accrue_six_star_point, confirm_six_star_reward, edit_stage_six_star_tag,
};
pub use sp_char::{
    addon_story_unlock, get_sp_char_mission_reward, SpCharMissionOutcome,
};
pub use specialization::{
    complete_upgrade_specialization, spec_cond, upgrade_specialization, SpecCompleteOutcome,
    SpecCond, SpecCostItem, SpecReject, SpecUpgradeOutcome, UpgradeRequest,
};
pub use story_review::{
    finish_story, group_key_of, mark_story_acce_known, read_story, reward_group, trail_reward,
    unlock_story_by_coin, STORY_REVIEW_COIN,
};
pub use sync_refresh::{refresh_sync, SyncRefresh};
pub use template_trap::{set_trap_squad, TrapSquadOutcome};
pub use tower::{
    battle_finish, battle_finish_replay, battle_start, choose_sub_god_card, create_game, init_card,
    init_game, init_god_card, layer_reward, login_time_of, recruit,
    refresh_period as tower_refresh_period, season_mission_award, settle_game, sweep_game,
    tower_seed, BattleFinishOutcome, SweepReward, TallyDrop, TowerSettleOutcome, TowerSlot,
    TowerSweepOutcome, TrapInfo,
};
pub use training_ground::{
    battle_finish as training_ground_battle_finish,
    battle_finish_replay as training_ground_battle_finish_replay,
    battle_start as training_ground_battle_start,
    battle_start_replay as training_ground_battle_start_replay, decrypt_is_cheat,
    TrainingCampStage, TrainingGroundFinish, TrainingGroundStart, TrainingGroundTables,
    CLEARED_STATE as TRAINING_GROUND_CLEARED_STATE, PARTITION as TRAINING_GROUND_PARTITION,
    PENDING_BATTLE as TRAINING_GROUND_PENDING_BATTLE,
};
pub use vec_break::{
    change_buff as vec_break_change_buff, change_buff_replay as vec_break_change_buff_replay,
    current_season as vec_break_current_season, defend_finish as vec_break_defend_finish,
    defend_finish_replay as vec_break_defend_finish_replay, defend_start as vec_break_defend_start,
    offense_context as vec_break_offense_context, offense_milestone as vec_break_offense_milestone,
    offense_milestone_replay as vec_break_offense_milestone_replay,
    offense_start as vec_break_offense_start, season_record, set_defend as vec_break_set_defend,
    set_defend_replay as vec_break_set_defend_replay,
    start_marker_replay as vec_break_start_marker_replay,
    DefendFinishOutcome as VecBreakDefendFinish, OffenseContext as VecBreakOffenseContext,
    OffenseMilestone as VecBreakOffenseMilestone, VecBreakStart,
};

pub use credit_shop::{
    refresh_daily as credit_shop_refresh_daily, social_good_list as credit_shop_social_good_list,
    CreditRows, FILE_ROWS as CREDIT_SHOP_ROWS_FILE,
};
pub use limited_shop::{
    find_good as limited_shop_find_good, limit_list as limited_shop_limit_list,
    list_body as limited_shop_list_body, view as limited_shop_view, LimitedShopView,
};
pub use shop::{refresh_gp_shop, refresh_ls_shop, ShopListKind, ShopTables};
pub use shop_buy::{
    buy_cash_good, buy_furni_good, buy_furni_group, buy_gacha_skin_good, buy_gp_good,
    buy_gp_good_with_ticket, buy_skin_good, buy_store_good, decompose_potential_item,
    refresh_monthly_shop, use_voucher_skin, BuyOutcome,
};
pub use template_shop::{
    BuyOutcome as TemplateShopBuyOutcome, GoodListOutcome as TemplateShopGoodListOutcome,
    TemplateShopTables,
};
pub use trading::{
    accelerate_order, accrue_trading, accrue_trading_with_package, change_sale_solution,
    change_strategy, delete_order, delivery_batch, delivery_order, load_trading_constants,
    refresh_trading_timeline,
    settle_sale, AccelerateOutcome, Bundle, DeleteOrderOutcome, DeliveryOutcome,
    SaleSolutionOutcome, SettleSaleOutcome, StrategyOutcome, TradingAccrual, TradingConstants,
    BUILDING_TABLE as TRADING_BUILDING_TABLE, DEFAULT_GOLD_RATE, DEFAULT_ORDER_LIMITS,
    DEFAULT_REDUCE_TIME_UNIT, DEFAULT_STRATEGY_UNLOCK_LEVEL,
};
pub use user_profile::{
    avatar_known, bind_nick_name, buy_ap, change_avatar, change_resume, change_secretary,
    evaluate_nick_name, exchange_diamond_shard, parse_use_item_commands, use_items,
    use_rename_card, BuyApOutcome, DiamondShardOutcome, RenameOutcome, UseItemCommand,
    UseItemsOutcome, DIAMOND_SHARD_INSUFFICIENT_MSG, NICKNAME_ACCEPTED,
};
pub use workshop::{apply_workshop_projection, neutral_workshop_buff, workshop_buff_for};
pub use workshop_synth::{
    apply_workshop_synthesis, effective_ap_cost, effective_ap_cost_with, effective_gold_cost,
    extra_outcome_multiplier, forced_drop_from_buffs, forced_drop_item, formula_unlocked,
    load_char_names, load_item_catalog, load_workshop_bonus, load_workshop_formulas,
    plan_workshop_synthesis, synthesis_seed, workshop_prob_context, workshop_synthesis,
    ws_bonus_threshold, CharNameIndex, ExtraOutcomeItem, ForcedDrop, FormulaCost, ItemCatalog,
    ItemInfo, SeededRng, SynthesisOutcome, SynthesisPlan, UnlockRoom, UnlockStage, WorkshopFormula,
    WorkshopProbContext, WorkshopRng,
};

/// 规则错误：映射到旧实现的三层错误响应（GameError → 400 + code，内部错误 → 500）。
#[derive(Debug, Clone)]
pub enum RuleError {
    /// 客户端可纠正的错误（物品不足、参数非法等）→ HTTP 400 + BAD_REQUEST
    BadRequest(String),
    /// 服务端内部错误（数据损坏等）→ HTTP 500 + INTERNAL_ERROR
    Internal(String),
}

impl RuleError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    pub fn status(&self) -> u16 {
        match self {
            Self::BadRequest(_) => 400,
            Self::Internal(_) => 500,
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            Self::BadRequest(_) => "BAD_REQUEST",
            Self::Internal(_) => "INTERNAL_ERROR",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::BadRequest(msg) | Self::Internal(msg) => msg,
        }
    }
}

impl std::fmt::Display for RuleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for RuleError {}

impl From<anyhow::Error> for RuleError {
    fn from(err: anyhow::Error) -> Self {
        Self::Internal(err.to_string())
    }
}
