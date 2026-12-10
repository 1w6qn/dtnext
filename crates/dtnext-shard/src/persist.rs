//! Semantic operation labels for live commits. All vnext WAL records use a
//! single versioned applied-state envelope; old command payloads are never replayed.

use dtnext_state::PlayerState;
use serde_json::{Map, Value};

pub(super) fn changed_partitions(
    current: &mut PlayerState,
    staged: &mut PlayerState,
) -> Map<String, Value> {
    let keys: Vec<String> = staged
        .persist_dirty_partitions()
        .into_iter()
        .map(str::to_owned)
        .collect();
    changed_partitions_for(current, staged, keys)
}

pub(super) fn changed_partitions_for<I, K>(
    current: &mut PlayerState,
    staged: &mut PlayerState,
    keys: I,
) -> Map<String, Value>
where
    I: IntoIterator<Item = K>,
    K: AsRef<str>,
{
    let mut changed = Map::new();
    for key in keys {
        let key = key.as_ref();
        if current.shares_partition(staged, key) {
            continue;
        }
        let value = staged.get(&[key]);
        if value != current.get(&[key]) {
            if let Some(value) = value {
                changed.insert(key.to_owned(), value);
            }
        }
    }
    changed
}

/// 在各收据完成版本、分区及形状校验后，一次发布冻结的分区值。
pub(super) fn apply_partitions(
    state: &mut PlayerState,
    parts: &Map<String, Value>,
) -> anyhow::Result<()> {
    let mut staged = state.fork();
    for (key, value) in parts {
        staged.restore_partition(key, value.clone())?;
    }
    *state = staged;
    Ok(())
}

pub const OP_SYNC_DATA: u16 = 1;
pub const OP_USE_ITEM: u16 = 2;
// 3：旧基建同步，已退役，不再分配。
pub const OP_SETTLE_MANUFACTURE: u16 = 4;
pub const OP_ASSIGN_CHAR: u16 = 5;
pub const OP_BATCH_CHANGE_WORK_CHAR: u16 = 6;

/// 模块 #2：/building/batchRestChar（显式清岗 + 自动补宿舍）。
pub const OP_BATCH_REST_CHAR: u16 = 12;

pub const OP_USE_ONE_PRESET_QUEUE: u16 = 13;

pub const OP_CHANGE_BGM: u16 = 17;

pub const OP_SET_BUILDING_ASSIST: u16 = 18;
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
/// 界面配置随机轮换开关；与选中预设的改变一起提交。
pub const OP_CHAR_ROTATION_SET_PRESET_RANDOM: u16 = 383;
/// 本机管理操作：拆除一级舱室（通过分区提交持久化）。
pub const OP_OPERATOR_DEMOLISH_ROOM: u16 = 384;
pub const OP_OPERATOR_STRONGHOLD_SAVE: u16 = 385;
/// First playable role initialization, recorded as a partition commit.
pub const OP_NEW_ROLE_SYNC: u16 = 386;
pub const OP_VERSION_TEST_UNLOCKS: u16 = 387;

pub const OP_CHANGE_PRESET_NAME: u16 = 37;

pub const OP_SAVE_DIY_PRESET_SOLUTION: u16 = 38;

pub const OP_CHANGE_DIY_SOLUTION: u16 = 39;

pub const OP_EDIT_LOCK_QUEUE: u16 = 40;

pub const OP_ACCELERATE_SOLUTION: u16 = 41;

pub const OP_UPGRADE_SPECIALIZATION: u16 = 42;

pub const OP_COMPLETE_UPGRADE_SPECIALIZATION: u16 = 43;

pub const OP_SET_PUSH_FLAG: u16 = 44;

pub const OP_VISIT_BUILDING: u16 = 45;



