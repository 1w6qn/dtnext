//! 操作号仅标识提交来源，WAL 统一记录实际分区变更。
//! 已退役的 3、88、126、134..=145、170、178、280、388、391 保留，不再分配。

use dtnext_state::{ChangedPartitions, PlayerState};

pub(super) fn changed_partitions(
    current: &mut PlayerState,
    staged: &mut PlayerState,
) -> Result<ChangedPartitions, crate::ShardError> {
    staged
        .changed_partitions(current, crate::partition_wal::PARTITION_DEPTH)
        .map_err(crate::anyhow_to_shard)
}

// 同域普通写入共用提交策略，except 保留需要专用分片流程的动作。
#[macro_export]
macro_rules! ordinary_update_domains {
    ($emit:ident) => {
        $emit! {
            act3d0: OP_ACT3D0 = 320, "火蓝之心内容包不可用" except [get_gacha_info];
            act5d0: OP_ACT5D0 = 344, "活动内容包不可用";
            act9d0: OP_ACT9D0 = 351, "活动内容包不可用";
            act12d6: OP_ACT12D6 = 376, "灰蕈迷境内容包不可用";
            act42d0: OP_ACT42D0 = 348, "纷争演绎内容包不可用" except [battle_start, battle_finish, challenge_start, challenge_finish];
            act12side: OP_ACT12SIDE = 321, "多索雷斯假日内容包不可用";
            act13side: OP_ACT13SIDE = 324, "长夜临光内容包不可用";
            act17side: OP_ACT17SIDE = 325, "愚人号内容包不可用";
            act20side: OP_ACT20SIDE = 326, "理想城内容包不可用" except [judge, pick];
            act21side: OP_ACT21SIDE = 327, "叙拉古人内容包不可用";
            act24side: OP_ACT24SIDE = 323, "狩猎活动内容包不可用" except [battle_start, battle_finish];
            act25side: OP_ACT25SIDE = 328, "孤星内容包不可用";
            act27side: OP_ACT27SIDE = 329, "火山旅梦内容包不可用";
            act29side: OP_ACT29SIDE = 316, "循心觅迹内容包不可用";
            act35side: OP_ACT35SIDE = 310, "宝石铭刻内容包不可用";
            act36side: OP_ACT36SIDE = 330, "泰拉饭内容包不可用";
            act38side: OP_ACT38SIDE = 313, "烟花筹委会内容包不可用";
            firework_workshop: OP_FIREWORK_WORKSHOP = OP_ACT38SIDE, "烟花装配工坊内容包不可用";
            act42side: OP_ACT42SIDE = 331, "制铳师之夜内容包不可用";
            act44side: OP_ACT44SIDE = 314, "相谈室·御影活动内容包不可用";
            act45side: OP_ACT45SIDE = 332, "无忧梦呓活动内容包不可用";
            act46side: OP_ACT46SIDE = 308, "研发部活动内容包不可用";
            act54side: OP_ACT54SIDE = 315, "今日答案内容包不可用";
            act55side: OP_ACT55SIDE = 312, "战时新闻委员会内容包不可用";
            arkodc: OP_ARKODC = 311, "旅行小记内容包不可用";
            fifth_anniv: OP_FIFTH_ANNIV = 354, "慈悲灯塔内容包不可用";
            story_collection_legacy: OP_STORY_COLLECTION = 336, "故事集内容包不可用";
            collection: OP_COLLECTION = 346, "活动内容包不可用";
            default_activity: OP_DEFAULT_ACTIVITY = 370, "活动内容包不可用";
            share: OP_CONFIRM_SHARE_MISSION = 373, "分享任务数据未加载";
            mainline_bp: OP_MAINLINE_BP = 338, "活动内容包不可用";
        }
    };
}

