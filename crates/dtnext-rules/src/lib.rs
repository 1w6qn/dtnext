//! 业务规则（纯函数 + 显式状态读写，不做 IO）。
//!
//! 调用方传入内容包、配置、玩家状态和业务时间。

pub use dtnext_rules_core::{
    character::{
        assist_char_profession, char_profession, load_max_favor, CharCostItem, DEFAULT_MAX_FAVOR,
        PROFESSION_ENUM as QUEST_PROFESSION_ENUM,
    },
    ext::{self, ext_get, ext_object_keys, ext_remove, ext_set, EXT},
    random::{RandomSource as WorkshopRng, SeededRng},
    report::{decrypt_is_cheat, login_time_of},
    reward::{merge_item, merge_items, GrantedItem, RewardBundle},
    reset::{self, next_daily_boundary, GAME_RESET_UTC_OFFSET_SECONDS},
    squad::{parse_slots, parse_squad_slot, SquadSlot},
    ConfigBlobs, RuleError,
};
use dtnext_rules_core::{calendar, random};

/// 分片向规则借出的候选玩家。状态访问限于规则 crate，提交由分片负责。
pub struct PlayerEdit<'a> {
    state: &'a mut dtnext_state::PlayerState,
}

impl<'a> PlayerEdit<'a> {
    pub fn new(state: &'a mut dtnext_state::PlayerState) -> Self {
        Self { state }
    }
}

mod extension_migration;
pub use extension_migration::migrate_extensions;
pub mod rlv2;
pub mod save_repair;
pub mod mail;
pub mod social;
pub mod social_events;
mod version_test_save;
pub mod earned_progress;
pub mod sync_refresh;
pub use sync_refresh::{refresh_sync, SyncRefresh};
pub mod system_push;
pub mod push_refresh;

mod activities;
pub use activities::{
    attendance::{activity_checkin, backflow, open_server},
    events::{act3d0, act5d0, act9d0, act11d0, act12d6, act13d5, act42d0, act_dp, mainline_clue, mainss},
    shared::template_trap,
    side_story::{
        act12side, act13side, act17side, act19side, act20side, act21side, act24side,
        act25side, act27side, act29side, act32side, act35side, act36side, act38side,
        act42side, act44side, act45side, act46side, act54side, act55side,
    },
    standalone::{april_fool, arcade, arkodc, default_activity, halfidle},
};
pub use open_server::{
    chain_login_final_rewards, chain_login_reward, open_server_checkin_reward, CHAIN_FINAL_INDEX,
    CHAIN_LOGIN_CONTAINER, CHECKIN_CONTAINER, DATA_MAP_FIELD, OPEN_SERVER_ROOT_CLASS,
    OPEN_SERVER_TABLE, SCHEDULE_FIELD,
};
pub use template_trap::{set_trap_squad, TrapSquadOutcome};

mod game_modes;
pub use game_modes::{
    boss_rush, crisis, recal_rune, rune, sandbox_v2,
    sandbox_v3, tower, training_ground,
};
pub use crisis::{
    CrisisBattleStart, CrisisEmptyOutcome, CrisisTables, CrisisV1Finish, CrisisV1Info,
};
pub use recal_rune::{
    battle_finish as recal_rune_battle_finish,
    battle_start as recal_rune_battle_start,
    gain_season_reward as recal_rune_gain_season_reward,
    RecalBattleFinish,
    RecalRuneTables, RecalSeasonReward,
};
pub use tower::{
    battle_finish, battle_start, choose_sub_god_card, create_game, init_card,
    init_game, init_god_card, layer_reward, recruit,
    refresh_period as tower_refresh_period, season_mission_award, settle_game, sweep_game,
    tower_seed, BattleFinishOutcome, SweepReward, TallyDrop, TowerSettleOutcome, TowerSlot,
    TowerSweepOutcome, TrapInfo,
};
pub use training_ground::{
    battle_finish as training_ground_battle_finish,
    battle_finish_replay as training_ground_battle_finish_replay,
    battle_start as training_ground_battle_start,
    battle_start_replay as training_ground_battle_start_replay,
    TrainingCampStage, TrainingGroundFinish, TrainingGroundStart, TrainingGroundTables,
    CLEARED_STATE as TRAINING_GROUND_CLEARED_STATE, PARTITION as TRAINING_GROUND_PARTITION,
    PENDING_BATTLE as TRAINING_GROUND_PENDING_BATTLE,
};

mod account_events;
mod medal_events;
mod onboarding_phase;
pub mod journey_receipts;
mod rewards;
mod shop_goods;
pub use shop_goods::ShopPreview;