pub const OP_CHANGE_SECRETARY: u16 = 49;
pub const OP_CHANGE_AVATAR: u16 = 50;
pub const OP_CHANGE_RESUME: u16 = 51;
pub const OP_BIND_NICK_NAME: u16 = 52;
pub const OP_USE_RENAME_CARD: u16 = 53;
pub const OP_BUY_AP: u16 = 54;
pub const OP_EXCHANGE_DIAMOND_SHARD: u16 = 55;
pub const OP_USE_ITEMS: u16 = 56;

// 当前任务领奖用这些操作号标记分区收据的来源，直接输入 WAL 已退役。
pub const OP_CONFIRM_MISSION: u16 = 57;
pub const OP_CONFIRM_MISSION_LIST: u16 = 58;
pub const OP_AUTO_CONFIRM_MISSIONS: u16 = 59;
pub const OP_CONFIRM_MISSION_GROUP: u16 = 60;
pub const OP_CONFIRM_MULTI_GROUP_MISSION_LIST: u16 = 61;
pub const OP_EXCHANGE_MISSION_REWARDS: u16 = 62;

pub const OP_SET_DEFAULT_SKILL: u16 = 63;
/// /charBuild/upgradeSkill 的分区提交标识；旧输入帧已退役。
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

/// /building/gainAssistIntimacy：v3 含 charInstId/maxFavor，按人消费；v2 全量气泡，旧空体固定全量。
pub const OP_GAIN_ASSIST_INTIMACY: u16 = 30;

pub const OP_CONFIRM_PRIVATE_DORM_INTIMACY: u16 = 31;

pub const OP_UPGRADE_DIY_LEVEL: u16 = 32;

pub const OP_CHANGE_STRATEGY: u16 = 33;

pub const OP_CHANGE_SALE_SOLUTION: u16 = 34;

pub const OP_DELETE_ORDER: u16 = 35;

pub const OP_WORKSHOP_DECOMPOSITION: u16 = 36;

pub const OP_GRANT_MAIL_ITEMS: u16 = 88;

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

#[derive(Clone, Copy)]
#[repr(u16)]
pub(super) enum MedalRecord {
    Reward = OP_MEDAL_REWARD,
    Layout = OP_MEDAL_SET_CUSTOM,
}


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
/// 模块 #13：/retro/unlockRetroBlock（{retroId}）。
pub const OP_RETRO_UNLOCK_BLOCK: u16 = 117;
/// 模块 #13：/retro/getRetroTrailReward（{retroId,rewardId}）。
pub const OP_RETRO_TRAIL_REWARD: u16 = 118;

/// 模块 #14：/campaignV2/getBreakReward（{stageId,indexList}）。
pub const OP_CAMPAIGN_BREAK_REWARD: u16 = 119;

/// 模块 #14：/campaignV2/getExMissionReward（{missionId}）。
pub const OP_CAMPAIGN_EX_MISSION_REWARD: u16 = 120;

/// 模块 #14：/campaignV2/battleSweep（{stageId,itemId,instId}）。
pub const OP_CAMPAIGN_BATTLE_SWEEP: u16 = 121;
pub const OP_INVITE_SWITCH_ACCEPT: u16 = 125;
// op126 原为通用邀请桩，已停用，不重新分配。
pub const OP_TEMPLATE_TRAP_SET_SQUAD: u16 = 127;
pub const OP_PERFORMANCE_STORY_START: u16 = 128;
pub const OP_DEPOT_VOUCHER_GACHA: u16 = 129;
pub const OP_DEPOT_USE_CHAR_VOUCHER: u16 = 130;
pub const OP_DEPOT_USE_MATERIAL_VOUCHER: u16 = 131;
pub const OP_DEPOT_USE_FULL_POTENTIAL: u16 = 132;
pub const OP_DEPOT_USE_OPTION_VOUCHER: u16 = 133;