macro_rules! define_updates {
    ($($domain:ident: $op:ident = $number:tt, $missing:literal $(except [$($skip:ident),*])?;)+) => {
        $(pub const $op: u16 = $number;)+

        const ORDINARY_NAMES: &[(u16, &str)] = &[$(($op, stringify!($op))),+];

        pub mod update_policies {
            use crate::UpdatePolicy;
            $(pub const $op: UpdatePolicy = UpdatePolicy::ordinary(super::$op, $missing);)+
        }
    };
}

ordinary_update_domains!(define_updates);

macro_rules! operations {
    ($(pub const $op:ident: u16 = $number:literal;)+) => {
        $(pub const $op: u16 = $number;)+
        const OPERATION_NAMES: &[(u16, &str)] = &[$(($op, stringify!($op))),+];
    };
}

// 历史上有共用编号的入口，单看操作号不能消除歧义。
pub(super) fn operation_name(code: u16) -> String {
    OPERATION_NAMES.iter().chain(ORDINARY_NAMES)
        .filter_map(|&(number, name)| (number == code).then_some(name))
        .collect::<Vec<_>>().join(" / ")
}

operations! {
pub const OP_SYNC_DATA: u16 = 1;
pub const OP_USE_ITEM: u16 = 2;
pub const OP_SETTLE_MANUFACTURE: u16 = 4;
pub const OP_ASSIGN_CHAR: u16 = 5;
pub const OP_BATCH_CHANGE_WORK_CHAR: u16 = 6;

pub const OP_BATCH_REST_CHAR: u16 = 12;

pub const OP_USE_ONE_PRESET_QUEUE: u16 = 13;

pub const OP_CHANGE_BGM: u16 = 17;

pub const OP_SET_BUILDING_ASSIST: u16 = 18;
pub const OP_GET_ASSIST_REPORT: u16 = 389;
pub const OP_ADD_PRESET_QUEUE: u16 = 14;
pub const OP_DELETE_PRESET_QUEUE: u16 = 15;
pub const OP_EDIT_PRESET_QUEUE: u16 = 16;
pub const OP_CHANGE_MANUFACTURE_SOLUTION: u16 = 7;
pub const OP_BUILD_ROOM: u16 = 8;
pub const OP_UPGRADE_ROOM: u16 = 9;
pub const OP_COMPLETE_UPGRADE_ROOM: u16 = 10;
pub const OP_DEGRADE_ROOM: u16 = 11;
pub const OP_WORKSHOP_SYNTHESIS: u16 = 19;
pub const OP_BUY_LABOR: u16 = 20;

pub const OP_SET_PRIVATE_DORM_OWNER: u16 = 21;

pub const OP_CLEAR_CONSTRUCTION_SLOT: u16 = 379;
pub const OP_BACKFLOW: u16 = 380;
pub const OP_BUILDING_FAST_FORWARD: u16 = 381;
pub const OP_SET_CARD_SHOW_MEDALS: u16 = 382;
pub const OP_CHAR_ROTATION_SET_PRESET_RANDOM: u16 = 383;
pub const OP_OPERATOR_DEMOLISH_ROOM: u16 = 384;
pub const OP_OPERATOR_STRONGHOLD_SAVE: u16 = 385;
pub const OP_NEW_ROLE_SYNC: u16 = 386;
pub const OP_OPERATOR_EARNED_PROGRESS: u16 = 387;
pub const OP_OPERATOR_EDIT_SAVE: u16 = 390;
pub const OP_MAIL_DELIVERY: u16 = 394;
pub const OP_MAIL_CLAIM: u16 = 395;
pub const OP_PAY_ORDER: u16 = 396;
pub const OP_PAY_DELIVERY: u16 = 397;
pub const OP_OPERATOR_GOLD: u16 = 398;
pub const OP_OPERATOR_BACKUP: u16 = 399;
pub const OP_PAY_RECEIPT: u16 = 400;
pub const OP_MAIL_REMOVE: u16 = 401;
pub const OP_RESTORE_BACKUP: u16 = 402;
pub const OP_ARKHUB_EXCHANGE_APPLY: u16 = 392;

pub const OP_CHANGE_PRESET_NAME: u16 = 37;

pub const OP_SAVE_DIY_PRESET_SOLUTION: u16 = 38;

pub const OP_CHANGE_DIY_SOLUTION: u16 = 39;

pub const OP_EDIT_LOCK_QUEUE: u16 = 40;

pub const OP_ACCELERATE_SOLUTION: u16 = 41;

pub const OP_UPGRADE_SPECIALIZATION: u16 = 42;

pub const OP_COMPLETE_UPGRADE_SPECIALIZATION: u16 = 43;

pub const OP_SET_PUSH_FLAG: u16 = 44;

// 45 保留给已停用的早期拜访记账操作。

pub const OP_CHANGE_SECRETARY: u16 = 49;
pub const OP_CHANGE_AVATAR: u16 = 50;
pub const OP_CHANGE_RESUME: u16 = 51;
pub const OP_BIND_NICK_NAME: u16 = 52;
pub const OP_USE_RENAME_CARD: u16 = 53;
pub const OP_BUY_AP: u16 = 54;
pub const OP_EXCHANGE_DIAMOND_SHARD: u16 = 55;
pub const OP_USE_ITEMS: u16 = 56;

pub const OP_CONFIRM_MISSION: u16 = 57;
pub const OP_CONFIRM_MISSION_LIST: u16 = 58;
pub const OP_AUTO_CONFIRM_MISSIONS: u16 = 59;
pub const OP_CONFIRM_MISSION_GROUP: u16 = 60;
pub const OP_CONFIRM_MULTI_GROUP_MISSION_LIST: u16 = 61;
pub const OP_EXCHANGE_MISSION_REWARDS: u16 = 62;

pub const OP_SET_DEFAULT_SKILL: u16 = 63;
pub const OP_UPGRADE_SKILL: u16 = 64;
pub const OP_CHANGE_CHAR_SKIN: u16 = 65;
pub const OP_CHANGE_CHAR_TEMPLATE: u16 = 66;
pub const OP_CHANGE_SKIN_SP_STATE: u16 = 67;
pub const OP_BOOST_POTENTIAL: u16 = 68;
pub const OP_SET_CHAR_VOICE_LAN: u16 = 69;
pub const OP_BATCH_SET_CHAR_VOICE_LAN: u16 = 70;
pub const OP_CHANGE_MARK_STAR: u16 = 71;

pub const OP_UPGRADE_CHAR: u16 = 72;
pub const OP_EVOLVE_CHAR: u16 = 73;
pub const OP_EVOLVE_CHAR_USE_ITEM: u16 = 74;
pub const OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM: u16 = 75;
pub const OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM: u16 = 76;
pub const OP_SET_EQUIPMENT: u16 = 77;
pub const OP_UNLOCK_EQUIPMENT: u16 = 78;
pub const OP_UPGRADE_EQUIPMENT: u16 = 79;

pub const OP_SET_HOME_THEME: u16 = 80;
pub const OP_SET_BACKGROUND: u16 = 81;
pub const OP_SET_LOW_POWER: u16 = 82;
pub const OP_NPC_AUDIO_CHANGE_LAN: u16 = 83;
pub const OP_CHAR_ROTATION_SET_CURRENT: u16 = 84;
pub const OP_CHAR_ROTATION_CREATE_PRESET: u16 = 85;
pub const OP_CHAR_ROTATION_DELETE_PRESET: u16 = 86;
pub const OP_CHAR_ROTATION_UPDATE_PRESET: u16 = 87;
pub const OP_SETTLE_SALE: u16 = 23;

pub const OP_DELIVERY_ORDER: u16 = 24;

pub const OP_DELIVERY_BATCH_ORDER: u16 = 25;

pub const OP_ACCELERATE_ORDER: u16 = 26;

pub const OP_CLUE: u16 = 27;

pub const OP_GAIN_INTIMACY: u16 = 28;

pub const OP_GAIN_ALL_INTIMACY: u16 = 29;

pub const OP_GAIN_ASSIST_INTIMACY: u16 = 30;

pub const OP_CONFIRM_PRIVATE_DORM_INTIMACY: u16 = 31;

pub const OP_UPGRADE_DIY_LEVEL: u16 = 32;

pub const OP_CHANGE_STRATEGY: u16 = 33;

pub const OP_CHANGE_SALE_SOLUTION: u16 = 34;

pub const OP_DELETE_ORDER: u16 = 35;

pub const OP_WORKSHOP_DECOMPOSITION: u16 = 36;

pub const OP_SQUAD_FORMATION: u16 = 89;

pub const OP_CHANGE_SQUAD_NAME: u16 = 90;

pub const OP_UNLOCK_HIDE_STAGE: u16 = 91;

pub const OP_FINISH_STORY_STAGE: u16 = 92;

pub const OP_GET_MAINLINE_CACHE: u16 = 93;

pub const OP_GET_COW_LEVEL_REWARD: u16 = 94;

pub const OP_GET_MAINLINE_RECORD_REWARDS: u16 = 95;

pub const OP_RESLOCK: u16 = 96;

pub const OP_MEDAL_REWARD: u16 = 97;

pub const OP_MEDAL_SET_CUSTOM: u16 = 98;

pub const OP_EDIT_NAME_CARD: u16 = 99;

pub const OP_CHECK_IN: u16 = 100;

pub const OP_TEAM_COLLECTION_REWARD: u16 = 101;

pub const OP_STORY_REVIEW_MARK_ACCE_KNOWN: u16 = 102;

pub const OP_STORY_REVIEW_READ: u16 = 103;

pub const OP_STORY_REVIEW_UNLOCK_BY_COIN: u16 = 104;

pub const OP_STORY_REVIEW_REWARD_GROUP: u16 = 105;

pub const OP_STORY_REVIEW_TRAIL_REWARD: u16 = 106;

pub const OP_FINISH_STORY: u16 = 107;

pub const OP_SP_CHAR_MISSION_REWARD: u16 = 108;

pub const OP_ADDON_STORY_UNLOCK: u16 = 109;

pub const OP_RECRUIT_SYNC: u16 = 110;

pub const OP_RECRUIT_CANCEL: u16 = 111;

pub const OP_RECRUIT_BUY_SLOT: u16 = 112;

pub const OP_RECRUIT_NORMAL: u16 = 113;

pub const OP_RECRUIT_BOOST: u16 = 114;

pub const OP_RECRUIT_FINISH: u16 = 115;

pub const OP_RECRUIT_REFRESH_TAGS: u16 = 116;
pub const OP_RETRO_UNLOCK_BLOCK: u16 = 117;
pub const OP_RETRO_TRAIL_REWARD: u16 = 118;

pub const OP_CAMPAIGN_BREAK_REWARD: u16 = 119;

pub const OP_CAMPAIGN_EX_MISSION_REWARD: u16 = 120;

pub const OP_CAMPAIGN_BATTLE_SWEEP: u16 = 121;
pub const OP_INVITE_SWITCH_ACCEPT: u16 = 125;
pub const OP_TEMPLATE_TRAP_SET_SQUAD: u16 = 127;
pub const OP_PERFORMANCE_STORY_START: u16 = 128;
pub const OP_DEPOT_VOUCHER_GACHA: u16 = 129;
pub const OP_DEPOT_USE_CHAR_VOUCHER: u16 = 130;
pub const OP_DEPOT_USE_MATERIAL_VOUCHER: u16 = 131;
pub const OP_DEPOT_USE_FULL_POTENTIAL: u16 = 132;
pub const OP_DEPOT_USE_OPTION_VOUCHER: u16 = 133;

pub const OP_SHOP_BUY_LOW_GOOD: u16 = 146;
pub const OP_SHOP_BUY_HIGH_GOOD: u16 = 147;
pub const OP_SHOP_BUY_CLASSIC_GOOD: u16 = 148;
pub const OP_SHOP_BUY_EXTRA_GOOD: u16 = 149;
pub const OP_SHOP_BUY_LMTGS_GOOD: u16 = 150;
pub const OP_SHOP_BUY_EPGS_GOOD: u16 = 151;
pub const OP_SHOP_BUY_REP_GOOD: u16 = 152;
pub const OP_SHOP_BUY_SOCIAL_GOOD: u16 = 153;
pub const OP_SHOP_BUY_CASH_GOOD: u16 = 154;
pub const OP_SHOP_BUY_FURNI_GOOD: u16 = 155;
pub const OP_SHOP_BUY_FURNI_GROUP: u16 = 156;
pub const OP_SHOP_BUY_SKIN_GOOD: u16 = 157;
pub const OP_SHOP_BUY_GACHA_SKIN_GOOD: u16 = 158;
pub const OP_SHOP_BUY_GP_GOOD: u16 = 159;
pub const OP_SHOP_BUY_GP_GOOD_WITH_TICKET: u16 = 160;
pub const OP_SHOP_DECOMPOSE_POTENTIAL: u16 = 161;
pub const OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL: u16 = 162;
pub const OP_SHOP_USE_VOUCHER_SKIN: u16 = 163;
pub const OP_CRISIS_GET_INFO: u16 = 164;
pub const OP_CRISIS_BATTLE_START: u16 = 165;
pub const OP_CRISIS_BATTLE_FINISH: u16 = 166;
pub const OP_CRISIS_CHALLENGE_REWARD_TASK: u16 = 167;
pub const OP_CRISIS_CHALLENGE_REWARD_POINT: u16 = 168;
pub const OP_CRISIS_CHALLENGE_REWARD_ALL: u16 = 169;
pub const OP_CRISIS_BUY_GOODS: u16 = 171;
pub const OP_CRISIS_GET_ALL_ITEMS: u16 = 172;
pub const OP_CRISIS_UNLOCK_MAP_RANK: u16 = 173;
pub const OP_CRISIS_UNLOCK_RUNE: u16 = 174;
pub const OP_CRISIS_V2_GET_INFO: u16 = 175;
pub const OP_CRISIS_V2_BATTLE_START: u16 = 176;
pub const OP_CRISIS_V2_BATTLE_FINISH: u16 = 177;
pub const OP_CRISIS_V2_GET_GOOD_LIST: u16 = 179;
pub const OP_CRISIS_V2_BUY_GOOD: u16 = 180;
pub const OP_CRISIS_V2_CONFIRM_MISSIONS: u16 = 181;

pub const OP_GACHA_ADVANCED: u16 = 182;
pub const OP_GACHA_TEN_ADVANCED: u16 = 183;
pub const OP_GACHA_CHOOSE_POOL_UP: u16 = 184;
pub const OP_GACHA_FREE_CHAR: u16 = 185;

pub const OP_RECAL_RUNE_BATTLE_START: u16 = 186;
pub const OP_RECAL_RUNE_BATTLE_FINISH: u16 = 187;
pub const OP_RECAL_RUNE_SEASON_REWARD: u16 = 188;
pub const OP_TEMPLATE_SHOP_BUY: u16 = 190;
pub const OP_TRAINING_GROUND_BATTLE_START: u16 = 192;
pub const OP_TRAINING_GROUND_BATTLE_FINISH: u16 = 193;
pub const OP_CAMPAIGN_V2_BATTLE_START: u16 = 194;
pub const OP_CAMPAIGN_V2_BATTLE_FINISH: u16 = 195;
pub const OP_QUEST_BATTLE_START: u16 = 196;
pub const OP_QUEST_BATTLE_FINISH: u16 = 197;
pub const OP_QUEST_SAVE_REPLAY: u16 = 198;

pub const OP_CHAR_BUILD_ADDON_START: u16 = 208;
pub const OP_CHAR_BUILD_ADDON_FINISH: u16 = 209;

pub const OP_SHOP_REFRESH_MONTHLY: u16 = 212;

pub const OP_SHOP_REFRESH_GP: u16 = 213;

pub const OP_RLV2_SET_SEED: u16 = 393;
pub const OP_RLV2_CREATE_GAME: u16 = 214;
pub const OP_RLV2_CHOOSE_INITIAL_RELIC: u16 = 215;
pub const OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET: u16 = 216;
pub const OP_RLV2_GIVE_UP_GAME: u16 = 217;
pub const OP_RLV2_FINISH_EVENT: u16 = 218;
pub const OP_RLV2_CONFIRM_PREDICT: u16 = 219;
pub const OP_RLV2_MOVE_AND_BATTLE_START: u16 = 220;
pub const OP_RLV2_BATTLE_FINISH: u16 = 221;
pub const OP_RLV2_CHOOSE_BATTLE_REWARD: u16 = 222;
pub const OP_RLV2_FINISH_BATTLE_REWARD: u16 = 223;
pub const OP_RLV2_MOVE_TO: u16 = 224;
pub const OP_RLV2_SELECT_CHOICE: u16 = 225;
pub const OP_RLV2_ACTIVE_RECRUIT_TICKET: u16 = 226;
pub const OP_RLV2_RECRUIT_CHAR: u16 = 227;
pub const OP_RLV2_CLOSE_RECRUIT_TICKET: u16 = 228;
pub const OP_RLV2_DICE_CHOICE: u16 = 229;
pub const OP_RLV2_GAME_SETTLE: u16 = 230;

pub const OP_MISSION_PERIOD_REFRESH: u16 = 231;

pub const OP_RLV2_SHOP_ACTION: u16 = 251;
pub const OP_RLV2_REFRESH_SHOP: u16 = 252;
pub const OP_RLV2_BANK_PUT: u16 = 253;
pub const OP_RLV2_BANK_WITHDRAW: u16 = 254;
pub const OP_RLV2_CONFIRM_TRADER_RETURN: u16 = 255;
pub const OP_RLV2_SHOP_BATTLE_START: u16 = 256;
pub const OP_RLV2_READ_ENDING_CHANGE: u16 = 257;
pub const OP_RLV2_SET_PINNED: u16 = 258;
pub const OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL: u16 = 259;
pub const OP_RLV2_CONFIRM_ZONE_REWARD: u16 = 260;
pub const OP_RLV2_REROLL_NODE: u16 = 261;
pub const OP_SET_ASSIST_CHAR_LIST_V2: u16 = 262;
pub const OP_RECEIVE_SOCIAL_POINT_V2: u16 = 264;
pub const OP_RETRO_REFRESH: u16 = 266;
pub const OP_SOCIAL_COMMIT: u16 = 267;
pub const OP_RETRO_PASS_REWARD: u16 = 268;

pub const OP_GACHA_FRESH_ORIGIN: u16 = 269;

pub const OP_RUNE_ARCHIVE_COMMIT: u16 = 270;

pub const OP_GALLERY_COMMIT: u16 = 272;
pub const OP_APRIL_FOOL_COMMIT: u16 = 273;
pub const OP_LONG_TERM_CHECK_IN_REWARD: u16 = 274;
pub const OP_EDIT_SIX_STAR_TAG: u16 = 275;
pub const OP_CONFIRM_SIX_STAR_REWARD: u16 = 276;
pub const OP_CG_COLLECTION: u16 = 277;
pub const OP_MAINLINE_CLUE: u16 = 278;
pub const OP_PIN_SPECIAL_OPERATOR: u16 = 279;
pub const OP_UNLOCK_SPECIAL_OPERATOR_NODE: u16 = 303;
pub const OP_BUILDING_ELAPSED_RECYCLE: u16 = 281;
pub const OP_SETTLE_RECYCLE_ROOM: u16 = 282;
pub const OP_BOOST_RECYCLE_ROOM: u16 = 283;
pub const OP_RLV2_GET_TICKET_ASSIST_LIST: u16 = 284;
pub const OP_RLV2_RECRUIT_ASSIST_CHAR: u16 = 285;
pub const OP_RLV2_STASH_RECRUIT_TICKET: u16 = 286;
pub const OP_RLV2_USE_STASHED_TICKET: u16 = 287;
pub const OP_RLV2_SPECIAL_ZONE_LEAVE: u16 = 288;
pub const OP_RLV2_GRID_ZONE_MOVE_TO: u16 = 289;
pub const OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START: u16 = 290;
pub const OP_RLV2_GRID_ZONE_EMPTY_STEP: u16 = 291;
pub const OP_RLV2_GRID_ZONE_READ_STEP_ZERO: u16 = 292;
pub const OP_RLV2_SCRAP_CHANGE_VEHICLE: u16 = 293;
pub const OP_RLV2_SCRAP_DISCARD: u16 = 294;
pub const OP_RLV2_SCRAP_IDENTIFY: u16 = 295;
pub const OP_RLV2_SCRAP_SACRIFICE_CHOICE: u16 = 296;
pub const OP_RLV2_UNLOCK_BUFF: u16 = 297;
pub const OP_RLV2_EXPEDITION_CHOICE: u16 = 298;
pub const OP_RLV2_CONFIRM_EXPEDITION_RETURN: u16 = 299;
pub const OP_RLV2_CLAIM_SAMPLES: u16 = 300;
pub const OP_RLV2_PURCHASE_LEVELS: u16 = 301;
pub const OP_RLV2_REFRESH_MONTH_MISSION: u16 = 302;
pub const OP_SAVE_IMPORT: u16 = 304;
pub const OP_ACTIVITY_CHECKIN: u16 = 305;
pub const OP_ARKHUB: u16 = 306;
pub const OP_AUTOCHESS: u16 = 307;
pub const OP_ARCADE: u16 = 309;
pub const OP_UNLOCK_STAGE_FOG: u16 = 317;
pub const OP_WOLUMONDE_REFRESH: u16 = 318;
pub const OP_ACTIVITY_MISSION: u16 = 319;
pub const OP_ACT13D5: u16 = 322;
pub const OP_ACT19SIDE: u16 = 333;
pub const OP_ACT32SIDE: u16 = 334;

pub const OP_VEC_BREAK: u16 = 335;
pub const OP_BOSS_RUSH: u16 = 337;
pub const OP_RECRUIT_ONLY: u16 = 339;
pub const OP_ENEMY_DUEL: u16 = 340;
pub const OP_ACT_DP: u16 = 341;
pub const OP_FLOAT_PARADE: u16 = 342;
pub const OP_MAIN_BUFF: u16 = 343;
pub const OP_MAINSS: u16 = 345;
pub const OP_ACT_FOOTBALL: u16 = 347;
pub const OP_TEAM_QUEST: u16 = 349;
pub const OP_HALFIDLE: u16 = 350;
pub const OP_MULTIPLAY_V3: u16 = 352;
pub const OP_INTERLOCK: u16 = 353;
pub const OP_MULTIPLAY: u16 = 355;
pub const OP_MULTIPLAY_VERIFY2: u16 = 356;
pub const OP_VEC_BREAK_ORIGINAL: u16 = 357;
pub const OP_RLV2_COPPER: u16 = 367;
pub const OP_AUTOCHESS_VERIFY1: u16 = 358;
pub const OP_TOWER: u16 = 359;
pub const OP_CAMPAIGN_RETURN_TRAINING: u16 = 360;
pub const OP_RLV2_ROGUE_4: u16 = 362;

pub const OP_SET_FRIEND_PRIVATE: u16 = 371;
pub const OP_BIND_BIRTHDAY: u16 = 372;

pub const OP_SANDBOX_V2: u16 = 374;
pub const OP_SANDBOX_V3: u16 = 375;
pub const OP_RHODES_CHANNEL: u16 = 377;
pub const OP_CRISIS_GET_GOOD_LIST: u16 = 378;
pub const OP_LOCAL_BULLETIN: u16 = 379;
pub const OP_RLV2_NODE_MISSION: u16 = 368;
pub const OP_RLV2_USE_TOTEM: u16 = 361;
}