pub mod interlock;
mod multiplayer;
pub use multiplayer::{
    arkhub, autochess, autochess_verify1, enemy_duel, football,
    invite, multiplay, multiplay_v3, multiplay_verify2,
    team_quest, vec_break,
};
pub use invite::switch_invite_accept;

mod account;
pub use account::{
    birthday, building_events, business_card, char_grant, char_growth, char_ops,
    char_rotation, checkin, equip, home, onboarding, settings,
    share, social_credit, social_ops, social_profile,
    social_sort, user_profile,
};
pub use business_card::{edit_name_card, NameCardKind};
pub use char_grant::{grant_char, seed_history_roster, CharGetOutcome, CharPotent};
pub use version_test_save::{
    save_template, save_template_with_shop, save_template_with_shop_tables, SaveTemplate,
};
pub use char_growth::{
    evolve_char, evolve_char_use_item, upgrade_char, upgrade_char_level_max_use_item,
    upgrade_specialized_skill_use_item, GrowthOutcome,
};
pub use char_ops::{
    batch_set_char_voice_lan, boost_potential, change_char_skin, change_char_template,
    change_mark_star, change_skin_sp_state, set_char_voice_lan, set_default_skill, upgrade_skill,
    validate_char_instances, CharOutcome,
};
pub use char_rotation::{
    create_preset, delete_preset, set_current, set_preset_random, update_preset, DEFAULT_BACKGROUND,
    DEFAULT_PRESET_NAME, DEFAULT_PROFILE, DEFAULT_PROFILE_INST, DEFAULT_THEME,
};
pub use checkin::{check_in, long_term_check_in_reward, team_collection_reward, CheckInOutcome};
pub use equip::{set_equipment, unlock_equipment, upgrade_equipment, EquipOutcome};
pub use home::{
    background_known, char_known, npc_audio_change_lan, set_background, set_home_theme,
    set_low_power, theme_known, NpcAudioOutcome, VOICE_LANGS,
};
pub use settings::{
    change_bgm, char_inst_exists, music_known, set_building_assist, AssistReject, ChangeBgmOutcome,
    ChangeBgmReject, SetAssistOutcome,
};
pub use social_ops::{
    initialize_friend_assist_slots, receive_social_point, set_assist_char_list, set_card_show_medal, AssistOutcome, MedalOutcome,
    set_card_show_medals, MedalBoardChoice, SocialPointOutcome,
};
pub use social_profile::social_profile;
pub use user_profile::{
    avatar_known, bind_nick_name, buy_ap, change_avatar, change_resume, change_secretary,
    evaluate_nick_name, exchange_diamond_shard, use_rename_card, BuyApOutcome, DiamondShardOutcome,
    RenameOutcome, DIAMOND_SHARD_INSUFFICIENT_MSG, NICKNAME_ACCEPTED,
};