// 134..=145 原用于保全派驻命令日志，保留编号。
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
/// crisis/getInfo（dirty 才记）
pub const OP_CRISIS_GET_INFO: u16 = 164;
/// crisis/battleStart
pub const OP_CRISIS_BATTLE_START: u16 = 165;
/// crisis/battleFinish
pub const OP_CRISIS_BATTLE_FINISH: u16 = 166;
/// crisis/challengeRewardTask
pub const OP_CRISIS_CHALLENGE_REWARD_TASK: u16 = 167;
/// crisis/challengeRewardPoint
pub const OP_CRISIS_CHALLENGE_REWARD_POINT: u16 = 168;
/// crisis/challengeRewardAll
pub const OP_CRISIS_CHALLENGE_REWARD_ALL: u16 = 169;
// 170：旧危机合约读列表记录，已退役，不再分配。
/// crisis/buyGoods
pub const OP_CRISIS_BUY_GOODS: u16 = 171;
/// crisis/getAllItems
pub const OP_CRISIS_GET_ALL_ITEMS: u16 = 172;
/// crisis/unlockMapRank
pub const OP_CRISIS_UNLOCK_MAP_RANK: u16 = 173;
/// crisis/unlockRune
pub const OP_CRISIS_UNLOCK_RUNE: u16 = 174;
/// crisisV2/getInfo（dirty 才记）
pub const OP_CRISIS_V2_GET_INFO: u16 = 175;
/// crisisV2/battleStart
pub const OP_CRISIS_V2_BATTLE_START: u16 = 176;
/// crisisV2/battleFinish
pub const OP_CRISIS_V2_BATTLE_FINISH: u16 = 177;
// 178 为旧快照路由保留。
/// crisisV2/getGoodList
pub const OP_CRISIS_V2_GET_GOOD_LIST: u16 = 179;
/// crisisV2/buyGood
pub const OP_CRISIS_V2_BUY_GOOD: u16 = 180;
/// crisisV2/confirmMissions
pub const OP_CRISIS_V2_CONFIRM_MISSIONS: u16 = 181;

pub const OP_GACHA_ADVANCED: u16 = 182;
pub const OP_GACHA_TEN_ADVANCED: u16 = 183;
pub const OP_GACHA_CHOOSE_POOL_UP: u16 = 184;
pub const OP_GACHA_FREE_CHAR: u16 = 185;

/// /recalRune/battleStart 的分区提交标识；旧输入帧已退役。
pub const OP_RECAL_RUNE_BATTLE_START: u16 = 186;
/// /recalRune/battleFinish 的分区提交标识；旧战果帧已退役。
pub const OP_RECAL_RUNE_BATTLE_FINISH: u16 = 187;
/// /recalRune/gainSeasonReward 的分区提交标识；旧领奖帧已退役。
pub const OP_RECAL_RUNE_SEASON_REWARD: u16 = 188;
pub const OP_TEMPLATE_SHOP_BUY: u16 = 190;
pub const OP_TRAINING_GROUND_BATTLE_START: u16 = 192;
pub const OP_TRAINING_GROUND_BATTLE_FINISH: u16 = 193;
/// /campaignV2/battleStart（通用战斗内核）。
pub const OP_CAMPAIGN_V2_BATTLE_START: u16 = 194;
/// /campaignV2/battleFinish 的分区提交标识；旧战果帧已退役。
pub const OP_CAMPAIGN_V2_BATTLE_FINISH: u16 = 195;
/// /quest/battleStart 是分区提交的操作标识。原事件帧已退役。
pub const OP_QUEST_BATTLE_START: u16 = 196;
/// /quest/battleFinish 是分区提交的操作标识。原事件帧已退役。
pub const OP_QUEST_BATTLE_FINISH: u16 = 197;
/// /quest/saveBattleReplay（questVersion=2 的分区收据）。
pub const OP_QUEST_SAVE_REPLAY: u16 = 198;

/// /charBuild/addonStage/battleStart 的分区提交标识；旧开战帧已退役。
pub const OP_CHAR_BUILD_ADDON_START: u16 = 208;
/// /charBuild/addonStage/battleFinish 的分区提交标识；旧战果帧已退役。
pub const OP_CHAR_BUILD_ADDON_FINISH: u16 = 209;