mod base;
pub use base::inspection as base_inspection;
pub use base::{
    accrue, building_push, building_report, building_skills, building_timeline, clue, construction,
    diy, formula_unlock, furniture, housing, intimacy,
    labor, manufacture, meeting_board, mood, preset,
    recycle, resource_points, room, room_speed, specialization,
    trading, workshop, workshop_synth,
};
pub use accrue::{
    accrue_char_ap, accrue_training, accrue_warmup, load_building_constants,
    BuildingConstants, TrainingAccrual, DEFAULT_BASIC_FAVOR_PER_DAY,
    DEFAULT_LABOR_RECOVER_TIME, MAX_CHAR_AP,
};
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
pub use diy::{
    change_diy_solution, save_diy_preset_solution, upgrade_diy_level, ChangeDiyOutcome,
    DiyLevelOutcome, SavePresetOutcome,
};
pub use furniture::{
    decompose_furniture, load_furniture_index, DecomposeReject, DecompositionOutcome,
    FurnitureIndex, FurnitureInfo,
};
pub use housing::{
    set_private_dorm_owner, DormReject,
    SetDormOwnerOutcome,
};
pub use intimacy::{
    add_favor, confirm_private_dorm_intimacy, gain_all_intimacy, gain_assist_intimacy,
    gain_intimacy, intimacy_gain, AllIntimacyOutcome, AssistIntimacyOutcome,
    IntimacyOutcome, PrivateDormIntimacyOutcome,
};
pub use labor::{BuyLaborOutcome, BuyLaborReject};
pub use manufacture::{
    accelerate_solution, accelerate_solution_with, accrue_manufacture, accrue_manufacture_with,
    change_manufacture_solution, load_manufact_formulas, manufact_capacity,
    manufact_input_capacity, manufact_reduce_time_unit, settle_manufacture,
    AccelerateSolutionOutcome, ChangeSolutionOutcome, ManufactCost, ManufactFormula,
    ManufactureAccrual, SettleOutcome, DEFAULT_MANUFACT_REDUCE_TIME_UNIT, MANUFACT_INPUT_CAPACITY,
};
pub use meeting_board::{
    confirm_message_board_reward, default_message_leave, empty_board, get_info_share_reward,
    get_message_board_content, load_meeting_board_constants, meeting_credit_per_visit,
    others_message_board_content, start_info_share, visit_building, BoardContent,
    BoardRewardOutcome, InfoShareOutcome, MeetingBoardConstants, VisitOutcome,
    DEFAULT_CREDIT_GUARANTEED, DEFAULT_CREDIT_INITIATIVE_LIMIT, DEFAULT_CREDIT_PASSIVE_LIMIT,
    DEFAULT_VISITOR_BONUS, DEFAULT_VISITOR_BONUS_LIMIT,
};
pub use mood::{
    active_buffs, apply_dorm_mood_exchange, apply_room_ap_cost_projection, buff_group_key,
    classify_dorm_scope, headcount_relief, normalize_room_type, parse_control_dorm_points,
    parse_mood_cost_points, parse_mood_eliminate, parse_room_wide_relief_points, parse_vup_values,
    points_to_scale, recompute_char_scales_at, recompute_control_projection,
    split_dorm_buffs, sum_by_group_max, work_consumes, ActiveBuff, ControlProjection,
    DormBuffEntry, DormBuffSplit, DormScope, MoodOutcome, DORM_BASE_POINTS,
    DORM_PER_COMFORT_POINTS, DORM_PER_LEVEL_POINTS, MAX_AP, WORK_BASE_SCALE,
};
pub use preset::{change_preset_name, edit_lock_queue, LockQueueOutcome, PresetNameOutcome};
pub use resource_points::{
    apply_resource_point_projection, apply_transformations, resource_point_produce,
    resource_pool_from_active, resource_pool_from_state, write_from_active,
    ResourcePointCtx,
};
pub use room::{
    add_preset_queue, assign_char, batch_change_work_char, batch_rest_char, delete_preset_queue,
    edit_preset_queue, room_capacity, use_one_preset_queue, AssignOutcome, AssignReject,
    BatchOutcome, PresetQueueOutcome, RestOutcome, UsePresetOutcome, FULL_AP,
};
pub use room_speed::apply_room_speed_projection;
pub use specialization::{
    complete_upgrade_specialization, spec_cond, upgrade_specialization, SpecCompleteOutcome,
    SpecCond, SpecReject, SpecUpgradeOutcome, UpgradeRequest,
};
pub use trading::{
    accelerate_order, accrue_trading_with_package, change_sale_solution,
    change_strategy, delete_order, delivery_batch, delivery_order, load_trading_constants,
    refresh_trading_timeline,
    settle_sale, AccelerateOutcome, Bundle, DeleteOrderOutcome, DeliveryOutcome,
    SaleSolutionOutcome, StrategyOutcome, TradingAccrual, TradingConstants,
    BUILDING_TABLE as TRADING_BUILDING_TABLE, DEFAULT_GOLD_RATE, DEFAULT_ORDER_LIMITS,
    DEFAULT_REDUCE_TIME_UNIT, DEFAULT_STRATEGY_UNLOCK_LEVEL,
};
pub use workshop::{apply_workshop_projection, neutral_workshop_buff, workshop_buff_for};
pub use workshop_synth::{
    apply_workshop_synthesis, effective_ap_cost, effective_ap_cost_with, effective_gold_cost,
    extra_outcome_multiplier, forced_drop_from_buffs, forced_drop_item, formula_unlocked,
    load_char_names, load_item_catalog, load_workshop_bonus, load_workshop_formulas,
    plan_workshop_synthesis, synthesis_seed, workshop_prob_context, workshop_synthesis,
    ws_bonus_threshold, CharNameIndex, ExtraOutcomeItem, ForcedDrop, FormulaCost, ItemCatalog,
    ItemInfo, SynthesisOutcome, SynthesisPlan, UnlockRoom, UnlockStage, WorkshopFormula,
    WorkshopProbContext,
};