pub const OP_SHOP_REFRESH_MONTHLY: u16 = 212;

pub const OP_SHOP_REFRESH_GP: u16 = 213;

pub const OP_RLV2_CREATE_GAME: u16 = 214;
pub const OP_RLV2_CHOOSE_INITIAL_RELIC: u16 = 215;
pub const OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET: u16 = 216;
/// /rlv2/giveUpGame（无业务参数）。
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
/// /social/setAssistCharList 的分区提交标识；旧名单帧已退役。
pub const OP_SET_ASSIST_CHAR_LIST_V2: u16 = 262;
/// /social/receiveSocialPoint 的分区提交标识；旧领取帧已退役。
pub const OP_RECEIVE_SOCIAL_POINT_V2: u16 = 264;
pub const OP_USER_COMMIT_V2: u16 = 265;
pub const OP_RETRO_REFRESH: u16 = 266;
pub const OP_SOCIAL_COMMIT: u16 = 267;
pub const OP_RETRO_PASS_REWARD: u16 = 268;

/// 明确以 Minimal 创建的新账号的 v3 寻访来源见证；导入与旧日志不推定新账号。
pub const OP_GACHA_FRESH_ORIGIN: u16 = 269;

/// 初代危机合约归档：活动进度与实际发货分区收据。
pub const OP_RUNE_ARCHIVE_COMMIT: u16 = 270;

/// 形艺特辑：版本化状态与隐藏 JPEG 缩略图分区收据。
pub const OP_GALLERY_COMMIT: u16 = 272;
/// 愚人节活动：version=1 的已提交分区结果，包含独立战斗/直播凭证与实际奖励。
pub const OP_APRIL_FOOL_COMMIT: u16 = 273;
pub const OP_LONG_TERM_CHECK_IN_REWARD: u16 = 274;
pub const OP_EDIT_SIX_STAR_TAG: u16 = 275;
pub const OP_CONFIRM_SIX_STAR_REWARD: u16 = 276;
pub const OP_CG_COLLECTION: u16 = 277;
pub const OP_MAINLINE_CLUE: u16 = 278;
pub const OP_PIN_SPECIAL_OPERATOR: u16 = 279;
pub const OP_UNLOCK_SPECIAL_OPERATOR_NODE: u16 = 303;
// 280：旧基建时间推进，已退役，不再分配。
pub const OP_BUILDING_ELAPSED_RECYCLE: u16 = 281;
pub const OP_SETTLE_RECYCLE_ROOM: u16 = 282;
pub const OP_BOOST_RECYCLE_ROOM: u16 = 283;
/// /rlv2/getTicketAssistList：通用分区提交的操作标识，冻结候选及其一次性招募效果。
pub const OP_RLV2_GET_TICKET_ASSIST_LIST: u16 = 284;
/// /rlv2/recruitAssistChar；结果从招募券上已冻结的助战列表读取。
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
/// 官服存档导入后的完整玩家镜像，包含经校验的目标 UID。
pub const OP_SAVE_IMPORT: u16 = 304;
pub const OP_ACTIVITY_CHECKIN: u16 = 305;
pub const OP_ARKHUB: u16 = 306;
pub const OP_AUTOCHESS: u16 = 307;
pub const OP_ACT46SIDE: u16 = 308;
pub const OP_ARCADE: u16 = 309;
pub const OP_ACT35SIDE: u16 = 310;
pub const OP_ARKODC: u16 = 311;
pub const OP_ACT55SIDE: u16 = 312;
pub const OP_ACT38SIDE: u16 = 313;
pub const OP_ACT44SIDE: u16 = 314;
pub const OP_ACT54SIDE: u16 = 315;
pub const OP_ACT29SIDE: u16 = 316;
/// 活动迷雾关卡解锁回执。
pub const OP_UNLOCK_STAGE_FOG: u16 = 317;
/// 沃伦姆德焦朽事记同步和关卡入口初始化（分区回执）。
pub const OP_WOLUMONDE_REFRESH: u16 = 318;
/// 沃伦姆德活动任务领取（分区回执）。
pub const OP_ACTIVITY_MISSION: u16 = 319;
pub const OP_ACT3D0: u16 = 320;
pub const OP_ACT12SIDE: u16 = 321;
pub const OP_ACT13D5: u16 = 322;
pub const OP_ACT24SIDE: u16 = 323;
pub const OP_ACT13SIDE: u16 = 324;
pub const OP_ACT17SIDE: u16 = 325;
pub const OP_ACT20SIDE: u16 = 326;
pub const OP_ACT21SIDE: u16 = 327;
pub const OP_ACT25SIDE: u16 = 328;
pub const OP_ACT27SIDE: u16 = 329;
pub const OP_ACT36SIDE: u16 = 330;
pub const OP_ACT42SIDE: u16 = 331;
pub const OP_ACT45SIDE: u16 = 332;
pub const OP_ACT19SIDE: u16 = 333;
pub const OP_ACT32SIDE: u16 = 334;

/// 矢量突破的活动刷新及 V2 业务，以已提交分区记录。
pub const OP_VEC_BREAK: u16 = 335;
pub const OP_STORY_COLLECTION: u16 = 336;
pub const OP_BOSS_RUSH: u16 = 337;
pub const OP_MAINLINE_BP: u16 = 338;
pub const OP_RECRUIT_ONLY: u16 = 339;
pub const OP_ENEMY_DUEL: u16 = 340;
pub const OP_ACT_DP: u16 = 341;
pub const OP_FLOAT_PARADE: u16 = 342;
pub const OP_MAIN_BUFF: u16 = 343;
pub const OP_ACT5D0: u16 = 344;
pub const OP_MAINSS: u16 = 345;
pub const OP_COLLECTION: u16 = 346;
pub const OP_ACT_FOOTBALL: u16 = 347;
pub const OP_ACT42D0: u16 = 348;
pub const OP_TEAM_QUEST: u16 = 349;
pub const OP_HALFIDLE: u16 = 350;
pub const OP_ACT9D0: u16 = 351;
pub const OP_MULTIPLAY_V3: u16 = 352;
pub const OP_INTERLOCK: u16 = 353;
/// 隐秘战线与尘封密室的结算、解锁与奖励以已提交分区记录。
pub const OP_FIFTH_ANNIV: u16 = 354;
pub const OP_MULTIPLAY: u16 = 355;
pub const OP_MULTIPLAY_VERIFY2: u16 = 356;
pub const OP_VEC_BREAK_ORIGINAL: u16 = 357;
pub const OP_RLV2_COPPER: u16 = 367;
pub const OP_DEFAULT_ACTIVITY: u16 = 370;
pub const OP_AUTOCHESS_VERIFY1: u16 = 358;
pub const OP_TOWER: u16 = 359;
pub const OP_CAMPAIGN_RETURN_TRAINING: u16 = 360;
pub const OP_RLV2_SARKAZ: u16 = 362;

pub const OP_SET_FRIEND_PRIVATE: u16 = 371;
pub const OP_BIND_BIRTHDAY: u16 = 372;
pub const OP_CONFIRM_SHARE_MISSION: u16 = 373;

pub const OP_SANDBOX_V2: u16 = 374;
pub const OP_SANDBOX_V3: u16 = 375;
pub const OP_ACT12D6: u16 = 376;
// 377、378 为已退役的独立基建与系统推送标识，保留编号。
// 377、378 原为单独消费基建和系统推送的标签，已并入账号同步。
/// 水月与深蓝之树地区委托。
pub const OP_RLV2_NODE_MISSION: u16 = 368;
/// /rlv2/useTotem（载荷 {totemIndex,nodeIndex}）。
pub const OP_RLV2_USE_TOTEM: u16 = 361;