mod combat;
pub use combat::{
    battle, campaign, fifth_anniv, quest, six_star,
};
pub use battle::{
    battle_finish_with_stats as standard_battle_finish_with_stats,
    battle_finish as standard_battle_finish,
    battle_start as standard_battle_start,
    load_battle_replay as quest_get_battle_replay,
    paradox_meta, replay_stage_for_battle as quest_replay_stage_for_battle,
    resolve_stage as resolve_battle_stage, save_battle_replay as quest_save_battle_replay,
    BattleStartOptions,
    MiniBattleStart, ParadoxMeta,
    StandardBattleFinishOutcome, StandardBattleStage, StandardBattleStartOutcome,
    StartWrites as StandardBattleStartWrites,
};
pub use campaign::{
    battle_sweep, break_reward, ex_mission_reward, settle_earned_ex_missions, BreakRewardOutcome, SweepOutcome,
};
pub use mainline_clue::{
    claim_mainline_clue_rewards, mark_mainline_clue_read, unlocked_clue_count,
};
pub use quest::{
    change_squad_name, cow_level_reward, finish_story_stage, mainline_cache,
    mainline_record_rewards, squad_formation, stage_known, unlock_hide_stage,
    FinishStoryOutcome,
};
pub use six_star::{
    accrue_six_star_point, confirm_six_star_reward, edit_stage_six_star_tag,
};

mod economy;
pub use economy::{
    credit_shop, depot, gacha, grant, item,
    limited_shop, pay, recruit, reslock, shop,
    shop_buy, template_shop,
};
pub use depot::{
    apply_char_voucher, apply_material_voucher, char_info_json, detail_json, full_potential_count,
    material_info_json, material_pool, plan_char_voucher,
    use_full_potential, use_option_voucher, voucher_gacha, voucher_info, voucher_seed, VoucherInfo,
    VoucherItem, VoucherRng, VoucherTable,
};
pub use gacha::{
    choose_pool_up, pool_detail, pool_rule_type, rule_container, GachaTables, PoolInfo, GACHA_TABLE,
};
pub use grant::{grant_reward, grant_rewards};
pub use dtnext_rules_core::item::{ap_regeneration_summary, refresh_ap_clock};
pub use item::repair_legacy_empty_instances;
pub use item::{check_use_item, grant_ap, use_item, use_items, UseItemOutcome, UseItemRequest};
pub use pay::{
    confirm_order as pay_confirm_order, create_order as pay_create_order, gen_order_id,
    items_json as pay_items_json,
    unconfirmed_order_ids as pay_unconfirmed_order_ids, PayConfirmOutcome,
    PayOrder, PayProduct, PayTables,
};
pub use recruit::{
    boost_normal_gacha, buy_recruit_slot, cancel_normal_gacha, finish_normal_gacha, normal_gacha,
    sync_normal_gacha, FinishOutcome, FinishRecord, RefreshOutcome,
};
pub use reslock::{
    apply_reslock, assert_reslockable, lock_consumable, lock_inventory, unlock_consumable,
    unlock_inventory, ReslockKind,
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
    decompose_potential_item, purchase_shop_good, refresh_monthly_shop, use_voucher_skin,
    BuyOutcome, ShopInputs, ShopPurchase,
};
pub use template_shop::{
    purchase_template_shop_good, BuyOutcome as TemplateShopBuyOutcome,
    GoodListOutcome as TemplateShopGoodListOutcome, TemplateShopPurchase, TemplateShopTables,
};

mod progression;
pub(crate) use progression::mission_progress;
pub use progression::{
    cg_gallery, equipment_mission, gallery, mainline_bp, medal,
    medal_progress, mission, performance_story, retro, retro_pass,
    retro_refresh, sp_char, special_operator, story_collection, story_review,
};
pub use cg_gallery::{add_cg_collection, cg_collection, remove_cg_collection};
pub use equipment_mission::{
    record_battle_progress as record_equip_mission_progress,
    EquipBattleInput, EquipMissionAdvance,
};
pub use medal::{normalize_custom_layout, reward_medal, set_custom_data, MedalRewardOutcome};
pub use medal_progress::{
    record_battle_stats,
    record_checkin, refresh_medals, BattleMedalOutcome, BattleMedalStats, MedalRefresh,
};
pub use mission::{
    auto_confirm_missions, confirm_mission,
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
pub use performance_story::{performance_story_ids, start_story};
pub use retro::{
    claim_earned_retro_trails, retro_pass_reward, retro_trail_reward, retro_unlock_cost, unlock_retro_block,
    RestoreRewardOutcome, RetroUnlockOutcome,
};
pub use sp_char::{
    addon_story_unlock, get_sp_char_mission_reward, SpCharMissionOutcome,
};
pub use story_review::{
    finish_story, group_key_of, mark_story_acce_known, read_story, reward_group, trail_reward,
    unlock_story_by_coin, STORY_REVIEW_COIN,
};
