//! 分片运行时（M1：多玩家 + 命令日志/快照持久化）。
//!
//! 设计见 docs/design.md §3、§8：
//! - 每分片一个 OS 线程，独占本片玩家状态与日志，分片内无锁；
//! - reactor 解析请求后按 uid 哈希投递，请求携带 uid，分片在本地 map 中取/建玩家；
//! - 玩家状态按需从种子模板独立加载（不同玩家互不共享可变状态）；
//! - 重响应（1.3MB 编码 + gzip）在分片线程完成，reactor 只做 IO；
//! - 持久化：每个改变状态的操作先写 WAL 再改状态；定期快照（seq=S）后删除被覆盖的
//!   WAL；启动读快照索引 + WAL 尾部，玩家首次访问时懒物化并重放自己的尾部记录；
//! - LRU 淘汰的玩家状态先落 cold.log，再次访问/快照时可恢复。
//!
//! 仍未完成：类型化状态（M1 ③）、replay/校验工具、fsync 级耐久性（当前只 flush）。

mod building;
mod april_fool;
mod persist;
mod shop_wal;
mod rune;
mod gallery;
pub use dtnext_rules::social_profile::SocialProfileContext;

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use bytes::Bytes;
use dtnext_contract::encode::EMPTY_DELTA;
use dtnext_contract::{errors, response};
use dtnext_data::Package;
use dtnext_mail::{MailItem, MailState, MailTemplate};
use dtnext_rules::trading::{delivery_mission_items, DeliverySelection};
use dtnext_rules::{
    BlobSource, BuildingConstants, ClueConstants, FurnitureIndex, ManufactFormula, RuleError,
    TradingConstants, WorkshopFormula,
};

/// 分片请求里对外暴露的规则枚举（net 层构造请求时无需再依赖 dtnext-rules）。
pub use dtnext_rules::ReslockKind;
use dtnext_state::PlayerState;
use dtnext_store::Store as PlayerDb;
use tokio::sync::oneshot;

/// 状态库 aux 里邮箱行的 key 前缀（"mail:<uid>"）。
const MAIL_ROW_PREFIX: &str = "mail:";
/// 邮件 id 计数器（跨账号单调，起始 1000000）。
const MAIL_SEQ_KEY: &str = "mail:seq";
/// 旧邮件库导入标记（每个分片库一次）。
const MAIL_IMPORTED_KEY: &str = "mail:imported";

#[derive(Clone, Copy)]
enum MailReplyKind {
    Single,
    Batch,
    Remove,
}

/// 状态库 aux 里的支付订单行（整份订单列表序列化为一条 JSON 数组）。
const PAY_ORDERS_KEY: &str = "pay:orders";
/// 旧订单文件导入标记（每个分片库一次）。
const PAY_IMPORTED_KEY: &str = "pay:imported";

/// 训练场战斗号在同一进程内递增，保证冻结时钟下多次开战不撞号。
static TRAINING_BATTLE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

use persist::{
    Record, WalWriter, OP_ADD_PRESET_QUEUE, OP_ASSIGN_CHAR, OP_BATCH_CHANGE_WORK_CHAR,
    OP_BATCH_REST_CHAR, OP_BUILDING_SYNC, OP_BUILD_ROOM, OP_BUY_LABOR, OP_CHANGE_BGM,
    OP_CHANGE_MANUFACTURE_SOLUTION, OP_CLEAN_ROOM_SLOT, OP_COMPLETE_UPGRADE_ROOM, OP_DEGRADE_ROOM,
    OP_DELETE_PRESET_QUEUE, OP_EDIT_PRESET_QUEUE, OP_PAY_CONFIRM, OP_SETTLE_MANUFACTURE,
    OP_SET_BUILDING_ASSIST, OP_SET_PRIVATE_DORM_OWNER, OP_SYNC_DATA, OP_TEMPLATE_SHOP_BUY,
    OP_TEMPLATE_SHOP_GET, OP_TRAINING_GROUND_BATTLE_FINISH, OP_TRAINING_GROUND_BATTLE_START,
    OP_UPGRADE_ROOM, OP_USE_ITEM, OP_USE_ONE_PRESET_QUEUE, OP_WORKSHOP_SYNTHESIS,
};
use persist::{
    OP_ACCELERATE_ORDER, OP_ACCELERATE_SOLUTION, OP_ADDON_STORY_UNLOCK, OP_AUTO_CONFIRM_MISSIONS,
    OP_BATCH_SET_CHAR_VOICE_LAN, OP_BIND_NICK_NAME, OP_BOOST_POTENTIAL, OP_BUY_AP,
    OP_CAMPAIGN_BATTLE_SWEEP, OP_CAMPAIGN_BREAK_REWARD, OP_CAMPAIGN_EX_MISSION_REWARD,
    OP_CAMPAIGN_V2_BATTLE_FINISH, OP_CAMPAIGN_V2_BATTLE_START, OP_CG_COLLECTION, OP_CHAIN_LOGIN_FINAL_REWARDS,
    OP_CHAIN_LOGIN_REWARD, OP_CHANGE_AVATAR, OP_CHANGE_CHAR_SKIN, OP_CHANGE_CHAR_TEMPLATE,
    OP_CHANGE_DIY_SOLUTION, OP_CHANGE_MARK_STAR, OP_CHANGE_PRESET_NAME, OP_CHANGE_RESUME,
    OP_CHANGE_SALE_SOLUTION, OP_CHANGE_SECRETARY, OP_CHANGE_SKIN_SP_STATE, OP_CHANGE_SQUAD_NAME,
    OP_CHANGE_STRATEGY, OP_CHAR_BUILD_ADDON_FINISH, OP_CHAR_BUILD_ADDON_START,
    OP_CHAR_ROTATION_CREATE_PRESET, OP_CHAR_ROTATION_DELETE_PRESET, OP_CHAR_ROTATION_SET_CURRENT,
    OP_CHAR_ROTATION_UPDATE_PRESET, OP_CHECK_IN, OP_CLUE, OP_COMPLETE_UPGRADE_SPECIALIZATION,
    OP_CONFIRM_MISSION, OP_CONFIRM_MISSION_GROUP, OP_CONFIRM_MISSION_LIST,
    OP_CONFIRM_MULTI_GROUP_MISSION_LIST, OP_CONFIRM_SIX_STAR_REWARD, OP_CONFIRM_PRIVATE_DORM_INTIMACY, OP_CRISIS_BATTLE_FINISH,
    OP_CRISIS_BATTLE_START, OP_CRISIS_BUY_GOODS, OP_CRISIS_CHALLENGE_REWARD_ALL,
    OP_CRISIS_CHALLENGE_REWARD_POINT, OP_CRISIS_CHALLENGE_REWARD_TASK, OP_CRISIS_GET_ALL_ITEMS,
    OP_CRISIS_GET_GOOD_LIST, OP_CRISIS_GET_INFO, OP_CRISIS_UNLOCK_MAP_RANK, OP_CRISIS_UNLOCK_RUNE,
    OP_CRISIS_V2_BATTLE_FINISH, OP_CRISIS_V2_BATTLE_START, OP_CRISIS_V2_BUY_GOOD,
    OP_CRISIS_V2_CONFIRM_MISSIONS, OP_CRISIS_V2_GET_GOOD_LIST, OP_CRISIS_V2_GET_INFO,
    OP_CRISIS_V2_GET_SNAPSHOT, OP_DELETE_ORDER, OP_DELIVERY_BATCH_ORDER, OP_DELIVERY_ORDER,
    OP_DEPOT_USE_CHAR_VOUCHER, OP_DEPOT_USE_FULL_POTENTIAL, OP_DEPOT_USE_MATERIAL_VOUCHER,
    OP_DEPOT_USE_OPTION_VOUCHER, OP_DEPOT_VOUCHER_GACHA, OP_EDIT_LOCK_QUEUE, OP_EDIT_NAME_CARD,
    OP_EDIT_SIX_STAR_TAG,
    OP_EQUIP_MISSION_PROGRESS, OP_EVOLVE_CHAR, OP_EVOLVE_CHAR_USE_ITEM, OP_EXCHANGE_DIAMOND_SHARD,
    OP_EXCHANGE_MISSION_REWARDS, OP_FINISH_STORY, OP_FINISH_STORY_STAGE, OP_FOOTBALL_BATTLE_START,
    OP_GACHA_ADVANCED, OP_GACHA_CHOOSE_POOL_UP, OP_GACHA_FREE_CHAR, OP_GACHA_TEN_ADVANCED,
    OP_GAIN_ALL_INTIMACY, OP_GAIN_ASSIST_INTIMACY, OP_GAIN_INTIMACY, OP_GET_COW_LEVEL_REWARD,
    OP_GET_MAINLINE_CACHE, OP_GET_MAINLINE_RECORD_REWARDS, OP_GRANT_MAIL_ITEMS, OP_INVITE_PROCESS,
    OP_INVITE_SWITCH_ACCEPT, OP_LONG_TERM_CHECK_IN_REWARD, OP_MAINLINE_CLUE, OP_MEDAL_BATTLE_ACHIEVE, OP_MEDAL_REWARD,
    OP_MEDAL_SET_CUSTOM,
    OP_NPC_AUDIO_CHANGE_LAN, OP_OPEN_SERVER_CHECKIN_REWARD, OP_PERFORMANCE_STORY_START,
    OP_PIN_SPECIAL_OPERATOR,
    OP_QUEST_BATTLE_FINISH, OP_QUEST_BATTLE_START, OP_QUEST_SAVE_REPLAY,
    OP_RECAL_RUNE_BATTLE_FINISH, OP_RECAL_RUNE_BATTLE_START, OP_RECAL_RUNE_SEASON_REWARD,
    OP_RECEIVE_SOCIAL_POINT, OP_RECRUIT_BOOST, OP_RECRUIT_BUY_SLOT, OP_RECRUIT_CANCEL,
    OP_RECRUIT_FINISH, OP_RECRUIT_NORMAL, OP_RECRUIT_REFRESH_TAGS, OP_RECRUIT_SYNC, OP_RESLOCK,
    OP_RETRO_TRAIL_REWARD, OP_RETRO_UNLOCK_BLOCK, OP_RLV2_ACTIVE_RECRUIT_TICKET, OP_RLV2_BANK_PUT,
    OP_RLV2_BANK_WITHDRAW, OP_RLV2_BATTLE_FINISH, OP_RLV2_CHOOSE_BATTLE_REWARD,
    OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL, OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET,
    OP_RLV2_CHOOSE_INITIAL_RELIC, OP_RLV2_CLOSE_RECRUIT_TICKET, OP_RLV2_CONFIRM_PREDICT,
    OP_RLV2_CONFIRM_TRADER_RETURN, OP_RLV2_CONFIRM_ZONE_REWARD, OP_RLV2_CREATE_GAME,
    OP_RLV2_DICE_CHOICE, OP_RLV2_FINISH_BATTLE_REWARD, OP_RLV2_FINISH_EVENT, OP_RLV2_GAME_SETTLE,
    OP_RLV2_GIVE_UP_GAME, OP_RLV2_MOVE_AND_BATTLE_START, OP_RLV2_MOVE_TO,
    OP_RLV2_READ_ENDING_CHANGE, OP_RLV2_RECRUIT_CHAR, OP_RLV2_REFRESH_SHOP, OP_RLV2_SELECT_CHOICE,
    OP_RLV2_SET_PINNED, OP_RLV2_SHOP_ACTION, OP_RLV2_SHOP_BATTLE_START, OP_RLV2_REROLL_NODE,
    OP_RUNE_BATTLE_FINISH, OP_RUNE_BATTLE_START, OP_SAVE_DIY_PRESET_SOLUTION, OP_SETTLE_SALE,
    OP_SET_ASSIST_CHAR_LIST,
    OP_SET_BACKGROUND, OP_SET_CARD_SHOW_MEDAL, OP_SET_CHAR_VOICE_LAN, OP_SET_DEFAULT_SKILL,
    OP_SET_EQUIPMENT, OP_SET_HOME_THEME, OP_SET_LOW_POWER, OP_SET_PUSH_FLAG, OP_SHOP_BUY_CASH_GOOD,
    OP_SHOP_BUY_CLASSIC_GOOD, OP_SHOP_BUY_EPGS_GOOD, OP_SHOP_BUY_EXTRA_GOOD,
    OP_SHOP_BUY_FURNI_GOOD, OP_SHOP_BUY_FURNI_GROUP, OP_SHOP_BUY_GACHA_SKIN_GOOD,
    OP_SHOP_BUY_GP_GOOD, OP_SHOP_BUY_GP_GOOD_WITH_TICKET, OP_SHOP_BUY_HIGH_GOOD,
    OP_SHOP_BUY_LMTGS_GOOD, OP_SHOP_BUY_LOW_GOOD, OP_SHOP_BUY_REP_GOOD, OP_SHOP_BUY_SKIN_GOOD,
    OP_SHOP_BUY_SOCIAL_GOOD, OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL, OP_SHOP_DECOMPOSE_POTENTIAL,
    OP_SHOP_REFRESH_GP, OP_SHOP_REFRESH_MONTHLY, OP_SHOP_USE_VOUCHER_SKIN,
    OP_SP_CHAR_MISSION_REWARD, OP_SQUAD_FORMATION, OP_STORY_REVIEW_MARK_ACCE_KNOWN,
    OP_STORY_REVIEW_READ, OP_STORY_REVIEW_REWARD_GROUP, OP_STORY_REVIEW_TRAIL_REWARD,
    OP_STORY_REVIEW_UNLOCK_BY_COIN, OP_TEAM_COLLECTION_REWARD, OP_TEMPLATE_TRAP_SET_SQUAD,
    OP_TOWER_BATTLE_FINISH, OP_TOWER_BATTLE_START, OP_TOWER_CHOOSE_SUB_GOD_CARD,
    OP_TOWER_CREATE_GAME, OP_TOWER_INIT_CARD, OP_TOWER_INIT_GAME, OP_TOWER_INIT_GOD_CARD,
    OP_TOWER_LAYER_REWARD, OP_TOWER_RECRUIT, OP_TOWER_SEASON_MISSION_AWARD, OP_TOWER_SETTLE_GAME,
    OP_TOWER_SWEEP_GAME, OP_UNLOCK_EQUIPMENT, OP_UNLOCK_HIDE_STAGE, OP_UPGRADE_CHAR,
    OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM, OP_UPGRADE_DIY_LEVEL, OP_UPGRADE_EQUIPMENT,
    OP_UPGRADE_SKILL, OP_UPGRADE_SPECIALIZATION, OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM,
    OP_USE_ITEMS, OP_USE_RENAME_CARD, OP_VEC_BREAK_CHANGE_BUFF, OP_VEC_BREAK_DEFEND_FINISH,
    OP_VEC_BREAK_DEFEND_START, OP_VEC_BREAK_OFFENSE_FINISH, OP_VEC_BREAK_OFFENSE_START,
    OP_VEC_BREAK_SET_DEFEND, OP_VISIT_BUILDING, OP_WORKSHOP_DECOMPOSITION,
};

/// 每分片常驻玩家上限；超出按 LRU 淘汰（淘汰前先写 cold.log）。
pub const DEFAULT_MAX_PLAYERS_PER_SHARD: usize = 512;

/// 默认快照间隔（毫秒）；0 表示禁用自动快照（仅关停/显式触发时写）。
pub const DEFAULT_SNAPSHOT_INTERVAL_MS: u64 = 60_000;

/// 玩家初始状态来源：每个玩家独立加载，分片内不共享可变状态。
#[derive(Clone)]
pub enum PlayerSeed {
    /// 无存档时使用的最小状态。
    Minimal,
    /// 存档 JSON 模板（user 全量对象）；每个玩家解析一次，保证互相独立。
    Json(Arc<Vec<u8>>),
}

impl PlayerSeed {
    /// 加载一个全新的玩家状态。
    pub fn load(&self) -> Result<PlayerState> {
        match self {
            PlayerSeed::Minimal => Ok(PlayerState::default_minimal()),
            // 分区字节与种子缓冲共享（零拷贝）：每个玩家只解析自己碰到的分区。
            PlayerSeed::Json(bytes) => PlayerState::from_save_shared(Arc::clone(bytes)),
        }
    }
}

/// 分片运行时选项。
pub struct ShardOptions {
    /// 命令日志/快照根目录；None 表示不做持久化（进程内易失）。
    pub log_dir: Option<PathBuf>,
    /// 共享只读内容包（mmap + schema，Arc 计数）。
    pub package: Option<Arc<Package>>,
    /// 服务端配置库（`data/config.redb`）：商店/危机/凭证/寻访详情/邮件种子都从这里读；
    /// None = 静态配置全部禁用（端点退化）。
    pub config: Option<Arc<dtnext_store::Store>>,
    /// 是否允许无支付凭证的现金商品/组合包直接发货（默认 false，仅供本地验证）。
    pub shop_free_cash: bool,
    /// 旧支付订单文件（data/pay/orders.json）：首次启动一次性导入分片状态库 aux，之后不读写。
    pub pay_orders_path: Option<PathBuf>,

    /// 危机合约 V1 赛季文件名（data/crisis/<season>.json）。
    pub crisis_v1_season: String,
    /// 危机合约 V2 赛季文件名（data/crisisV2/<season>.json）。
    pub crisis_v2_season: String,
    /// 显式初代危机合约归档日；None = 禁用。
    pub rune_archive_day: Option<u8>,

    /// 旧邮件库文件（data/mails.json）；首次启动一次性导入状态库 aux 后置导入标记。
    pub mail_legacy_path: Option<PathBuf>,
    /// 每分片常驻玩家上限。
    pub max_players_per_shard: usize,
    /// 自动快照间隔（毫秒）；0 = 禁用自动快照。
    pub snapshot_interval_ms: u64,
    /// 训练室专精是否即时完成（false = 官方按时长训练；true 仅用于本地验证）。
    pub specialization_time_zero: bool,
}

impl Default for ShardOptions {
    fn default() -> Self {
        Self {
            log_dir: None,
            package: None,
            config: None,
            shop_free_cash: false,
            pay_orders_path: None,
            crisis_v1_season: "cc1".to_string(),
            crisis_v2_season: "cc1".to_string(),
            rune_archive_day: None,
            mail_legacy_path: None,
            max_players_per_shard: DEFAULT_MAX_PLAYERS_PER_SHARD,
            snapshot_interval_ms: DEFAULT_SNAPSHOT_INTERVAL_MS,
            specialization_time_zero: false,
        }
    }
}

/// 分片回传的响应。
#[derive(Debug, Clone)]
pub struct ShardReply {
    pub bytes: Bytes,
    pub gzip: bool,
}

/// 分片回传的业务错误（已带 HTTP 状态码与响应体，reactor 直接写回）。
#[derive(Debug, Clone)]
pub struct ShardError {
    pub status: u16,
    pub body: Bytes,
}

/// 分片请求的统一结果类型。
pub type ShardResult = std::result::Result<ShardReply, ShardError>;

impl ShardError {
    /// 动态错误：状态码与 body 模板来自契约 errors 表，文案 JSON 转义后填入。
    pub fn dynamic(def: errors::ErrorDef, msg: impl AsRef<str>) -> Self {
        Self {
            status: def.status,
            body: Bytes::from(errors::body_with_msg(def, msg.as_ref())),
        }
    }

    /// 分片不可用（内容包未加载等）→ 503，文案来自契约模板 SHARD_ERROR。
    pub fn unavailable(msg: impl Into<String>) -> Self {
        Self::dynamic(errors::SHARD_ERROR, msg.into())
    }

    /// 分片内部错误 → 500，文案来自契约模板 INTERNAL_SERVER_ERROR。
    pub fn internal(msg: impl Into<String>) -> Self {
        Self::dynamic(errors::INTERNAL_SERVER_ERROR, msg.into())
    }
}

/// 业务错误 → HTTP 400 响应（状态码与 body 来自契约 errors 表，分片直接回给 reactor）。
fn business_error(def: errors::ErrorDef) -> ShardError {
    ShardError {
        status: def.status,
        body: Bytes::from_static(errors::body_bytes(def)),
    }
}

impl From<RuleError> for ShardError {
    fn from(err: RuleError) -> Self {
        let def = match &err {
            RuleError::BadRequest(_) => errors::RULE_BAD_REQUEST,
            RuleError::Internal(_) => errors::RULE_INTERNAL_ERROR,
        };
        Self::dynamic(def, err.message())
    }
}

/// anyhow 错误（玩家状态加载失败等）→ 500 响应。
fn anyhow_to_shard(err: anyhow::Error) -> ShardError {
    ShardError::internal(err.to_string())
}

/// 邮件附件入账条目（reactor → shard；与 rules::RewardBundle 同形）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailGrantItem {
    pub id: String,
    pub count: i64,
    pub item_type: String,
}

/// 分片命令（M1：账号同步类 + 模块 #1 + 关停）。
pub enum ShardRequest {
    SyncData {
        uid: String,
        ts: i64,
        accept_gzip: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    SyncStatus {
        uid: String,
        ts: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    SyncPushMessage {
        uid: String,
        ts: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：基建同步（时间线 tick + 完整 building + 独立字节缓存）。
    BuildingSync {
        uid: String,
        ts: i64,
        accept_gzip: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：制造站结算（产出换物品、扣材料/金币、免费配方补货）。
    SettleManufacture {
        uid: String,
        now: i64,
        room_slot_ids: Vec<String>,
        supplement: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：房间交互（干员派驻/换班；WAL op=5）。
    AssignChar {
        uid: String,
        now: i64,
        room_slot_id: String,
        char_inst_ids: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：批量换班（空体 = 全局自动预设队列轮换；WAL op=6）。
    BatchChangeWorkChar {
        uid: String,
        now: i64,
        room_slot_id: Option<String>,
        char_inst_ids: Option<Vec<i64>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：批量休息（显式清岗 + 自动把心情耗尽的干员补进宿舍；WAL op=12）。
    BatchRestChar {
        uid: String,
        now: i64,
        char_inst_ids: Option<Vec<i64>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：应用指定预设；旧请求不带 index 时自动推荐（WAL op=13）。
    UseOnePresetQueue {
        uid: String,
        now: i64,
        room_slot_id: String,
        index: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：追加一个预设队列（用当前排班或显式列表；WAL op=14）。
    AddPresetQueue {
        uid: String,
        now: i64,
        room_slot_id: String,
        char_inst_ids: Option<Vec<i64>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：删除指定下标的预设队列（WAL op=15）。
    DeletePresetQueue {
        uid: String,
        now: i64,
        room_slot_id: String,
        index: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：覆盖指定下标的预设队列（WAL op=16）。
    EditPresetQueue {
        uid: String,
        now: i64,
        room_slot_id: String,
        index: Option<i64>,
        queue: Option<Vec<i64>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：更换制造方案（先结算已产出再切配方；WAL op=7）。
    ChangeManufactureSolution {
        uid: String,
        now: i64,
        room_slot_id: String,
        target_formula_id: String,
        solution_count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：建造房间（成本/解锁/电力校验 + 建造计时；WAL op=8）。
    BuildRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        room_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：升级房间（解锁/成本/电力校验 + 目标等级钳制；WAL op=9）。
    UpgradeRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        target_level: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：完成建造/升级（state=1 且计时已到 → state=2；WAL op=10）。
    CompleteUpgradeRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        target_level: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：降级房间（CanLevelDown/电力校验；WAL op=11）。
    DegradeRoom {
        uid: String,
        now: i64,
        room_slot_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：切换基建背景音乐（只写 building.music；WAL op=17）。
    ChangeBgm {
        uid: String,
        now: i64,
        music_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：设置基建助战干员（同一干员只占一个位；WAL op=18）。
    SetBuildingAssist {
        uid: String,
        now: i64,
        slot_type: i64,
        char_inst_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：购买基建无人机（理智/源石兑换，封顶 maxValue；WAL op=20）。
    BuyLabor {
        uid: String,
        now: i64,
        buy_count: Option<i64>,
        cost_ap: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：设置私人宿舍归属（旧 owner 迁出、新 owner 唯一；WAL op=21）。
    SetPrivateDormOwner {
        uid: String,
        now: i64,
        slot_id: String,
        char_inst_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：清空房间槽位（charInstIds 全置 -1；WAL op=22）。
    CleanRoomSlot {
        uid: String,
        now: i64,
        room_slot_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #1：使用物品（真实变更 → delta → 缓存失效全链路）。
    UseItem {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：加工站合成（配方解锁 + 成本修正 + 确定性消耗；WAL op=19）。
    WorkshopSynthesis {
        uid: String,
        now: i64,
        formula_id: String,
        times: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：贸易站结算（结算每个房间的全部库存订单；WAL op=23）。
    SettleSale {
        uid: String,
        now: i64,
        room_slot_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：交付单笔贸易订单（按 instId，缺省队首；WAL op=24）。
    DeliveryOrder {
        uid: String,
        now: i64,
        slot_id: String,
        order_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：批量交付贸易订单（每个房间全部库存；WAL op=25）。
    DeliveryBatchOrder {
        uid: String,
        now: i64,
        slot_list: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：无人机加速贸易订单（消耗 labor 后立即结算；WAL op=26）。
    AccelerateOrder {
        uid: String,
        now: i64,
        slot_id: String,
        order_id: Option<i64>,
        cost: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：会客室/线索（11 个端点共用；WAL op=27，payload 带 op + 参数）。
    Clue {
        uid: String,
        now: i64,
        op: ClueOp,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #2：/building/gainIntimacy（单名干员加信赖；WAL op=28）。
    GainIntimacy {
        uid: String,
        now: i64,
        char_inst_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/gainAllIntimacy（在岗 + 助战；WAL op=29）。
    GainAllIntimacy {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/gainAssistIntimacy（领取指定干员助战信赖；WAL op=30）。
    GainAssistIntimacy {
        uid: String,
        now: i64,
        char_inst_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/confirmPrivateDormIntimacy（抬到上限；WAL op=31）。
    ConfirmPrivateDormIntimacy {
        uid: String,
        now: i64,
        char_inst_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/getAssistReport（只读，200，不写 WAL）。
    GetAssistReport {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/getThumbnailUrl（只读，200，不写 WAL）。
    GetThumbnailUrl {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/upgradeDiyLevel（刷 event.building；WAL op=32）。
    UpgradeDiyLevel {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/changeStrategy（WAL op=33）。
    ChangeStrategy {
        uid: String,
        now: i64,
        slot_id: String,
        strategy: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/changeSaleSolution（WAL op=34）。
    ChangeSaleSolution {
        uid: String,
        now: i64,
        slot_id: String,
        strategy: Option<String>,
        stock_limit: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/deleteOrder（WAL op=35）。
    DeleteOrder {
        uid: String,
        now: i64,
        slot_id: String,
        order_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/workshopDecomposition（家具分解；WAL op=36）。
    WorkshopDecomposition {
        uid: String,
        now: i64,
        furni_id: String,
        times: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/changePresetName（预设队列名称；WAL op=37）。
    ChangePresetName {
        uid: String,
        now: i64,
        slot_id: Option<String>,
        name: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/saveDiyPresetSolution（WAL op=38）。
    SaveDiyPresetSolution {
        uid: String,
        now: i64,
        name: Option<String>,
        solution_id: Option<i64>,
        solution: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/changeDiySolution（WAL op=39）。
    ChangeDiySolution {
        uid: String,
        now: i64,
        room_slot_id: String,
        solution: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/editLockQueue（WAL op=40）。
    EditLockQueue {
        uid: String,
        now: i64,
        lock_pos: Option<serde_json::Value>,
        slot_id: Option<String>,
        locked: Option<bool>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/accelerateSolution（WAL op=41）。
    AccelerateSolution {
        uid: String,
        now: i64,
        slot_id: String,
        cost: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/upgradeSpecialization（WAL op=42）。
    UpgradeSpecialization {
        uid: String,
        now: i64,
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #2：/building/completeUpgradeSpecialization（WAL op=43）。
    CompleteUpgradeSpecialization {
        uid: String,
        now: i64,
        char_inst_id: Option<i64>,
        target_skill: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：列出驻留、WAL 与状态库中真实存在的账号，不物化新玩家。
    SocialPlayerIds {
        reply: oneshot::Sender<ShardResult>,
    },
    SocialRead {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    SocialCommand {
        uid: String,
        now: i64,
        action: String,
        args: serde_json::Value,
        take_delta: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：读好友资料；详情模式只接受已有账号并恢复其持久化状态。
    SocialProfile {
        uid: String,
        /// 名片详情只接受已有账号，并从持久化状态恢复非驻留账号。
        require_existing: bool,
        context: Option<dtnext_rules::social_profile::SocialProfileContext>,
        sort_keys: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：写 pushFlags 的某个键（好友申请红点；WAL op=44）。
    ///
    /// 响应 bytes 是 delta 的**内层片段**（"modified":...,"deleted":...），
    /// 供 reactor 用契约编码器重新拼社交响应。
    SetPushFlag {
        uid: String,
        now: i64,
        key: String,
        value: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 会客室：读一个账号的留言板内容（只读；玩家不在内存时用种子存档拼）。
    MessageBoardSnapshot {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 会客室：访问好友基建（访客信用每日计次；WAL op=45）。
    VisitBuilding {
        uid: String,
        now: i64,
        friend_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：设置助战干员列表（WAL op=46）。
    SetAssistCharList {
        uid: String,
        now: i64,
        assist_char_list: Vec<serde_json::Value>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：设置名片展示勋章板（WAL op=47）。
    SetCardShowMedal {
        uid: String,
        now: i64,
        board_type: String,
        custom_index: String,
        template_group: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 社交：领取昨日社交信用（WAL op=48）。
    ReceiveSocialPoint {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/changeSecretary（WAL op=49）。
    ChangeSecretary {
        uid: String,
        now: i64,
        char_inst_id: i64,
        skin_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/changeAvatar（WAL op=50）。
    ChangeAvatar {
        uid: String,
        now: i64,
        avatar_type: String,
        avatar_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/changeResume（WAL op=51）。
    ChangeResume {
        uid: String,
        now: i64,
        resume: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/bindNickName（WAL op=52）。
    BindNickName {
        uid: String,
        now: i64,
        nick_name: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/useRenameCard（WAL op=53）。
    UseRenameCard {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<i64>,
        nick_name: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/buyAp（WAL op=54）。
    BuyAp {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/exchangeDiamondShard（WAL op=55）。
    ExchangeDiamondShard {
        uid: String,
        now: i64,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #3：/user/useItems（WAL op=56）。
    UseItems {
        uid: String,
        now: i64,
        items: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/confirmMission（WAL op=57）。
    ConfirmMission {
        uid: String,
        now: i64,
        mission_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/confirmMissionList（WAL op=58）。
    ConfirmMissionList {
        uid: String,
        now: i64,
        mission_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/autoConfirmMissions（WAL op=59）。
    AutoConfirmMissions {
        uid: String,
        now: i64,
        mission_type: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/confirmMissionGroup（WAL op=60）。
    ConfirmMissionGroup {
        uid: String,
        now: i64,
        mission_group_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/confirmMultiGroupMissionList（WAL op=61）。
    /// 官服客户端实际传 `missionIds`（抓包 R-1786877191677-0085），旧实现只读
    /// `missionGroupIds` 会让批量领取空转；两个字段都收，分别按任务/任务组处理。
    ConfirmMultiGroupMissionList {
        uid: String,
        now: i64,
        mission_ids: Vec<String>,
        mission_group_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #4：/mission/exchangeMissionRewards（WAL op=62）。
    ExchangeMissionRewards {
        uid: String,
        now: i64,
        target_rewards_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/setDefaultSkill（WAL op=63）。
    SetDefaultSkill {
        uid: String,
        now: i64,
        char_inst_id: i64,
        default_skill_index: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/upgradeSkill（WAL op=64）。
    UpgradeSkill {
        uid: String,
        now: i64,
        char_inst_id: i64,
        target_level: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/changeCharSkin（WAL op=65）。
    ChangeCharSkin {
        uid: String,
        now: i64,
        char_inst_id: i64,
        skin_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/changeCharTemplate（WAL op=66）。
    ChangeCharTemplate {
        uid: String,
        now: i64,
        char_inst_id: i64,
        template_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/changeSkinSpState（WAL op=67）。
    ChangeSkinSpState {
        uid: String,
        now: i64,
        skin_id: String,
        is_special: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/boostPotential（WAL op=68）。
    BoostPotential {
        uid: String,
        now: i64,
        char_inst_id: i64,
        item_id: String,
        target_rank: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/setCharVoiceLan（WAL op=69）。
    SetCharVoiceLan {
        uid: String,
        now: i64,
        char_list: Vec<i64>,
        voice_lan: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/batchSetCharVoiceLan（WAL op=70）。
    BatchSetCharVoiceLan {
        uid: String,
        now: i64,
        voice_lan: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/char/changeMarkStar（WAL op=71）。
    ChangeMarkStar {
        uid: String,
        now: i64,
        marks: serde_json::Map<String, serde_json::Value>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/lockChar（校验空操作，不写 WAL）。
    LockChar {
        uid: String,
        char_inst_ids: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #5：/charBuild/sellChar（校验空操作，不写 WAL）。
    SellChar {
        uid: String,
        char_inst_ids: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/upgradeChar（WAL op=72）。
    UpgradeChar {
        uid: String,
        now: i64,
        char_inst_id: i64,
        exp_mats: Vec<(String, i64)>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/evolveChar（WAL op=73）。
    EvolveChar {
        uid: String,
        now: i64,
        char_inst_id: i64,
        dest_evolve_phase: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/evolveCharUseItem（WAL op=74）。
    EvolveCharUseItem {
        uid: String,
        now: i64,
        char_inst_id: i64,
        item_id: String,
        inst_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/upgradeCharLevelMaxUseItem（WAL op=75）。
    UpgradeCharLevelMaxUseItem {
        uid: String,
        now: i64,
        char_inst_id: i64,
        item_id: String,
        inst_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/upgradeSpecializedSkillUseItem（WAL op=76）。
    UpgradeSpecializedSkillUseItem {
        uid: String,
        now: i64,
        char_inst_id: i64,
        skill_index: i64,
        item_id: String,
        inst_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/setEquipment（WAL op=77）。
    SetEquipment {
        uid: String,
        now: i64,
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/unlockEquipment（WAL op=78）。
    UnlockEquipment {
        uid: String,
        now: i64,
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：/charBuild/upgradeEquipment（WAL op=79）。
    UpgradeEquipment {
        uid: String,
        now: i64,
        char_inst_id: i64,
        template_id: Option<String>,
        equip_id: String,
        target_level: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/homeTheme/change（WAL op=80）。
    SetHomeTheme {
        uid: String,
        now: i64,
        theme_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/background/setBackground（WAL op=81）。
    SetBackground {
        uid: String,
        now: i64,
        bg_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/setting/perf/setLowPower（WAL op=82）。
    SetLowPower {
        uid: String,
        now: i64,
        new_value: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/npcAudio/changeLan（WAL op=83）。
    NpcAudioChangeLan {
        uid: String,
        now: i64,
        char_id: String,
        voice_lan: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/charRotation/setCurrent（WAL op=84）。
    CharRotationSetCurrent {
        uid: String,
        now: i64,
        preset_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/charRotation/createPreset（WAL op=85）。
    CharRotationCreatePreset {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/charRotation/deletePreset（WAL op=86）。
    CharRotationDeletePreset {
        uid: String,
        now: i64,
        preset_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #7：/charRotation/updatePreset（WAL op=87）。
    CharRotationUpdatePreset {
        uid: String,
        now: i64,
        preset_id: String,
        flag: i64,
        data: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #6：邮件附件发放（WAL op=88）；items 为待入账的邮件附件（type/id/count）。
    MailGrantItems {
        uid: String,
        now: i64,
        items: Vec<MailGrantItem>,
        /// true = receiveAllMail（响应无 result 字段），false = receiveMail。
        all: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/getMetaInfoList（读状态库 aux 行）。
    MailMeta {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/listMailBox。
    MailList {
        uid: String,
        now: i64,
        mail_ids: Vec<i64>,
        sys_mail_ids: Vec<i64>,
        survey_mail_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/receiveMail（标记 + 入账同一命令内完成）。
    MailReceive {
        uid: String,
        now: i64,
        mail_id: i64,
        mail_type: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/receiveAllMail。
    MailReceiveAll {
        uid: String,
        now: i64,
        mail_ids: Vec<i64>,
        sys_mail_ids: Vec<i64>,
        survey_mail_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mail/removeAllReceivedMail。
    MailRemoveAll {
        uid: String,
        now: i64,
        mail_ids: Vec<i64>,
        sys_mail_ids: Vec<i64>,
        survey_mail_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/squadFormation（WAL op=89）。
    SquadFormation {
        uid: String,
        now: i64,
        squad_id: i64,
        slots: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/changeSquadName（WAL op=90）。
    ChangeSquadName {
        uid: String,
        now: i64,
        squad_id: i64,
        name: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/unlockHideStage（WAL op=91）。
    UnlockHideStage {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/editStageSixStarTag（六星词条保存，WAL op=275）。
    EditStageSixStarTag {
        uid: String,
        now: i64,
        stage_id: String,
        selected: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/confirmSixStarReward（六星里程碑领奖，WAL op=276）。
    ConfirmSixStarReward {
        uid: String,
        now: i64,
        group_id: String,
        reward_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/finishStoryStage（WAL op=92）。
    FinishStoryStage {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/getMainlineCache（WAL op=93）。
    GetMainlineCache {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/getCowLevelReward（WAL op=94）。
    GetCowLevelReward {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/getMainlineRecordRewards（WAL op=95）。
    GetMainlineRecordRewards {
        uid: String,
        now: i64,
        stage_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #8：/quest/getAssistList 的职业查询（只读；按 charId 回职业名）。
    QuestCharProfessions {
        char_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #9：/reslock/*（WAL op=96；payload 的 op 区分四条方向）。
    Reslock {
        uid: String,
        now: i64,
        kind: dtnext_rules::ReslockKind,
        item_id: String,
        inst_id: Option<String>,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/medal/rewardMedal（WAL op=97）。
    MedalReward {
        uid: String,
        now: i64,
        medal_id: String,
        group: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/medal/setCustomData（WAL op=98）。
    MedalSetCustomData {
        uid: String,
        index: Option<String>,
        data: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/businessCard/editNameCard（WAL op=99）。
    EditNameCard {
        uid: String,
        now: i64,
        flag: i64,
        content: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/user/checkIn（WAL op=100）。
    CheckIn {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/user/recvLongTermCheckInReward（WAL op=274）。
    UserRecvLongTermCheckInReward {
        uid: String,
        now: i64,
        group_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /cg/getCgCollection（服务器侧收藏列表，无状态变更）。
    CgGetCollection {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /cg/addCgCollection（WAL op=277）。
    CgAddCollection {
        uid: String,
        now: i64,
        cg_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /cg/removeCgCollection（WAL op=277，与添加共用）。
    CgRemoveCollection {
        uid: String,
        now: i64,
        cg_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mainlineClue/unlockClue（WAL op=278）。
    MainlineClueUnlock {
        uid: String,
        now: i64,
        clue_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mainlineClue/readClue（WAL op=278）。
    MainlineClueRead {
        uid: String,
        now: i64,
        clue_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /mainlineClue/getRewards（WAL op=278）。
    MainlineClueRewards {
        uid: String,
        now: i64,
        ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /troop/pinSpecialOperator（WAL op=279）。
    PinSpecialOperator {
        uid: String,
        now: i64,
        inst_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #9：/user/receiveTeamCollectionReward（WAL op=101）。
    TeamCollectionReward {
        uid: String,
        now: i64,
        reward_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/markStoryAcceKnown（WAL op=102）。
    StoryReviewMarkAcceKnown {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/readStory（WAL op=103）。
    StoryReviewRead {
        uid: String,
        now: i64,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/unlockStoryByCoin（WAL op=104）。
    StoryReviewUnlock {
        uid: String,
        now: i64,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/rewardGroup（WAL op=105）。
    StoryReviewRewardGroup {
        uid: String,
        now: i64,
        group_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/storyreview/trailReward（WAL op=106）。
    StoryReviewTrailReward {
        uid: String,
        now: i64,
        group_id: String,
        reward_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #10：/story/finishStory（WAL op=107）。
    FinishStory {
        uid: String,
        now: i64,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #11：/charBuild/getSpCharMissionReward（WAL op=108）。
    SpCharMissionReward {
        uid: String,
        now: i64,
        char_id: String,
        mission_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #11：/charBuild/addonStory/unlock（WAL op=109）。
    AddonStoryUnlock {
        uid: String,
        now: i64,
        char_id: String,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/syncNormalGacha（WAL op=110）。
    RecruitSync {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/cancelNormalGacha（WAL op=111）。
    RecruitCancel {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/buyRecruitSlot（WAL op=112）。
    RecruitBuySlot {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/normalGacha（WAL op=113）。
    RecruitNormal {
        uid: String,
        now: i64,
        slot_id: i64,
        tag_list: Vec<i64>,
        duration: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/boostNormalGacha（WAL op=114）。
    RecruitBoost {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/finishNormalGacha（WAL op=115）。
    RecruitFinish {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #12：/gacha/refreshTags（WAL op=116）。
    RecruitRefreshTags {
        uid: String,
        now: i64,
        slot_id: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #13：/retro/unlockRetroBlock（WAL op=117）。
    RetroUnlockBlock {
        uid: String,
        now: i64,
        retro_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #13：/retro/getRetroTrailReward（WAL op=118）。
    RetroTrailReward {
        uid: String,
        now: i64,
        retro_id: String,
        reward_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 历史复刻的回溯通关奖励补领；rewardPerm 是待领取权限。
    RetroPassReward {
        uid: String,
        now: i64,
        retro_id: String,
        activity_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #14：/campaignV2/getBreakReward（WAL op=119）。
    CampaignBreakReward {
        uid: String,
        now: i64,
        stage_id: String,
        index_list: Vec<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #14：/campaignV2/getExMissionReward（WAL op=120）。
    CampaignExMissionReward {
        uid: String,
        now: i64,
        mission_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #14：/campaignV2/battleSweep（WAL op=121）。
    CampaignBattleSweep {
        uid: String,
        now: i64,
        stage_id: String,
        item_id: String,
        inst_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/campaignV2/battleStart（WAL op=194）。
    CampaignV2BattleStart {
        uid: String,
        now: i64,
        stage_id: Option<String>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        is_replay: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/campaignV2/battleFinish（WAL op=195；命中凭证且结算成功才记）。
    CampaignV2BattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/quest/battleStart（WAL op=196）。
    QuestBattleStart {
        uid: String,
        now: i64,
        stage_id: Option<String>,
        use_practice_ticket: bool,
        squad: serde_json::Value,
        assist_friend: Option<String>,
        provider_uid: Option<String>,
        provider_is_friend: bool,
        is_replay: bool,
        six_star_tags: Option<Vec<String>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 通用战斗内核：/quest/battleFinish（WAL op=197）。
    QuestBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /charBuild/addonStage/battleStart（WAL op=208；悖论模拟 mem_ 关卡）。
    CharBuildAddonBattleStart {
        uid: String,
        now: i64,
        char_id: String,
        stage_id: Option<String>,
        squad: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /charBuild/addonStage/battleFinish（WAL op=209）。
    CharBuildAddonBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /quest/getBattleReplay（只读，不写 WAL）。
    QuestGetBattleReplay {
        uid: String,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /quest/saveBattleReplay（WAL op=198）。
    QuestSaveBattleReplay {
        uid: String,
        now: i64,
        battle_id: String,
        battle_replay: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// PRTS 重建的初代危机合约归档；独立凭证和 op270 分区收据。
    RuneArchiveBattleStart {
        uid: String,
        now: i64,
        request: dtnext_contract::request::RuneStartBattleRequest,
        reply: oneshot::Sender<ShardResult>,
    },
    RuneArchiveBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 活动小游戏：/activity/arcade/battleStart（最小开战响应，不落档、不写 WAL）。
    ArcadeBattleStart {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 活动小游戏：/activity/football/battleStart（关卡命中才走标准内核；WAL op=199）。
    FootballBattleStart {
        uid: String,
        now: i64,
        stage_id: Option<String>,
        squad: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 活动小游戏：/activity/arcade/battleFinish（只回增量）。
    ArcadeBattleFinish {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 活动小游戏：/activity/football/battleFinish（固定响应，不写档、不写 WAL）。
    FootballBattleFinish {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/activity/getChainLogInReward（WAL op=122）。
    ActivityChainLogInReward {
        uid: String,
        now: i64,
        index: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/activity/getChainLogInFinalRewards（WAL op=123）。
    ActivityChainLogInFinalRewards {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/activity/getOpenServerCheckInReward（WAL op=124）。
    ActivityOpenServerCheckInReward {
        uid: String,
        now: i64,
        index: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/invite/switchInviteAccept（WAL op=125）。
    InviteSwitchAccept {
        uid: String,
        now: i64,
        invite_type: String,
        invite_id: String,
        operate: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/invite/processInvite（WAL op=126）。
    InviteProcess {
        uid: String,
        now: i64,
        invite_type: String,
        invite_id: String,
        from_uid: String,
        from_idx: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #15：/mailCollection/getList（只读，取内容包邮件收藏 id 列表）。
    MailCollectionSnapshot {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #16：/templateTrap/setTrapSquad（WAL op=127）。
    TemplateTrapSetSquad {
        uid: String,
        now: i64,
        trap_domain_id: Option<String>,
        trap_squad: Option<Vec<String>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 愚人节动态活动接口；由分片统一准备状态并提交分区收据。
    AprilFoolCommand {
        uid: String,
        now: i64,
        family: String,
        action: String,
        args: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #16：/performanceStory/startStory（WAL op=128）。
    PerformanceStoryStart {
        uid: String,
        now: i64,
        story_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #16：/vecBreakV2/getSeasonRecord（只读；取内容包赛季配置 + 存档通关状态）。
    VecBreakSeasonRecord {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #17：/depot/getVoucherDetail（只读；凭证详情 + delta）。
    DepotVoucherDetail {
        uid: String,
        item_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/getCharGachaVoucherDetail（只读；干员凭证池 + delta）。
    DepotCharGachaInfo {
        uid: String,
        item_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/getMaterialVoucherDetail（只读；材料凭证池 + delta）。
    DepotMaterialInfo {
        uid: String,
        item_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/voucherGacha（WAL op=129；从凭证池选一个指定条目）。
    DepotVoucherGacha {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        char_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/useCharGachaVoucher（WAL op=130；随机发放池内一个干员）。
    DepotUseCharVoucher {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/useMaterialVoucher（WAL op=131；随机发放 count 个材料）。
    DepotUseMaterialVoucher {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        count: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/useFullPotentialItem（WAL op=132；把目标干员潜能提到上限）。
    DepotUseFullPotential {
        uid: String,
        now: i64,
        item_id: String,
        char_inst_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #17：/depot/useOptionVoucher（WAL op=133；按白名单发放选项凭证选择）。
    DepotUseOptionVoucher {
        uid: String,
        now: i64,
        item_id: String,
        inst_id: Option<String>,
        voucher_count: Option<i64>,
        choices: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/createGame（WAL op=134；按塔表建层，current 置 INIT_GOD_CARD）。
    TowerCreateGame {
        uid: String,
        now: i64,
        tower: String,
        is_hard: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/initGodCard（WAL op=135）。
    TowerInitGodCard {
        uid: String,
        now: i64,
        god_card_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/initGame（WAL op=136；strategy + 八职业战术配置）。
    TowerInitGame {
        uid: String,
        now: i64,
        strategy: String,
        tactical: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/initCard（WAL op=137）。
    TowerInitCard {
        uid: String,
        now: i64,
        slots: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/battleStart（WAL op=138）。
    TowerBattleStart {
        uid: String,
        now: i64,
        stage_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/battleFinish（WAL op=139；只记解密结论，不记原始 data）。
    TowerBattleFinish {
        uid: String,
        now: i64,
        data: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/recruit（WAL op=140）。
    TowerRecruit {
        uid: String,
        now: i64,
        char_id: String,
        give_up: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/chooseSubGodCard（WAL op=141）。
    TowerChooseSubGodCard {
        uid: String,
        now: i64,
        sub_god_card_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/settleGame（WAL op=142；经济结算，DURABLE）。
    TowerSettleGame {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/layerReward（WAL op=143；DURABLE）。
    TowerLayerReward {
        uid: String,
        now: i64,
        tower: Option<String>,
        layers: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/seasonMissonsAward（WAL op=144；DURABLE）。
    TowerSeasonMissionAward {
        uid: String,
        now: i64,
        mission_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #18：/tower/sweepGame（WAL op=145；DURABLE）。
    TowerSweepGame {
        uid: String,
        now: i64,
        tower: Option<String>,
        is_hard: Option<bool>,
        item_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/* 列表投影（只读；kind 选商店）。
    ShopList {
        uid: String,
        now: i64,
        kind: String,
        char_id_list: Option<Vec<String>>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/getGoodPurchaseState（只读；请求 goodIdMap 原样下传）。
    ShopPurchaseState {
        uid: String,
        good_id_map: Option<serde_json::Value>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/getCashGoodPurchaseResult（只读）。
    ShopCashPurchaseResult {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/checkForbidden（只读；CS PlayerCheckForbiddenResult）。
    ShopCheckForbidden {
        uid: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buy*Good 同构商店购买（WAL op 由 kind 决定：146..153）。
    ShopBuyGood {
        uid: String,
        now: i64,
        kind: String,
        good_id: String,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyCashGood（WAL op=154；默认开关关闭时业务拒绝）。
    ShopBuyCashGood {
        uid: String,
        now: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyFurniGood（WAL op=155）。
    ShopBuyFurniGood {
        uid: String,
        now: i64,
        good_id: String,
        buy_count: i64,
        cost_type: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyFurniGroup（WAL op=156；全成或全败）。
    ShopBuyFurniGroup {
        uid: String,
        now: i64,
        group_id: Option<String>,
        goods: serde_json::Value,
        cost_type: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buySkinGood（WAL op=157；响应只有 delta）。
    ShopBuySkinGood {
        uid: String,
        now: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyGachaSkinGood（WAL op=158；无盲盒数据时业务拒绝）。
    ShopBuyGachaSkinGood {
        uid: String,
        now: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyGPGood（WAL op=159；默认开关关闭时业务拒绝）。
    ShopBuyGpGood {
        uid: String,
        now: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/buyGPGoodWithTicket（WAL op=160）。
    ShopBuyGpGoodWithTicket {
        uid: String,
        now: i64,
        good_id: String,
        ticket_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/decomposePotentialItem|decomposeClassicPotentialItem（WAL op=161/162）。
    ShopDecomposePotential {
        uid: String,
        now: i64,
        classic: bool,
        char_inst_ids: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #19：/shop/useVoucherSkin（WAL op=163；响应只有 delta）。
    ShopUseVoucherSkin {
        uid: String,
        now: i64,
        good_id: String,
        skin_id: Option<String>,
        item_id: Option<String>,
        inst_id: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #20：/crisis/getInfo（WAL op=164；仅 dirty 记）。
    CrisisGetInfo {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/battleStart（WAL op=165）。
    CrisisBattleStart {
        uid: String,
        now: i64,
        stage_id: String,
        rune: Vec<String>,
        used_assist: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/battleFinish（WAL op=166）。
    CrisisBattleFinish {
        uid: String,
        now: i64,
        data: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/challengeRewardTask|Point|All（WAL op=167/168/169）。
    CrisisChallengeReward {
        uid: String,
        now: i64,
        season_id: String,
        task_id: Option<String>,
        point_id: Option<String>,
        claim_all: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/getGoodList（WAL op=170）。
    CrisisGetGoodList {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/buyGoods（WAL op=171）。
    CrisisBuyGoods {
        uid: String,
        now: i64,
        good_id: String,
        count: i64,
        perm: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/getAllItems（WAL op=172）。
    CrisisGetAllItems {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/unlockMapRank（WAL op=173）。
    CrisisUnlockMapRank {
        uid: String,
        now: i64,
        map_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisis/unlockRune（WAL op=174）。
    CrisisUnlockRune {
        uid: String,
        now: i64,
        season_id: String,
        rune_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/getInfo（WAL op=175；仅 dirty 记）。
    CrisisV2GetInfo {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/battleStart（WAL op=176）。
    CrisisV2BattleStart {
        uid: String,
        now: i64,
        map_id: String,
        rune_slots: Vec<String>,
        used_assist: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/battleFinish（WAL op=177）。
    ///
    /// `battle_data` 是客户端 `CommonFinishBattleRequest.data`（AES 战报，含 completeState）；
    /// `battle_log` 是 `IFinishBattleWithLog.battleLog`（BattleLogger.Journal 的 base64+zip，
    /// 只有 gameResult/击杀数等，**不是计分源**，仅透传给规则层记录/后续使用）。
    CrisisV2BattleFinish {
        uid: String,
        now: i64,
        battle_data: String,
        battle_log: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/getSnapshot（WAL op=178）。
    CrisisV2GetSnapshot {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/getGoodList（WAL op=179）。
    CrisisV2GetGoodList {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/buyGood（WAL op=180）。
    CrisisV2BuyGood {
        uid: String,
        now: i64,
        good_id: String,
        count: i64,
        perm: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #20：/crisisV2/confirmMissions（WAL op=181）。
    CrisisV2ConfirmMissions {
        uid: String,
        now: i64,
        map_id: Option<String>,
        missions: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/advancedGacha（高级寻访单抽；WAL op=182）。
    GachaAdvanced {
        uid: String,
        now: i64,
        pool_id: String,
        use_tkt: i64,
        item_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/tenAdvancedGacha（高级寻访十连；WAL op=183）。
    GachaTenAdvanced {
        uid: String,
        now: i64,
        pool_id: String,
        use_tkt: i64,
        item_list: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/getPoolDetail（卡池详情；只读）。
    GachaPoolDetail {
        uid: String,
        pool_id: String,
        group_type: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/choosePoolUp（选择卡池 UP；WAL op=184）。
    GachaChoosePoolUp {
        uid: String,
        now: i64,
        pool_id: String,
        choose_char: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #21：/gacha/getFreeChar（限定池 300 抽赠送；WAL op=185）。
    GachaFreeChar {
        uid: String,
        now: i64,
        pool_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #22：/recalRune/battleStart（重构符文战斗上下文；WAL op=186）。
    RecalRuneBattleStart {
        uid: String,
        now: i64,
        season_id: String,
        stage_id: String,
        runes: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #22：/recalRune/battleFinish（计分/通关/最高分；WAL op=187）。
    RecalRuneBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #22：/recalRune/gainSeasonReward（赛季奖励；WAL op=188）。
    RecalRuneSeasonReward {
        uid: String,
        now: i64,
        season_id: String,
        reward_type: i64,
        reply: oneshot::Sender<ShardResult>,
    },

    /// /templateShop/getGoodList（只读；op189 仅供历史 WAL）。
    TemplateShopGetGoodList {
        uid: String,
        now: i64,
        shop_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #23：/templateShop/buyGood（WAL op=190）。
    TemplateShopBuyGood {
        uid: String,
        now: i64,
        shop_id: String,
        good_id: String,
        count: i64,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #24：/pay/getUnconfirmedOrderIdList（只读）。
    PayGetUnconfirmedOrderIdList {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #24：/pay/createOrder（只写订单文件，不记 WAL）。
    PayCreateOrder {
        uid: String,
        now: i64,
        store_id: i64,
        good_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #24：/pay/confirmOrder（发货成功 WAL op=191）。
    PayConfirmOrder {
        uid: String,
        now: i64,
        order_id: String,
        reply: oneshot::Sender<ShardResult>,
    },

    /// 模块 #25：/trainingGround/battleStart（校验关卡并记录战斗凭证；WAL op=192）。
    TrainingGroundBattleStart {
        uid: String,
        now: i64,
        stage_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 模块 #25：/trainingGround/battleFinish（按凭证结算首通；WAL op=193）。
    TrainingGroundBattleFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        is_cheat: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },

    /// /activity/vecBreakV2/changeBuffList（WAL op=207；空活动号回 result 1）。
    VecBreakChangeBuff {
        uid: String,
        now: i64,
        activity_id: String,
        buff_list: Vec<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /activity/vecBreakV2/setDefend（WAL op=206；空活动号回 result 1）。
    VecBreakSetDefend {
        uid: String,
        now: i64,
        activity_id: String,
        stage_id: String,
        squad_slots: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /activity/vecBreakV2/defendBattleStart（WAL op=202）。
    VecBreakDefendStart {
        uid: String,
        now: i64,
        activity_id: String,
        stage_id: String,
        squad: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /activity/vecBreakV2/defendBattleFinish（WAL op=204）。
    VecBreakDefendFinish {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /activity/vecBreakV2/battleStart（WAL op=203；缺省当前赛季）。
    VecBreakOffenseStart {
        uid: String,
        now: i64,
        activity_id: Option<String>,
        stage_id: String,
        squad: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /activity/vecBreakV2/battleFinish（WAL op=205）。
    VecBreakOffenseFinish {
        uid: String,
        now: i64,
        data: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/createGame（WAL op=214）。
    Rlv2CreateGame {
        uid: String,
        now: i64,
        theme: String,
        mode: String,
        mode_grade: i64,
        predefined_id: Option<String>,
        activity_id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/chooseInitialRelic（WAL op=215）。
    Rlv2ChooseInitialRelic {
        uid: String,
        now: i64,
        select: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/chooseInitialRecruitSet（WAL op=216）。
    Rlv2ChooseInitialRecruitSet {
        uid: String,
        now: i64,
        select: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/giveUpGame（WAL op=217；无对局时不写 WAL）。
    Rlv2GiveUpGame {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/finishEvent（WAL op=218；进入第 1 层，payload 空）。
    Rlv2FinishEvent {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/confirmPredict（WAL op=219；确认预测，payload 空）。
    Rlv2ConfirmPredict {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/moveAndBattleStart（WAL op=220；payload {to,battleId}）。
    Rlv2MoveAndBattleStart {
        uid: String,
        now: i64,
        to: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/battleFinish（WAL op=221；payload 为解密后的权威战报结果）。
    Rlv2BattleFinish {
        uid: String,
        now: i64,
        data: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/chooseBattleReward（WAL op=222；payload {index,sub}）。
    Rlv2ChooseBattleReward {
        uid: String,
        now: i64,
        index: i64,
        sub: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/finishBattleReward（WAL op=223；payload 空）。
    Rlv2FinishBattleReward {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/moveTo（WAL op=224；payload {to}）。
    Rlv2MoveTo {
        uid: String,
        now: i64,
        to: serde_json::Value,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/selectChoice（WAL op=225；payload {choice}）。
    Rlv2SelectChoice {
        uid: String,
        now: i64,
        choice: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/activeRecruitTicket（WAL op=226；payload {id}）。
    Rlv2ActiveRecruitTicket {
        uid: String,
        now: i64,
        id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/recruitChar（WAL op=227；payload {ticketIndex,optionId}）。
    Rlv2RecruitChar {
        uid: String,
        now: i64,
        ticket_index: String,
        option_id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/closeRecruitTicket（WAL op=228；payload {id}）。
    Rlv2CloseRecruitTicket {
        uid: String,
        now: i64,
        id: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/diceChoice（WAL op=229；payload {choice}）。
    Rlv2DiceChoice {
        uid: String,
        now: i64,
        choice: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/gameSettle（阶段 2；WAL op=230，payload 空）。
    /// 结算响应需强制下发 current 全量与 outer.<theme> 五节，故不同于普通 delta 端点。
    Rlv2GameSettle {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/shopAction（WAL op=232；buyGoods/leaveShop 也适配到本请求）。
    Rlv2ShopAction {
        uid: String,
        now: i64,
        buy: Vec<String>,
        recycle: Vec<String>,
        leave: bool,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/refreshShop（WAL op=233）。
    Rlv2RefreshShop {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/bankPut（WAL op=253）。
    Rlv2BankPut {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/bankWithdraw（WAL op=254；旧版可带 count，2.7.91 空体）。
    Rlv2BankWithdraw {
        uid: String,
        now: i64,
        count: Option<i64>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/confirmTraderReturn（WAL op=255）。
    Rlv2ConfirmTraderReturn {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/shopBattleStart（WAL op=256）。
    Rlv2ShopBattleStart {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/readEndingChange（WAL op=257）。
    Rlv2ReadEndingChange {
        uid: String,
        now: i64,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/setPinned（WAL op=258；id=None 表示取消置顶）。
    Rlv2SetPinned {
        uid: String,
        now: i64,
        id: Option<String>,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/chooseInitialExploreTool（WAL op=259；payload {select}）。
    Rlv2ChooseInitialExploreTool {
        uid: String,
        now: i64,
        select: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/confirmZoneReward（WAL op=260；payload {itemType}）。
    Rlv2ConfirmZoneReward {
        uid: String,
        now: i64,
        item_type: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// /rlv2/rerollNode（WAL op=261；payload {nodeIndex}）。
    Rlv2RerollNode {
        uid: String,
        now: i64,
        node_index: String,
        reply: oneshot::Sender<ShardResult>,
    },
    /// 形艺特辑业务与缩略图读取不推进无关周期。
    GalleryCommand { uid: String, now: i64, action: String, args: serde_json::Value, thumbnail: Option<String>, origin: String, reply: oneshot::Sender<ShardResult> },
    GalleryThumbnail { uid: String, leaf_id: String, version: i64, reply: oneshot::Sender<ShardResult> },
    /// 优雅关停：写最终快照、关闭日志后退出线程。
    Shutdown { reply: std::sync::mpsc::Sender<()> },
}

impl ShardRequest {
    /// 普通玩家请求的业务时钟；无业务时间的请求不推进周期。
    /// 穷尽匹配确保新增请求必须显式选择周期策略。
    fn mission_period_context(&self) -> Option<(&str, i64)> {
        match self {
            Self::SyncData { uid, ts: now, .. }
            | Self::SyncStatus { uid, ts: now, .. }
            | Self::SyncPushMessage { uid, ts: now, .. }
            | Self::BuildingSync { uid, ts: now, .. }
            | Self::EditNameCard { uid, now, .. }
            | Self::SettleManufacture { uid, now, .. }
            | Self::AssignChar { uid, now, .. }
            | Self::BatchChangeWorkChar { uid, now, .. }
            | Self::BatchRestChar { uid, now, .. }
            | Self::UseOnePresetQueue { uid, now, .. }
            | Self::AddPresetQueue { uid, now, .. }
            | Self::DeletePresetQueue { uid, now, .. }
            | Self::EditPresetQueue { uid, now, .. }
            | Self::ChangeManufactureSolution { uid, now, .. }
            | Self::BuildRoom { uid, now, .. }
            | Self::UpgradeRoom { uid, now, .. }
            | Self::CompleteUpgradeRoom { uid, now, .. }
            | Self::DegradeRoom { uid, now, .. }
            | Self::ChangeBgm { uid, now, .. }
            | Self::SetBuildingAssist { uid, now, .. }
            | Self::BuyLabor { uid, now, .. }
            | Self::SetPrivateDormOwner { uid, now, .. }
            | Self::CleanRoomSlot { uid, now, .. }
            | Self::UseItem { uid, now, .. }
            | Self::WorkshopSynthesis { uid, now, .. }
            | Self::SettleSale { uid, now, .. }
            | Self::DeliveryOrder { uid, now, .. }
            | Self::DeliveryBatchOrder { uid, now, .. }
            | Self::AccelerateOrder { uid, now, .. }
            | Self::Clue { uid, now, .. }
            | Self::GainIntimacy { uid, now, .. }
            | Self::GainAllIntimacy { uid, now, .. }
            | Self::GainAssistIntimacy { uid, now, .. }
            | Self::ConfirmPrivateDormIntimacy { uid, now, .. }
            | Self::GetAssistReport { uid, now, .. }
            | Self::UpgradeDiyLevel { uid, now, .. }
            | Self::ChangeStrategy { uid, now, .. }
            | Self::ChangeSaleSolution { uid, now, .. }
            | Self::DeleteOrder { uid, now, .. }
            | Self::WorkshopDecomposition { uid, now, .. }
            | Self::ChangePresetName { uid, now, .. }
            | Self::SaveDiyPresetSolution { uid, now, .. }
            | Self::ChangeDiySolution { uid, now, .. }
            | Self::EditLockQueue { uid, now, .. }
            | Self::AccelerateSolution { uid, now, .. }
            | Self::UpgradeSpecialization { uid, now, .. }
            | Self::CompleteUpgradeSpecialization { uid, now, .. }
            | Self::SetPushFlag { uid, now, .. }
            | Self::VisitBuilding { uid, now, .. }
            | Self::SetAssistCharList { uid, now, .. }
            | Self::SetCardShowMedal { uid, now, .. }
            | Self::ReceiveSocialPoint { uid, now, .. }
            | Self::ChangeSecretary { uid, now, .. }
            | Self::ChangeAvatar { uid, now, .. }
            | Self::ChangeResume { uid, now, .. }
            | Self::BindNickName { uid, now, .. }
            | Self::UseRenameCard { uid, now, .. }
            | Self::BuyAp { uid, now, .. }
            | Self::ExchangeDiamondShard { uid, now, .. }
            | Self::UseItems { uid, now, .. }
            | Self::ConfirmMission { uid, now, .. }
            | Self::ConfirmMissionList { uid, now, .. }
            | Self::AutoConfirmMissions { uid, now, .. }
            | Self::ConfirmMissionGroup { uid, now, .. }
            | Self::ConfirmMultiGroupMissionList { uid, now, .. }
            | Self::ExchangeMissionRewards { uid, now, .. }
            | Self::SetDefaultSkill { uid, now, .. }
            | Self::UpgradeSkill { uid, now, .. }
            | Self::ChangeCharSkin { uid, now, .. }
            | Self::ChangeCharTemplate { uid, now, .. }
            | Self::ChangeSkinSpState { uid, now, .. }
            | Self::BoostPotential { uid, now, .. }
            | Self::SetCharVoiceLan { uid, now, .. }
            | Self::BatchSetCharVoiceLan { uid, now, .. }
            | Self::ChangeMarkStar { uid, now, .. }
            | Self::UpgradeChar { uid, now, .. }
            | Self::EvolveChar { uid, now, .. }
            | Self::EvolveCharUseItem { uid, now, .. }
            | Self::UpgradeCharLevelMaxUseItem { uid, now, .. }
            | Self::UpgradeSpecializedSkillUseItem { uid, now, .. }
            | Self::SetEquipment { uid, now, .. }
            | Self::UnlockEquipment { uid, now, .. }
            | Self::UpgradeEquipment { uid, now, .. }
            | Self::SetHomeTheme { uid, now, .. }
            | Self::SetBackground { uid, now, .. }
            | Self::SetLowPower { uid, now, .. }
            | Self::NpcAudioChangeLan { uid, now, .. }
            | Self::CharRotationSetCurrent { uid, now, .. }
            | Self::CharRotationCreatePreset { uid, now, .. }
            | Self::CharRotationDeletePreset { uid, now, .. }
            | Self::CharRotationUpdatePreset { uid, now, .. }
            | Self::MailGrantItems { uid, now, .. }
            | Self::MailMeta { uid, now, .. }
            | Self::MailList { uid, now, .. }
            | Self::MailReceive { uid, now, .. }
            | Self::MailReceiveAll { uid, now, .. }
            | Self::MailRemoveAll { uid, now, .. }
            | Self::SquadFormation { uid, now, .. }
            | Self::ChangeSquadName { uid, now, .. }
            | Self::UnlockHideStage { uid, now, .. }
            | Self::EditStageSixStarTag { uid, now, .. }
            | Self::ConfirmSixStarReward { uid, now, .. }
            | Self::FinishStoryStage { uid, now, .. }
            | Self::GetMainlineCache { uid, now, .. }
            | Self::GetCowLevelReward { uid, now, .. }
            | Self::GetMainlineRecordRewards { uid, now, .. }
            | Self::Reslock { uid, now, .. }
            | Self::MedalReward { uid, now, .. }
            | Self::CheckIn { uid, now, .. }
            | Self::UserRecvLongTermCheckInReward { uid, now, .. }
            | Self::CgAddCollection { uid, now, .. }
            | Self::CgRemoveCollection { uid, now, .. }
            | Self::MainlineClueUnlock { uid, now, .. }
            | Self::MainlineClueRead { uid, now, .. }
            | Self::MainlineClueRewards { uid, now, .. }
            | Self::PinSpecialOperator { uid, now, .. }
            | Self::TeamCollectionReward { uid, now, .. }
            | Self::StoryReviewMarkAcceKnown { uid, now, .. }
            | Self::StoryReviewRead { uid, now, .. }
            | Self::StoryReviewUnlock { uid, now, .. }
            | Self::StoryReviewRewardGroup { uid, now, .. }
            | Self::StoryReviewTrailReward { uid, now, .. }
            | Self::FinishStory { uid, now, .. }
            | Self::SpCharMissionReward { uid, now, .. }
            | Self::AddonStoryUnlock { uid, now, .. }
            | Self::RecruitSync { uid, now, .. }
            | Self::RecruitCancel { uid, now, .. }
            | Self::RecruitBuySlot { uid, now, .. }
            | Self::RecruitNormal { uid, now, .. }
            | Self::RecruitBoost { uid, now, .. }
            | Self::RecruitFinish { uid, now, .. }
            | Self::RecruitRefreshTags { uid, now, .. }
            | Self::RetroUnlockBlock { uid, now, .. }
            | Self::RetroTrailReward { uid, now, .. }
            | Self::RetroPassReward { uid, now, .. }
            | Self::CampaignBreakReward { uid, now, .. }
            | Self::CampaignExMissionReward { uid, now, .. }
            | Self::CampaignBattleSweep { uid, now, .. }
            | Self::CampaignV2BattleStart { uid, now, .. }
            | Self::CampaignV2BattleFinish { uid, now, .. }
            | Self::QuestBattleStart { uid, now, .. }
            | Self::QuestBattleFinish { uid, now, .. }
            | Self::CharBuildAddonBattleStart { uid, now, .. }
            | Self::CharBuildAddonBattleFinish { uid, now, .. }
            | Self::QuestSaveBattleReplay { uid, now, .. }
            | Self::ArcadeBattleStart { uid, now, .. }
            | Self::FootballBattleStart { uid, now, .. }
            | Self::ActivityChainLogInReward { uid, now, .. }
            | Self::ActivityChainLogInFinalRewards { uid, now, .. }
            | Self::ActivityOpenServerCheckInReward { uid, now, .. }
            | Self::InviteSwitchAccept { uid, now, .. }
            | Self::InviteProcess { uid, now, .. }
            | Self::TemplateTrapSetSquad { uid, now, .. }
            | Self::PerformanceStoryStart { uid, now, .. }
            | Self::AprilFoolCommand { uid, now, .. }
            | Self::VecBreakSeasonRecord { uid, now, .. }
            | Self::DepotVoucherGacha { uid, now, .. }
            | Self::DepotUseCharVoucher { uid, now, .. }
            | Self::DepotUseMaterialVoucher { uid, now, .. }
            | Self::DepotUseFullPotential { uid, now, .. }
            | Self::DepotUseOptionVoucher { uid, now, .. }
            | Self::TowerCreateGame { uid, now, .. }
            | Self::TowerInitGodCard { uid, now, .. }
            | Self::TowerInitGame { uid, now, .. }
            | Self::TowerInitCard { uid, now, .. }
            | Self::TowerBattleStart { uid, now, .. }
            | Self::TowerBattleFinish { uid, now, .. }
            | Self::TowerRecruit { uid, now, .. }
            | Self::TowerChooseSubGodCard { uid, now, .. }
            | Self::TowerSettleGame { uid, now, .. }
            | Self::TowerLayerReward { uid, now, .. }
            | Self::TowerSeasonMissionAward { uid, now, .. }
            | Self::TowerSweepGame { uid, now, .. }
            | Self::ShopList { uid, now, .. }
            | Self::ShopBuyGood { uid, now, .. }
            | Self::ShopBuyCashGood { uid, now, .. }
            | Self::ShopBuyFurniGood { uid, now, .. }
            | Self::ShopBuyFurniGroup { uid, now, .. }
            | Self::ShopBuySkinGood { uid, now, .. }
            | Self::ShopBuyGachaSkinGood { uid, now, .. }
            | Self::ShopBuyGpGood { uid, now, .. }
            | Self::ShopBuyGpGoodWithTicket { uid, now, .. }
            | Self::ShopDecomposePotential { uid, now, .. }
            | Self::ShopUseVoucherSkin { uid, now, .. }
            | Self::CrisisBattleStart { uid, now, .. }
            | Self::CrisisChallengeReward { uid, now, .. }
            | Self::CrisisBuyGoods { uid, now, .. }
            | Self::CrisisUnlockMapRank { uid, now, .. }
            | Self::CrisisUnlockRune { uid, now, .. }
            | Self::CrisisV2BattleStart { uid, now, .. }
            | Self::CrisisV2BattleFinish { uid, now, .. }
            | Self::CrisisV2BuyGood { uid, now, .. }
            | Self::CrisisV2ConfirmMissions { uid, now, .. }
            | Self::GachaAdvanced { uid, now, .. }
            | Self::GachaTenAdvanced { uid, now, .. }
            | Self::GachaChoosePoolUp { uid, now, .. }
            | Self::GachaFreeChar { uid, now, .. }
            | Self::RecalRuneBattleStart { uid, now, .. }
            | Self::RecalRuneBattleFinish { uid, now, .. }
            | Self::RecalRuneSeasonReward { uid, now, .. }
            | Self::TemplateShopGetGoodList { uid, now, .. }
            | Self::TemplateShopBuyGood { uid, now, .. }
            | Self::PayGetUnconfirmedOrderIdList { uid, now, .. }
            | Self::PayCreateOrder { uid, now, .. }
            | Self::PayConfirmOrder { uid, now, .. }
            | Self::TrainingGroundBattleStart { uid, now, .. }
            | Self::TrainingGroundBattleFinish { uid, now, .. }
            | Self::VecBreakChangeBuff { uid, now, .. }
            | Self::VecBreakSetDefend { uid, now, .. }
            | Self::VecBreakDefendStart { uid, now, .. }
            | Self::VecBreakDefendFinish { uid, now, .. }
            | Self::VecBreakOffenseStart { uid, now, .. }
            | Self::VecBreakOffenseFinish { uid, now, .. }
            | Self::Rlv2CreateGame { uid, now, .. }
            | Self::Rlv2ChooseInitialRelic { uid, now, .. }
            | Self::Rlv2ChooseInitialRecruitSet { uid, now, .. }
            | Self::Rlv2GiveUpGame { uid, now, .. }
            | Self::Rlv2FinishEvent { uid, now, .. }
            | Self::Rlv2ConfirmPredict { uid, now, .. }
            | Self::Rlv2MoveAndBattleStart { uid, now, .. }
            | Self::Rlv2BattleFinish { uid, now, .. }
            | Self::Rlv2ChooseBattleReward { uid, now, .. }
            | Self::Rlv2FinishBattleReward { uid, now, .. }
            | Self::Rlv2MoveTo { uid, now, .. }
            | Self::Rlv2SelectChoice { uid, now, .. }
            | Self::Rlv2ActiveRecruitTicket { uid, now, .. }
            | Self::Rlv2RecruitChar { uid, now, .. }
            | Self::Rlv2CloseRecruitTicket { uid, now, .. }
            | Self::Rlv2DiceChoice { uid, now, .. }
            | Self::Rlv2GameSettle { uid, now, .. }
            | Self::Rlv2ShopAction { uid, now, .. }
            | Self::Rlv2RefreshShop { uid, now, .. }
            | Self::Rlv2BankPut { uid, now, .. }
            | Self::Rlv2BankWithdraw { uid, now, .. }
            | Self::Rlv2ConfirmTraderReturn { uid, now, .. }
            | Self::Rlv2ShopBattleStart { uid, now, .. }
            | Self::Rlv2ReadEndingChange { uid, now, .. }
            | Self::Rlv2SetPinned { uid, now, .. }
            | Self::Rlv2ChooseInitialExploreTool { uid, now, .. }
            | Self::Rlv2ConfirmZoneReward { uid, now, .. }
            | Self::Rlv2RerollNode { uid, now, .. } => Some((uid.as_str(), *now)),
            Self::GalleryCommand { .. }
            | Self::GalleryThumbnail { .. }
            | Self::GetThumbnailUrl { .. }
            | Self::SocialPlayerIds { .. }
            | Self::SocialRead { .. }
            | Self::SocialCommand { .. }
            | Self::SocialProfile { .. }
            | Self::MessageBoardSnapshot { .. }
            | Self::LockChar { .. }
            | Self::SellChar { .. }
            | Self::QuestCharProfessions { .. }
            | Self::MedalSetCustomData { .. }
            | Self::QuestGetBattleReplay { .. }
            | Self::ArcadeBattleFinish { .. }
            | Self::FootballBattleFinish { .. }
            | Self::MailCollectionSnapshot { .. }
            | Self::DepotVoucherDetail { .. }
            | Self::DepotCharGachaInfo { .. }
            | Self::DepotMaterialInfo { .. }
            | Self::ShopPurchaseState { .. }
            | Self::ShopCashPurchaseResult { .. }
            | Self::ShopCheckForbidden { .. }
            | Self::CrisisGetInfo { .. }
            | Self::CrisisBattleFinish { .. }
            | Self::CrisisGetGoodList { .. }
            | Self::CrisisGetAllItems { .. }
            | Self::CrisisV2GetInfo { .. }
            | Self::CrisisV2GetSnapshot { .. }
            | Self::CrisisV2GetGoodList { .. }
            | Self::GachaPoolDetail { .. }
            // 历史归档独立于普通任务、社交和跨日刷新；拒绝请求也不能推进这些状态。
            | Self::RuneArchiveBattleStart { .. }
            | Self::RuneArchiveBattleFinish { .. }
            | Self::CgGetCollection { .. }
            | Self::Shutdown { .. } => None,
        }
    }
}

/// 会客室/线索的单个操作（一个 WAL op 覆盖 11 个线索端点，payload 里带 op + 参数）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClueOp {
    /// getDailyClue：领取当日线索。
    Daily,
    /// sendClue：把指定线索送给好友。
    Send { clue_id: String, friend_id: String },
    /// sendClueAuto：自动送出库存里的第一张线索。
    SendAuto,
    /// receiveClueToStock：把好友线索收进自有库存。
    Receive { clue_ids: Vec<String> },
    /// putClueToTheBoard：把线索放上留言板。
    PutBoard { clue_id: String },
    /// putClueToTheBoardAuto：自动上板全部可上线索。
    PutBoardAuto,
    /// takeClueFromBoard：按阵营从留言板取回线索。
    TakeBoard { ty: String },
    /// deleteOwnClue：回收自有线索。
    DeleteOwn { clue_id: String },
    /// deleteReceiveClue：删除接收到的线索。
    DeleteReceive { clue_id: String },
    /// getClueBox：查看线索盒（先清理过期线索）。
    Box,
    /// getMeetingroomReward：领取会客室信用点奖励。
    MeetingReward,
    /// getMessageBoardContent：读取留言板内容并推进 lastShowTs。
    BoardContent,
    /// confirmMessageBoardReward：领取上周留言板社交点。
    ConfirmBoardReward,
    /// startInfoShare：推进情报分享会话 + 会客室干员 AP 累积。
    StartInfoShare,
    /// getInfoShareReward：推进会话 + 按好友访客数累积主动信用（socialReward.search）。
    InfoShareReward { friend_count: i64 },
}

impl ClueOp {
    /// WAL payload（{"op":..., 参数 camelCase}），重放按同一形状反解。
    fn to_payload(&self) -> Vec<u8> {
        let value = match self {
            Self::Daily => serde_json::json!({ "op": "daily" }),
            Self::Send { clue_id, friend_id } => serde_json::json!({
                "op": "send",
                "clueId": clue_id,
                "friendId": friend_id,
            }),
            Self::SendAuto => serde_json::json!({ "op": "sendAuto" }),
            Self::Receive { clue_ids } => serde_json::json!({
                "op": "receive",
                "clueIds": clue_ids,
            }),
            Self::PutBoard { clue_id } => serde_json::json!({
                "op": "putBoard",
                "clueId": clue_id,
            }),
            Self::PutBoardAuto => serde_json::json!({ "op": "putBoardAuto" }),
            Self::TakeBoard { ty } => serde_json::json!({ "op": "takeBoard", "ty": ty }),
            Self::DeleteOwn { clue_id } => serde_json::json!({
                "op": "deleteOwn",
                "clueId": clue_id,
            }),
            Self::DeleteReceive { clue_id } => serde_json::json!({
                "op": "deleteReceive",
                "clueId": clue_id,
            }),
            Self::Box => serde_json::json!({ "op": "box" }),
            Self::MeetingReward => serde_json::json!({ "op": "meetingReward" }),
            Self::BoardContent => serde_json::json!({ "op": "messageBoardContent" }),
            Self::ConfirmBoardReward => serde_json::json!({ "op": "confirmBoardReward" }),
            Self::StartInfoShare => serde_json::json!({ "op": "startInfoShare" }),
            Self::InfoShareReward { friend_count } => serde_json::json!({
                "op": "infoShareReward",
                "friendCount": friend_count,
            }),
        };
        serde_json::to_vec(&value).unwrap_or_default()
    }

    /// 从 WAL payload 反解（缺字段 → None，重放时跳过这条记录）。
    fn from_payload(payload: &serde_json::Value) -> Option<Self> {
        let text = |key: &str| {
            payload
                .get(key)
                .and_then(|v| v.as_str())
                .map(str::to_string)
        };
        match payload.get("op").and_then(|v| v.as_str())? {
            "daily" => Some(Self::Daily),
            "send" => Some(Self::Send {
                clue_id: text("clueId")?,
                friend_id: text("friendId")?,
            }),
            "sendAuto" => Some(Self::SendAuto),
            "receive" => Some(Self::Receive {
                clue_ids: payload
                    .get("clueIds")
                    .and_then(|v| v.as_array())
                    .map(|list| {
                        list.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default(),
            }),
            "putBoard" => Some(Self::PutBoard {
                clue_id: text("clueId")?,
            }),
            "putBoardAuto" => Some(Self::PutBoardAuto),
            "takeBoard" => Some(Self::TakeBoard { ty: text("ty")? }),
            "deleteOwn" => Some(Self::DeleteOwn {
                clue_id: text("clueId")?,
            }),
            "deleteReceive" => Some(Self::DeleteReceive {
                clue_id: text("clueId")?,
            }),
            "box" => Some(Self::Box),
            "meetingReward" => Some(Self::MeetingReward),
            "messageBoardContent" => Some(Self::BoardContent),
            "confirmBoardReward" => Some(Self::ConfirmBoardReward),
            "startInfoShare" => Some(Self::StartInfoShare),
            "infoShareReward" => Some(Self::InfoShareReward {
                friend_count: payload.get("friendCount").and_then(|v| v.as_i64())?,
            }),
            _ => None,
        }
    }
}

pub struct ShardHandle {
    pub id: usize,
    tx: SyncSender<ShardRequest>,
}

impl ShardHandle {
    pub fn send(&self, req: ShardRequest) -> Result<()> {
        self.tx
            .send(req)
            .map_err(|_| anyhow::anyhow!("shard {} is gone", self.id))
    }
}

// ---------------------------------------------------------------------------
// 管理面只读控制通道（docs/gui-design.md 约束 3：读 = 分片控制通道）
//
// 每条分片除玩家请求通道外，另有一条小深度的有界控制队列。管理线程不持有玩家
// 状态指针，只把 ControlRequest 投进来，由分片线程在玩家请求的空隙里执行。
// 控制命令全部只读；失败只影响该条回包，不会改变分片状态或中断分片循环。
// ---------------------------------------------------------------------------

/// 管理面读命令入口。
pub enum ControlRequest {
    /// 分片概要：玩家数、容量、持久化状态与 WAL 字节数。
    Stats {
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    /// 列出当前驻留内存的玩家 uid；不会为了列表去物化新玩家。
    ListPlayers {
        limit: usize,
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    /// 单个玩家的版本号与分区键（Phase 1 允许按需物化）。
    PlayerMeta {
        uid: String,
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    /// 读单个分区的完整 JSON 字节（上限 1 MiB）。
    ReadPartition {
        uid: String,
        key: String,
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
    /// 健康探针：确认分片线程仍在转。
    Ping {
        reply: tokio::sync::oneshot::Sender<ControlResult>,
    },
}

/// 管理面读命令的成功回包。
pub enum ControlReply {
    Pong,
    Stats(ControlStats),
    Players(Vec<ControlPlayer>),
    PlayerMeta(Option<ControlPlayerMeta>),
    Partition(Option<Vec<u8>>),
}

/// 控制命令结果（错误只回给管理面，不影响分片）。
pub type ControlResult = std::result::Result<ControlReply, ControlError>;

/// 分片概要快照（按控制命令执行时点取值）。
#[derive(Debug, Clone)]
pub struct ControlStats {
    pub players: usize,
    pub max_players: usize,
    pub store_ok: bool,
    pub wal_bytes: u64,
    pub log_dir: Option<String>,
}

/// 玩家列表项。
#[derive(Debug, Clone)]
pub struct ControlPlayer {
    pub uid: String,
}

/// 玩家元信息：状态版本 + 分区键（不含分区内容）。
#[derive(Debug, Clone)]
pub struct ControlPlayerMeta {
    pub uid: String,
    pub version: u64,
    pub partitions: Vec<String>,
}

/// 控制命令错误：管理面据此区分 4xx（参数非法）与 5xx（分片内部失败）。
#[derive(Debug, Clone)]
pub struct ControlError {
    message: String,
}

impl ControlError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ControlError {}

/// 单个分片的控制通道句柄（克隆安全，可跨管理面线程持有）。
#[derive(Clone)]
pub struct ControlHandle {
    pub id: usize,
    tx: std::sync::mpsc::SyncSender<ControlRequest>,
}

impl ControlHandle {
    /// 投递一条控制命令。队列深度 32，满时阻塞：调用方（管理面）需自行加超时，
    /// 不能用无界等待拖住自己的响应线程。
    pub fn send(&self, req: ControlRequest) -> std::result::Result<(), String> {
        self.tx
            .send(req)
            .map_err(|_| format!("shard {} control channel is gone", self.id))
    }
}

/// 分片路由表（uid → 分片）。
pub struct ShardRouter {
    handles: Vec<ShardHandle>,
    /// 每条分片的管理面控制通道（与玩家请求通道彼此独立）。
    controls: Vec<ControlHandle>,
    shards: usize,
    joins: Mutex<Vec<Option<JoinHandle<()>>>>,
}

impl ShardRouter {
    /// 启动 N 个分片；每个分片维护自己的玩家 map 与持久化目录。
    pub fn spawn(shards: usize, seed: PlayerSeed, options: ShardOptions) -> Result<Self> {
        let shards = shards.max(1);
        // 启动前验证种子可加载，避免运行期才暴露坏存档。
        seed.load().context("validate player seed")?;
        // 静态配置统一从配置库（data/config.redb）读取；外置 JSON 只是首次导入来源。
        let config_store = options.config.clone();
        let load_blobs = |prefix: &str| -> dtnext_rules::MemorySource {
            let mut source = dtnext_rules::MemorySource::new();
            let Some(store) = config_store.as_ref() else {
                return source;
            };
            match store.config_keys(prefix) {
                Ok(keys) => {
                    for key in keys {
                        match store.config_get(&key) {
                            Ok(Some(bytes)) => {
                                if let Some(name) = key.strip_prefix(prefix) {
                                    source.insert(name.to_string(), bytes);
                                }
                            }
                            Ok(None) => {}
                            Err(err) => {
                                tracing::warn!(key = %key, error = %err, "read config row failed")
                            }
                        }
                    }
                }
                Err(err) => tracing::warn!(prefix, error = %err, "list config keys failed"),
            }
            source
        };
        let shop_source = load_blobs("shop/");
        let depot_source = load_blobs("depot/");
        // 凭证表只读，一次性加载后各分片共享（缺失/非法 -> 干员凭证池禁用，其余凭证照常）。
        let voucher = match depot_source.blob("voucher.json") {
            Some(bytes) => match dtnext_rules::VoucherTable::from_json(&bytes) {
                Ok(table) => {
                    tracing::info!(entries = table.len(), "voucher table loaded (config db)");
                    Some(Arc::new(table))
                }
                Err(err) => {
                    tracing::warn!(
                        error = %err,
                        "voucher table invalid; char voucher pools disabled"
                    );
                    None
                }
            },
            None => None,
        };
        let shop = match dtnext_rules::ShopTables::from_source(&shop_source) {
            Ok(tables) => {
                tracing::info!(
                    loaded = tables.loaded_lists(),
                    "shop static tables loaded (config db)"
                );
                Some(Arc::new(tables))
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "shop static tables invalid; shop lists disabled"
                );
                None
            }
        };
        let template_shop = match dtnext_rules::TemplateShopTables::from_source(&shop_source) {
            Ok(tables) => {
                tracing::info!(
                    shops = tables.shop_count(),
                    "template shop static table loaded (config db)"
                );
                Some(Arc::new(tables))
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "template shop static table missing; templateShop endpoints degraded"
                );
                None
            }
        };
        let pay = match dtnext_rules::PayTables::from_source(&shop_source) {
            Ok(tables) => {
                tracing::info!(
                    products = tables.product_count(),
                    "pay product table loaded (config db)"
                );
                Some(Arc::new(tables))
            }
            Err(err) => {
                tracing::warn!(
                    error = %err,
                    "pay product table missing; pay endpoints degraded"
                );
                None
            }
        };
        let crisis = if config_store.is_some() {
            let v1_source = load_blobs("crisis/");
            let v2_source = load_blobs("crisisV2/");
            let tables = dtnext_rules::CrisisTables::from_source(
                &v1_source,
                &v2_source,
                &options.crisis_v1_season,
                &options.crisis_v2_season,
            );
            tracing::info!(
                v1_loaded = tables.v1_data().is_some(),
                v2_loaded = tables.v2_info().is_some(),
                v1_season = %tables.v1_season,
                v2_season = %tables.v2_season,
                "crisis static tables loaded (config db)"
            );
            Some(Arc::new(tables))
        } else {
            None
        };
        let rune_archive = Arc::new(dtnext_rules::rune::Tables::bundled(options.rune_archive_day)?);
        let gacha = match (options.package.as_deref(), config_store.as_ref()) {
            (Some(package), Some(store)) => {
                let detail = match store.config_get("gacha/gacha_detail_table.json") {
                    Ok(Some(bytes)) => serde_json::from_slice::<serde_json::Value>(&bytes).ok(),
                    Ok(None) => None,
                    Err(err) => {
                        tracing::warn!(error = %err, "read gacha detail row failed");
                        None
                    }
                };
                let tables = dtnext_rules::GachaTables::load_with_detail(package, detail.as_ref());
                tracing::info!(
                    pools = tables.pool_count(),
                    details = tables.detail_count(),
                    "gacha static tables loaded (config db)"
                );
                Some(Arc::new(tables))
            }
            _ => None,
        };
        let recal_rune = Arc::new(
            options
                .package
                .as_deref()
                .map(dtnext_rules::RecalRuneTables::load)
                .unwrap_or_default(),
        );
        if recal_rune.season_count() > 0 {
            tracing::info!(
                seasons = recal_rune.season_count(),
                "recalRune static tables loaded"
            );
        }
        let training_ground = Arc::new(
            options
                .package
                .as_deref()
                .map(dtnext_rules::TrainingGroundTables::load)
                .unwrap_or_default(),
        );
        if training_ground.stage_count() > 0 {
            tracing::info!(
                stages = training_ground.stage_count(),
                reward = training_ground
                    .reward()
                    .map(|item| item.id.as_str())
                    .unwrap_or(""),
                "trainingGround static tables loaded"
            );
        }
        let mail_seed =
            match config_store
                .as_ref()
                .and_then(|store| match store.config_get("mail/seed.json") {
                    Ok(bytes) => bytes,
                    Err(err) => {
                        tracing::warn!(error = %err, "read mail seed row failed");
                        None
                    }
                }) {
                Some(bytes) => match dtnext_mail::load_seed_bytes(&bytes) {
                    Ok(seed) => {
                        tracing::info!(
                            templates = seed.len(),
                            "mail seed templates loaded (config db)"
                        );
                        seed
                    }
                    Err(err) => {
                        tracing::warn!(error = %err, "mail seed row invalid; no seed mail");
                        Vec::new()
                    }
                },
                None => Vec::new(),
            };
        let mail_legacy_path = options.mail_legacy_path.clone();
        let mut handles = Vec::with_capacity(shards);
        let mut controls = Vec::with_capacity(shards);
        let mut joins = Vec::with_capacity(shards);
        for id in 0..shards {
            let (tx, rx) = sync_channel(1024);
            // 管理面读通道：与玩家请求通道相互独立的小深度有界队列（深度 32）。
            // 控制命令积压时只阻塞管理面，不给玩家热路径增加等待。
            let (ctx_tx, ctx_rx) = sync_channel::<ControlRequest>(32);
            let seed = seed.clone();
            let log_dir = options.log_dir.clone();
            let package = options.package.clone();
            let voucher = voucher.clone();
            let shop = shop.clone();
            let template_shop = template_shop.clone();
            let crisis = crisis.clone();
            let rune_archive = rune_archive.clone();
            let gacha = gacha.clone();
            let pay = pay.clone();
            let pay_orders_path = options.pay_orders_path.clone();
            let mail_seed = mail_seed.clone();
            let mail_legacy_path = mail_legacy_path.clone();
            let recal_rune = recal_rune.clone();
            let training_ground = training_ground.clone();
            let shop_free_cash = options.shop_free_cash;
            let max_players = options.max_players_per_shard.max(1);
            let snapshot_interval_ms = options.snapshot_interval_ms;
            let specialization_time_zero = options.specialization_time_zero;
            let join = std::thread::Builder::new()
                .name(format!("shard-{id}"))
                .spawn(move || {
                    run_shard(
                        id,
                        seed,
                        rx,
                        ctx_rx,
                        log_dir,
                        package,
                        voucher,
                        shop,
                        template_shop,
                        crisis,
                        rune_archive,
                        gacha,
                        pay,
                        pay_orders_path,
                        mail_seed,
                        mail_legacy_path,
                        recal_rune,
                        shop_free_cash,
                        training_ground,
                        max_players,
                        snapshot_interval_ms,
                        specialization_time_zero,
                    )
                })
                .with_context(|| format!("spawn shard {id}"))?;
            handles.push(ShardHandle { id, tx });
            controls.push(ControlHandle { id, tx: ctx_tx });
            joins.push(Some(join));
        }
        Ok(Self {
            handles,
            controls,
            shards,
            joins: Mutex::new(joins),
        })
    }

    pub fn len(&self) -> usize {
        self.shards
    }

    pub fn is_empty(&self) -> bool {
        self.shards == 0
    }

    /// 按 uid 选分片。
    pub fn handle_for(&self, uid: &str) -> &ShardHandle {
        &self.handles[shard_id_for(uid, self.shards)]
    }

    /// 只读广播查询使用，调用方负责以分片索引遍历。
    pub fn handle_at(&self, index: usize) -> Option<&ShardHandle> {
        self.handles.get(index)
    }

    /// 管理面用：每条分片一个控制句柄（克隆后可跨线程持有）。
    pub fn control_handles(&self) -> Vec<ControlHandle> {
        self.controls.clone()
    }

    /// 按 uid 选分片索引（管理面把玩家详情路由到对应分片用）。
    pub fn shard_id_for(&self, uid: &str) -> usize {
        shard_id_for(uid, self.shards)
    }

    /// 优雅关停：每片写最终快照并等线程退出。
    pub fn shutdown(&self) {
        for handle in &self.handles {
            let (tx, rx) = std::sync::mpsc::channel();
            if handle.send(ShardRequest::Shutdown { reply: tx }).is_ok() {
                let _ = rx.recv_timeout(Duration::from_secs(30));
            }
        }
        self.join_threads();
    }

    fn join_threads(&self) {
        let joins = {
            let mut guard = self
                .joins
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *guard)
        };
        for join in joins.into_iter().flatten() {
            let _ = join.join();
        }
    }
}

impl Drop for ShardRouter {
    fn drop(&mut self) {
        // 通道关闭 → 分片线程退出；这里不写最终快照（等同进程崩溃语义）。
        self.handles.clear();
        self.join_threads();
    }
}

fn shard_id_for(uid: &str, shards: usize) -> usize {
    let mut hasher = DefaultHasher::new();
    uid.hash(&mut hasher);
    (hasher.finish() as usize) % shards
}

/// 8 个同构商店购买对应的 WAL op；其它商店没有该端点。
fn shop_buy_op(kind: dtnext_rules::ShopListKind) -> Option<u16> {
    use dtnext_rules::ShopListKind as K;
    Some(match kind {
        K::Low => OP_SHOP_BUY_LOW_GOOD,
        K::High => OP_SHOP_BUY_HIGH_GOOD,
        K::Classic => OP_SHOP_BUY_CLASSIC_GOOD,
        K::Extra => OP_SHOP_BUY_EXTRA_GOOD,
        K::Lmtgs => OP_SHOP_BUY_LMTGS_GOOD,
        K::Epgs => OP_SHOP_BUY_EPGS_GOOD,
        K::Rep => OP_SHOP_BUY_REP_GOOD,
        K::Social => OP_SHOP_BUY_SOCIAL_GOOD,
        _ => return None,
    })
}

fn run_shard(
    id: usize,
    seed: PlayerSeed,
    rx: Receiver<ShardRequest>,
    ctx_rx: Receiver<ControlRequest>,
    log_dir: Option<PathBuf>,
    package: Option<Arc<Package>>,
    voucher: Option<Arc<dtnext_rules::VoucherTable>>,
    shop: Option<Arc<dtnext_rules::ShopTables>>,
    template_shop: Option<Arc<dtnext_rules::TemplateShopTables>>,
    crisis: Option<Arc<dtnext_rules::CrisisTables>>,
    rune_archive: Arc<dtnext_rules::rune::Tables>,
    gacha: Option<Arc<dtnext_rules::GachaTables>>,
    pay: Option<Arc<dtnext_rules::PayTables>>,
    pay_orders_path: Option<PathBuf>,
    mail_seed: Vec<MailTemplate>,
    mail_legacy_path: Option<PathBuf>,
    recal_rune: Arc<dtnext_rules::RecalRuneTables>,
    shop_free_cash: bool,
    training_ground: Arc<dtnext_rules::TrainingGroundTables>,

    max_players: usize,
    snapshot_interval_ms: u64,
    specialization_time_zero: bool,
) {
    let mut worker = ShardWorker::new(
        seed,
        package,
        voucher,
        shop,
        template_shop,
        crisis,
        rune_archive,
        gacha,
        pay,
        pay_orders_path,
        mail_seed,
        mail_legacy_path,
        recal_rune,
        shop_free_cash,
        training_ground,
        max_players,
        log_dir.as_deref(),
        id,
        snapshot_interval_ms,
        specialization_time_zero,
    );
    let mut requested_shutdown = false;
    // 空闲分片也要按间隔落快照：`recv` 只在有请求时返回，若一直静默就不会触发
    // maybe_snapshot，进程被 kill -9 时状态库还停留在旧快照。用带超时的 recv 轮询。
    let poll_interval = Duration::from_millis((snapshot_interval_ms / 2).clamp(50, 1_000));
    loop {
        let req = match rx.recv_timeout(poll_interval) {
            Ok(req) => req,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                // 空闲轮询档期：先把管理面控制命令处理掉，再落快照。
                drain_control(&mut worker, &ctx_rx, 8);
                worker.maybe_snapshot();
                continue;
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        // 必须早于业务与 delta 编码：部分结算先执行后记业务 WAL，不能在 log_record 中刷新。
        if let Some((uid, now)) = req.mission_period_context() {
            if let Err(err) = worker.prepare_social_period(uid, now) {
                tracing::error!(uid,error=?err,"prepare social period failed");
                continue;
            }
            if let Err(err) = worker.prepare_mission_period(uid, now) {
                tracing::error!(uid, error = %err, "prepare mission period failed; rejecting request");
                continue;
            }
        }
        match req {
            ShardRequest::SyncData {
                uid,
                ts,
                accept_gzip,
                reply,
            } => {
                let out = worker.sync_data(&uid, ts, accept_gzip);
                let _ = reply.send(out);
            }
            ShardRequest::SyncStatus { uid, ts, reply } => {
                let out = worker.sync_status(&uid, ts);
                let _ = reply.send(out);
            }
            ShardRequest::SyncPushMessage { uid, ts, reply } => {
                let out = worker.sync_push_message(&uid, ts);
                let _ = reply.send(out);
            }
            ShardRequest::BuildingSync {
                uid,
                ts,
                accept_gzip,
                reply,
            } => {
                let out = worker.building_sync(&uid, ts, accept_gzip);
                let _ = reply.send(out);
            }
            ShardRequest::SettleManufacture {
                uid,
                now,
                room_slot_ids,
                supplement,
                reply,
            } => {
                let out = worker.settle_manufacture(&uid, now, &room_slot_ids, supplement);
                let _ = reply.send(out);
            }
            ShardRequest::AssignChar {
                uid,
                now,
                room_slot_id,
                char_inst_ids,
                reply,
            } => {
                let out = worker.assign_char(&uid, now, &room_slot_id, &char_inst_ids);
                let _ = reply.send(out);
            }
            ShardRequest::BatchChangeWorkChar {
                uid,
                now,
                room_slot_id,
                char_inst_ids,
                reply,
            } => {
                let out = worker.batch_change_work_char(
                    &uid,
                    now,
                    room_slot_id.as_deref(),
                    char_inst_ids.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::BatchRestChar {
                uid,
                now,
                char_inst_ids,
                reply,
            } => {
                let out = worker.batch_rest_char(&uid, now, char_inst_ids.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::UseOnePresetQueue {
                uid,
                now,
                room_slot_id,
                index,
                reply,
            } => {
                let out = worker.use_one_preset_queue(&uid, now, &room_slot_id, index);
                let _ = reply.send(out);
            }
            ShardRequest::AddPresetQueue {
                uid,
                now,
                room_slot_id,
                char_inst_ids,
                reply,
            } => {
                let out =
                    worker.add_preset_queue(&uid, now, &room_slot_id, char_inst_ids.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::DeletePresetQueue {
                uid,
                now,
                room_slot_id,
                index,
                reply,
            } => {
                let out = worker.delete_preset_queue(&uid, now, &room_slot_id, index);
                let _ = reply.send(out);
            }
            ShardRequest::EditPresetQueue {
                uid,
                now,
                room_slot_id,
                index,
                queue,
                reply,
            } => {
                let out =
                    worker.edit_preset_queue(&uid, now, &room_slot_id, index, queue.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::ChangeManufactureSolution {
                uid,
                now,
                room_slot_id,
                target_formula_id,
                solution_count,
                reply,
            } => {
                let out = worker.change_manufacture_solution(
                    &uid,
                    now,
                    &room_slot_id,
                    &target_formula_id,
                    solution_count,
                );
                let _ = reply.send(out);
            }
            ShardRequest::BuildRoom {
                uid,
                now,
                room_slot_id,
                room_id,
                reply,
            } => {
                let out = worker.build_room(&uid, now, &room_slot_id, &room_id);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeRoom {
                uid,
                now,
                room_slot_id,
                target_level,
                reply,
            } => {
                let out = worker.upgrade_room(&uid, now, &room_slot_id, target_level);
                let _ = reply.send(out);
            }
            ShardRequest::CompleteUpgradeRoom { uid, now, room_slot_id, target_level, reply } => {
                let out = worker.complete_upgrade_room(&uid, now, &room_slot_id, target_level);
                let _ = reply.send(out);
            }
            ShardRequest::DegradeRoom {
                uid,
                now,
                room_slot_id,
                reply,
            } => {
                let out = worker.degrade_room(&uid, now, &room_slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeBgm {
                uid,
                now,
                music_id,
                reply,
            } => {
                let out = worker.change_bgm(&uid, now, &music_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetBuildingAssist {
                uid,
                now,
                slot_type,
                char_inst_id,
                reply,
            } => {
                let out = worker.set_building_assist(&uid, now, slot_type, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::BuyLabor {
                uid,
                now,
                buy_count,
                cost_ap,
                reply,
            } => {
                let out = worker.buy_labor(&uid, now, buy_count, cost_ap);
                let _ = reply.send(out);
            }
            ShardRequest::SetPrivateDormOwner {
                uid,
                now,
                slot_id,
                char_inst_id,
                reply,
            } => {
                let out = worker.set_private_dorm_owner(&uid, now, &slot_id, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::CleanRoomSlot {
                uid,
                now,
                room_slot_id,
                reply,
            } => {
                let out = worker.clean_room_slot(&uid, now, &room_slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::UseItem {
                uid,
                now,
                item_id,
                inst_id,
                count,
                reply,
            } => {
                let out = worker.use_item(&uid, now, &item_id, inst_id.as_deref(), count);
                let _ = reply.send(out);
            }
            ShardRequest::WorkshopSynthesis {
                uid,
                now,
                formula_id,
                times,
                reply,
            } => {
                let out = worker.workshop_synthesis(&uid, now, &formula_id, times);
                let _ = reply.send(out);
            }
            ShardRequest::SettleSale {
                uid,
                now,
                room_slot_ids,
                reply,
            } => {
                let out = worker.settle_sale(&uid, now, &room_slot_ids);
                let _ = reply.send(out);
            }
            ShardRequest::DeliveryOrder {
                uid,
                now,
                slot_id,
                order_id,
                reply,
            } => {
                let out = worker.delivery_order(&uid, now, &slot_id, order_id);
                let _ = reply.send(out);
            }
            ShardRequest::DeliveryBatchOrder {
                uid,
                now,
                slot_list,
                reply,
            } => {
                let out = worker.delivery_batch_order(&uid, now, &slot_list);
                let _ = reply.send(out);
            }
            ShardRequest::AccelerateOrder {
                uid,
                now,
                slot_id,
                order_id,
                cost,
                reply,
            } => {
                let out = worker.accelerate_order(&uid, now, &slot_id, order_id, cost);
                let _ = reply.send(out);
            }
            ShardRequest::Clue {
                uid,
                now,
                op,
                reply,
            } => {
                let out = worker.clue(&uid, now, &op);
                let _ = reply.send(out);
            }
            ShardRequest::GainIntimacy {
                uid,
                now,
                char_inst_id,
                reply,
            } => {
                let out = worker.gain_intimacy(&uid, now, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::GainAllIntimacy { uid, now, reply } => {
                let out = worker.gain_all_intimacy(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::GainAssistIntimacy { uid, now, char_inst_id, reply } => {
                let out = worker.gain_assist_intimacy(&uid, now, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmPrivateDormIntimacy {
                uid,
                now,
                char_inst_id,
                reply,
            } => {
                let out = worker.confirm_private_dorm_intimacy(&uid, now, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::GetAssistReport { uid, now, reply } => {
                let out = worker.get_assist_report(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::GetThumbnailUrl { uid, reply } => {
                let out = worker.get_thumbnail_url(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeDiyLevel { uid, now, reply } => {
                let out = worker.upgrade_diy_level(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeStrategy {
                uid,
                now,
                slot_id,
                strategy,
                reply,
            } => {
                let out = worker.change_strategy(&uid, now, &slot_id, &strategy);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeSaleSolution {
                uid,
                now,
                slot_id,
                strategy,
                stock_limit,
                reply,
            } => {
                let out = worker.change_sale_solution(
                    &uid,
                    now,
                    &slot_id,
                    strategy.as_deref(),
                    stock_limit,
                );
                let _ = reply.send(out);
            }
            ShardRequest::DeleteOrder {
                uid,
                now,
                slot_id,
                order_id,
                reply,
            } => {
                let out = worker.delete_order(&uid, now, &slot_id, order_id);
                let _ = reply.send(out);
            }
            ShardRequest::WorkshopDecomposition {
                uid,
                now,
                furni_id,
                times,
                reply,
            } => {
                let out = worker.workshop_decomposition(&uid, now, &furni_id, times);
                let _ = reply.send(out);
            }
            ShardRequest::ChangePresetName {
                uid,
                now,
                slot_id,
                name,
                reply,
            } => {
                let out = worker.change_preset_name(&uid, now, slot_id.as_deref(), name.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::SaveDiyPresetSolution {
                uid,
                now,
                name,
                solution_id,
                solution,
                reply,
            } => {
                let out = worker.save_diy_preset_solution(
                    &uid,
                    now,
                    name.as_deref(),
                    solution_id,
                    &solution,
                );
                let _ = reply.send(out);
            }
            ShardRequest::ChangeDiySolution {
                uid,
                now,
                room_slot_id,
                solution,
                reply,
            } => {
                let out = worker.change_diy_solution(&uid, now, &room_slot_id, &solution);
                let _ = reply.send(out);
            }
            ShardRequest::EditLockQueue {
                uid,
                now,
                lock_pos,
                slot_id,
                locked,
                reply,
            } => {
                let out = worker.edit_lock_queue(
                    &uid,
                    now,
                    lock_pos.as_ref(),
                    slot_id.as_deref(),
                    locked,
                );
                let _ = reply.send(out);
            }
            ShardRequest::AccelerateSolution {
                uid,
                now,
                slot_id,
                cost,
                reply,
            } => {
                let out = worker.accelerate_solution(&uid, now, &slot_id, cost);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeSpecialization {
                uid,
                now,
                char_inst_id,
                skill_index,
                reply,
            } => {
                let out = worker.upgrade_specialization(&uid, now, char_inst_id, skill_index);
                let _ = reply.send(out);
            }
            ShardRequest::CompleteUpgradeSpecialization {
                uid,
                now,
                char_inst_id,
                target_skill,
                reply,
            } => {
                let out =
                    worker.complete_upgrade_specialization(&uid, now, char_inst_id, target_skill);
                let _ = reply.send(out);
            }
            ShardRequest::SocialPlayerIds { reply } => {
                let out = worker.social_player_ids();
                let _ = reply.send(out);
            }
            ShardRequest::SocialRead { uid, now, reply } => {
                let out=worker.social_read(&uid,now);
                let _=reply.send(out);
            }
            ShardRequest::SocialCommand { uid, now, action, args, take_delta, reply } => {
                let out=worker.social_command(&uid,now,&action,&args,take_delta);
                let _=reply.send(out);
            }
            ShardRequest::SocialProfile {
                uid,
                require_existing,
                context,
                sort_keys,
                reply,
            } => {
                let out = worker.social_profile(&uid, require_existing, context.as_ref(), &sort_keys);
                let _ = reply.send(out);
            }
            ShardRequest::SetPushFlag {
                uid,
                now,
                key,
                value,
                reply,
            } => {
                let out = worker.set_push_flag(&uid, now, &key, value);
                let _ = reply.send(out);
            }
            ShardRequest::MessageBoardSnapshot { uid, reply } => {
                let out = worker.message_board_snapshot(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::VisitBuilding {
                uid,
                now,
                friend_id,
                reply,
            } => {
                let out = worker.visit_building(&uid, now, &friend_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetAssistCharList {
                uid,
                now,
                assist_char_list,
                reply,
            } => {
                let out = worker.set_assist_char_list(&uid, now, &assist_char_list);
                let _ = reply.send(out);
            }
            ShardRequest::SetCardShowMedal {
                uid,
                now,
                board_type,
                custom_index,
                template_group,
                reply,
            } => {
                let out = worker.set_card_show_medal(
                    &uid,
                    now,
                    &board_type,
                    &custom_index,
                    &template_group,
                );
                let _ = reply.send(out);
            }
            ShardRequest::ReceiveSocialPoint { uid, now, reply } => {
                let out = worker.receive_social_point(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeSecretary {
                uid,
                now,
                char_inst_id,
                skin_id,
                reply,
            } => {
                let out = worker.change_secretary(&uid, now, char_inst_id, skin_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::ChangeAvatar {
                uid,
                now,
                avatar_type,
                avatar_id,
                reply,
            } => {
                let out = worker.change_avatar(&uid, now, &avatar_type, &avatar_id);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeResume {
                uid,
                now,
                resume,
                reply,
            } => {
                let out = worker.change_resume(&uid, now, &resume);
                let _ = reply.send(out);
            }
            ShardRequest::BindNickName {
                uid,
                now,
                nick_name,
                reply,
            } => {
                let out = worker.bind_nick_name(&uid, now, &nick_name);
                let _ = reply.send(out);
            }
            ShardRequest::UseRenameCard {
                uid,
                now,
                item_id,
                inst_id,
                nick_name,
                reply,
            } => {
                let out = worker.use_rename_card(&uid, now, &item_id, inst_id, &nick_name);
                let _ = reply.send(out);
            }
            ShardRequest::BuyAp { uid, now, reply } => {
                let out = worker.buy_ap(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::ExchangeDiamondShard {
                uid,
                now,
                count,
                reply,
            } => {
                let out = worker.exchange_diamond_shard(&uid, now, count);
                let _ = reply.send(out);
            }
            ShardRequest::UseItems {
                uid,
                now,
                items,
                reply,
            } => {
                let out = worker.use_items(&uid, now, &items);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmMission {
                uid,
                now,
                mission_id,
                reply,
            } => {
                let out = worker.confirm_mission(&uid, now, &mission_id);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmMissionList {
                uid,
                now,
                mission_ids,
                reply,
            } => {
                let out = worker.confirm_mission_list(&uid, now, &mission_ids);
                let _ = reply.send(out);
            }
            ShardRequest::AutoConfirmMissions {
                uid,
                now,
                mission_type,
                reply,
            } => {
                let out = worker.auto_confirm_missions(&uid, now, &mission_type);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmMissionGroup {
                uid,
                now,
                mission_group_id,
                reply,
            } => {
                let out = worker.confirm_mission_group(&uid, now, &mission_group_id);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmMultiGroupMissionList {
                uid,
                now,
                mission_ids,
                mission_group_ids,
                reply,
            } => {
                let out = worker.confirm_multi_group_mission_list(
                    &uid,
                    now,
                    &mission_ids,
                    &mission_group_ids,
                );
                let _ = reply.send(out);
            }
            ShardRequest::ExchangeMissionRewards {
                uid,
                now,
                target_rewards_id,
                reply,
            } => {
                let out = worker.exchange_mission_rewards(&uid, now, &target_rewards_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetDefaultSkill {
                uid,
                now,
                char_inst_id,
                default_skill_index,
                reply,
            } => {
                let out = worker.set_default_skill(&uid, now, char_inst_id, default_skill_index);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeSkill {
                uid,
                now,
                char_inst_id,
                target_level,
                reply,
            } => {
                let out = worker.upgrade_skill(&uid, now, char_inst_id, target_level);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeCharSkin {
                uid,
                now,
                char_inst_id,
                skin_id,
                reply,
            } => {
                let out = worker.change_char_skin(&uid, now, char_inst_id, &skin_id);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeCharTemplate {
                uid,
                now,
                char_inst_id,
                template_id,
                reply,
            } => {
                let out = worker.change_char_template(&uid, now, char_inst_id, &template_id);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeSkinSpState {
                uid,
                now,
                skin_id,
                is_special,
                reply,
            } => {
                let out = worker.change_skin_sp_state(&uid, now, &skin_id, is_special);
                let _ = reply.send(out);
            }
            ShardRequest::BoostPotential {
                uid,
                now,
                char_inst_id,
                item_id,
                target_rank,
                reply,
            } => {
                let out = worker.boost_potential(&uid, now, char_inst_id, &item_id, target_rank);
                let _ = reply.send(out);
            }
            ShardRequest::SetCharVoiceLan {
                uid,
                now,
                char_list,
                voice_lan,
                reply,
            } => {
                let out = worker.set_char_voice_lan(&uid, now, &char_list, &voice_lan);
                let _ = reply.send(out);
            }
            ShardRequest::BatchSetCharVoiceLan {
                uid,
                now,
                voice_lan,
                reply,
            } => {
                let out = worker.batch_set_char_voice_lan(&uid, now, &voice_lan);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeMarkStar {
                uid,
                now,
                marks,
                reply,
            } => {
                let out = worker.change_mark_star(&uid, now, &marks);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeChar {
                uid,
                now,
                char_inst_id,
                exp_mats,
                reply,
            } => {
                let out = worker.upgrade_char(&uid, now, char_inst_id, &exp_mats);
                let _ = reply.send(out);
            }
            ShardRequest::EvolveChar {
                uid,
                now,
                char_inst_id,
                dest_evolve_phase,
                reply,
            } => {
                let out = worker.evolve_char(&uid, now, char_inst_id, dest_evolve_phase);
                let _ = reply.send(out);
            }
            ShardRequest::EvolveCharUseItem {
                uid,
                now,
                char_inst_id,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.evolve_char_use_item(&uid, now, char_inst_id, &item_id, &inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeCharLevelMaxUseItem {
                uid,
                now,
                char_inst_id,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.upgrade_char_level_max_use_item(&uid, now, char_inst_id, &item_id, &inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeSpecializedSkillUseItem {
                uid,
                now,
                char_inst_id,
                skill_index,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.upgrade_specialized_skill_use_item(
                    &uid,
                    now,
                    char_inst_id,
                    skill_index,
                    &item_id,
                    &inst_id,
                );
                let _ = reply.send(out);
            }
            ShardRequest::SetEquipment {
                uid,
                now,
                char_inst_id,
                template_id,
                equip_id,
                reply,
            } => {
                let out = worker.set_equipment(
                    &uid,
                    now,
                    char_inst_id,
                    template_id.as_deref(),
                    &equip_id,
                );
                let _ = reply.send(out);
            }
            ShardRequest::UnlockEquipment {
                uid,
                now,
                char_inst_id,
                template_id,
                equip_id,
                reply,
            } => {
                let out = worker.unlock_equipment(
                    &uid,
                    now,
                    char_inst_id,
                    template_id.as_deref(),
                    &equip_id,
                );
                let _ = reply.send(out);
            }
            ShardRequest::UpgradeEquipment {
                uid,
                now,
                char_inst_id,
                template_id,
                equip_id,
                target_level,
                reply,
            } => {
                let out = worker.upgrade_equipment(
                    &uid,
                    now,
                    char_inst_id,
                    template_id.as_deref(),
                    &equip_id,
                    target_level,
                );
                let _ = reply.send(out);
            }
            ShardRequest::SetHomeTheme {
                uid,
                now,
                theme_id,
                reply,
            } => {
                let out = worker.set_home_theme(&uid, now, &theme_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetBackground {
                uid,
                now,
                bg_id,
                reply,
            } => {
                let out = worker.set_background(&uid, now, &bg_id);
                let _ = reply.send(out);
            }
            ShardRequest::SetLowPower {
                uid,
                now,
                new_value,
                reply,
            } => {
                let out = worker.set_low_power(&uid, now, new_value);
                let _ = reply.send(out);
            }
            ShardRequest::NpcAudioChangeLan {
                uid,
                now,
                char_id,
                voice_lan,
                reply,
            } => {
                let out = worker.npc_audio_change_lan(&uid, now, &char_id, &voice_lan);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationSetCurrent {
                uid,
                now,
                preset_id,
                reply,
            } => {
                let out = worker.char_rotation_set_current(&uid, now, &preset_id);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationCreatePreset { uid, now, reply } => {
                let out = worker.char_rotation_create_preset(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationDeletePreset {
                uid,
                now,
                preset_id,
                reply,
            } => {
                let out = worker.char_rotation_delete_preset(&uid, now, &preset_id);
                let _ = reply.send(out);
            }
            ShardRequest::CharRotationUpdatePreset {
                uid,
                now,
                preset_id,
                flag,
                data,
                reply,
            } => {
                let out = worker.char_rotation_update_preset(&uid, now, &preset_id, flag, &data);
                let _ = reply.send(out);
            }
            ShardRequest::MailGrantItems {
                uid,
                now,
                items,
                all,
                reply,
            } => {
                let out = worker.mail_grant_items(&uid, now, &items, all);
                let _ = reply.send(out);
            }
            ShardRequest::MailMeta { uid, now, reply } => {
                let out = worker.mail_meta(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::MailList {
                uid,
                now,
                mail_ids,
                sys_mail_ids,
                survey_mail_ids,
                reply,
            } => {
                let out = worker.mail_list(&uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids);
                let _ = reply.send(out);
            }
            ShardRequest::MailReceive {
                uid,
                now,
                mail_id,
                mail_type,
                reply,
            } => {
                let out = worker.mail_receive(&uid, now, mail_id, mail_type.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::MailReceiveAll {
                uid,
                now,
                mail_ids,
                sys_mail_ids,
                survey_mail_ids,
                reply,
            } => {
                let out =
                    worker.mail_receive_all(&uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids);
                let _ = reply.send(out);
            }
            ShardRequest::MailRemoveAll {
                uid,
                now,
                mail_ids,
                sys_mail_ids,
                survey_mail_ids,
                reply,
            } => {
                let out =
                    worker.mail_remove_all(&uid, now, &mail_ids, &sys_mail_ids, &survey_mail_ids);
                let _ = reply.send(out);
            }
            ShardRequest::LockChar {
                uid,
                char_inst_ids,
                reply,
            } => {
                let out = worker.lock_char(&uid, &char_inst_ids);
                let _ = reply.send(out);
            }
            ShardRequest::SellChar {
                uid,
                char_inst_ids,
                reply,
            } => {
                let out = worker.sell_char(&uid, &char_inst_ids);
                let _ = reply.send(out);
            }
            ShardRequest::SquadFormation {
                uid,
                now,
                squad_id,
                slots,
                reply,
            } => {
                let out = worker.squad_formation(&uid, now, squad_id, &slots);
                let _ = reply.send(out);
            }
            ShardRequest::ChangeSquadName {
                uid,
                now,
                squad_id,
                name,
                reply,
            } => {
                let out = worker.change_squad_name(&uid, now, squad_id, &name);
                let _ = reply.send(out);
            }
            ShardRequest::UnlockHideStage {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.unlock_hide_stage(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::EditStageSixStarTag {
                uid,
                now,
                stage_id,
                selected,
                reply,
            } => {
                let out = worker.edit_stage_six_star_tag(&uid, now, &stage_id, &selected);
                let _ = reply.send(out);
            }
            ShardRequest::ConfirmSixStarReward {
                uid,
                now,
                group_id,
                reward_ids,
                reply,
            } => {
                let out = worker.confirm_six_star_reward(&uid, now, &group_id, &reward_ids);
                let _ = reply.send(out);
            }
            ShardRequest::FinishStoryStage {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.finish_story_stage(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::GetMainlineCache { uid, now, reply } => {
                let out = worker.get_mainline_cache(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::GetCowLevelReward {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.get_cow_level_reward(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::GetMainlineRecordRewards {
                uid,
                now,
                stage_ids,
                reply,
            } => {
                let out = worker.get_mainline_record_rewards(&uid, now, &stage_ids);
                let _ = reply.send(out);
            }
            ShardRequest::QuestCharProfessions { char_ids, reply } => {
                let out = worker.quest_char_professions(&char_ids);
                let _ = reply.send(out);
            }

            ShardRequest::Reslock {
                uid,
                now,
                kind,
                item_id,
                inst_id,
                count,
                reply,
            } => {
                let out = worker.reslock(&uid, now, kind, &item_id, inst_id.as_deref(), count);
                let _ = reply.send(out);
            }
            ShardRequest::MedalReward {
                uid,
                now,
                medal_id,
                group,
                reply,
            } => {
                let out = worker.medal_reward(&uid, now, &medal_id, &group);
                let _ = reply.send(out);
            }
            ShardRequest::MedalSetCustomData {
                uid,
                index,
                data,
                reply,
            } => {
                let out = worker.medal_set_custom_data(&uid, index.as_deref(), &data);
                let _ = reply.send(out);
            }
            ShardRequest::EditNameCard {
                uid,
                now,
                flag,
                content,
                reply,
            } => {
                let out = worker.edit_name_card(&uid, now, flag, &content);
                let _ = reply.send(out);
            }
            ShardRequest::CheckIn { uid, now, reply } => {
                let out = worker.check_in(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::UserRecvLongTermCheckInReward {
                uid,
                now,
                group_id,
                reply,
            } => {
                let out = worker.long_term_check_in_reward(&uid, now, &group_id);
                let _ = reply.send(out);
            }
            ShardRequest::CgGetCollection { uid, reply } => {
                let out = worker.cg_get_collection(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::CgAddCollection {
                uid,
                now,
                cg_id,
                reply,
            } => {
                let out = worker.cg_add_collection(&uid, now, &cg_id);
                let _ = reply.send(out);
            }
            ShardRequest::CgRemoveCollection {
                uid,
                now,
                cg_id,
                reply,
            } => {
                let out = worker.cg_remove_collection(&uid, now, &cg_id);
                let _ = reply.send(out);
            }
            ShardRequest::MainlineClueUnlock {
                uid,
                now,
                clue_id,
                reply,
            } => {
                let out = worker.mainline_clue_mark(&uid, now, &clue_id, false);
                let _ = reply.send(out);
            }
            ShardRequest::MainlineClueRead {
                uid,
                now,
                clue_id,
                reply,
            } => {
                let out = worker.mainline_clue_mark(&uid, now, &clue_id, true);
                let _ = reply.send(out);
            }
            ShardRequest::MainlineClueRewards {
                uid,
                now,
                ids,
                reply,
            } => {
                let out = worker.mainline_clue_rewards(&uid, now, &ids);
                let _ = reply.send(out);
            }
            ShardRequest::PinSpecialOperator {
                uid,
                now,
                inst_id,
                reply,
            } => {
                let out = worker.pin_special_operator(&uid, now, &inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::TeamCollectionReward {
                uid,
                now,
                reward_id,
                reply,
            } => {
                let out = worker.team_collection_reward(&uid, now, &reward_id);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewMarkAcceKnown { uid, now, reply } => {
                let out = worker.story_review_mark_acce_known(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewRead {
                uid,
                now,
                story_id,
                reply,
            } => {
                let out = worker.story_review_read(&uid, now, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewUnlock {
                uid,
                now,
                story_id,
                reply,
            } => {
                let out = worker.story_review_unlock(&uid, now, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewRewardGroup {
                uid,
                now,
                group_id,
                reply,
            } => {
                let out = worker.story_review_reward_group(&uid, now, &group_id);
                let _ = reply.send(out);
            }
            ShardRequest::StoryReviewTrailReward {
                uid,
                now,
                group_id,
                reward_ids,
                reply,
            } => {
                let out = worker.story_review_trail_reward(&uid, now, &group_id, &reward_ids);
                let _ = reply.send(out);
            }
            ShardRequest::FinishStory {
                uid,
                now,
                story_id,
                reply,
            } => {
                let out = worker.finish_story(&uid, now, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::SpCharMissionReward {
                uid,
                now,
                char_id,
                mission_id,
                reply,
            } => {
                let out = worker.sp_char_mission_reward(&uid, now, &char_id, &mission_id);
                let _ = reply.send(out);
            }
            ShardRequest::AddonStoryUnlock {
                uid,
                now,
                char_id,
                story_id,
                reply,
            } => {
                let out = worker.addon_story_unlock(&uid, now, &char_id, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitSync { uid, now, reply } => {
                let out = worker.recruit_sync(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitCancel {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_cancel(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitBuySlot {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_buy_slot(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitNormal {
                uid,
                now,
                slot_id,
                tag_list,
                duration,
                reply,
            } => {
                let out = worker.recruit_normal(&uid, now, slot_id, &tag_list, duration);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitBoost {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_boost(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitFinish {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_finish(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecruitRefreshTags {
                uid,
                now,
                slot_id,
                reply,
            } => {
                let out = worker.recruit_refresh_tags(&uid, now, slot_id);
                let _ = reply.send(out);
            }
            ShardRequest::RetroUnlockBlock {
                uid,
                now,
                retro_id,
                reply,
            } => {
                let out = worker.retro_unlock_block(&uid, now, &retro_id);
                let _ = reply.send(out);
            }
            ShardRequest::RetroTrailReward {
                uid,
                now,
                retro_id,
                reward_id,
                reply,
            } => {
                let out = worker.retro_trail_reward(&uid, now, &retro_id, &reward_id);
                let _ = reply.send(out);
            }
            ShardRequest::RetroPassReward { uid, now, retro_id, activity_id, reply } => {
                let out = worker.retro_pass_reward(&uid, now, &retro_id, &activity_id);
                let _ = reply.send(out);
            }
            ShardRequest::CampaignBreakReward {
                uid,
                now,
                stage_id,
                index_list,
                reply,
            } => {
                let out = worker.campaign_break_reward(&uid, now, &stage_id, &index_list);
                let _ = reply.send(out);
            }
            ShardRequest::CampaignExMissionReward {
                uid,
                now,
                mission_id,
                reply,
            } => {
                let out = worker.campaign_ex_mission_reward(&uid, now, &mission_id);
                let _ = reply.send(out);
            }
            ShardRequest::CampaignBattleSweep {
                uid,
                now,
                stage_id,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.campaign_battle_sweep(&uid, now, &stage_id, &item_id, inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::CampaignV2BattleStart {
                uid,
                now,
                stage_id,
                use_practice_ticket,
                squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
                reply,
            } => {
                let out = worker.campaign_v2_battle_start(
                    &uid,
                    now,
                    stage_id.as_deref(),
                    use_practice_ticket,
                    &squad,
                    assist_friend.as_deref(),
                    provider_uid.as_deref(),
                    provider_is_friend,
                    is_replay,
                );
                let _ = reply.send(out);
            }
            ShardRequest::CampaignV2BattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.campaign_v2_battle_finish(&uid, now, data.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::QuestBattleStart {
                uid,
                now,
                stage_id,
                use_practice_ticket,
                squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
                six_star_tags,
                reply,
            } => {
                let out = worker.quest_battle_start(
                    &uid,
                    now,
                    stage_id.as_deref(),
                    use_practice_ticket,
                    &squad,
                    assist_friend.as_deref(),
                    provider_uid.as_deref(),
                    provider_is_friend,
                    is_replay,
                    six_star_tags.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::QuestBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.quest_battle_finish(&uid, now, data.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::CharBuildAddonBattleStart {
                uid,
                now,
                char_id,
                stage_id,
                squad,
                reply,
            } => {
                let out =
                    worker.char_build_addon_battle_start(&uid, now, &char_id, stage_id.as_deref(), &squad);
                let _ = reply.send(out);
            }
            ShardRequest::CharBuildAddonBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.char_build_addon_battle_finish(&uid, now, data.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::QuestGetBattleReplay {
                uid,
                stage_id,
                reply,
            } => {
                let out = worker.quest_get_battle_replay(&uid, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::QuestSaveBattleReplay {
                uid,
                now,
                battle_id,
                battle_replay,
                reply,
            } => {
                let out = worker.quest_save_battle_replay(&uid, now, &battle_id, &battle_replay);
                let _ = reply.send(out);
            }
            ShardRequest::ArcadeBattleStart { uid, now, reply } => {
                let out = worker.arcade_battle_start(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::RuneArchiveBattleStart { uid, now, request, reply } => {
                let _ = reply.send(worker.rune_archive_start(&uid, now, &request));
            }
            ShardRequest::RuneArchiveBattleFinish { uid, now, data, reply } => {
                let _ = reply.send(worker.rune_archive_finish(&uid, now, data.as_deref()));
            }
            ShardRequest::FootballBattleStart {
                uid,
                now,
                stage_id,
                squad,
                reply,
            } => {
                let out = worker.football_battle_start(&uid, now, stage_id.as_deref(), &squad);
                let _ = reply.send(out);
            }
            ShardRequest::ArcadeBattleFinish { uid, reply } => {
                let out = worker.arcade_battle_finish(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::FootballBattleFinish { uid, reply } => {
                let out = worker.football_battle_finish(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakChangeBuff {
                uid,
                now,
                activity_id,
                buff_list,
                reply,
            } => {
                let out = worker.vec_break_change_buff(&uid, now, &activity_id, &buff_list);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakSetDefend {
                uid,
                now,
                activity_id,
                stage_id,
                squad_slots,
                reply,
            } => {
                let out =
                    worker.vec_break_set_defend(&uid, now, &activity_id, &stage_id, &squad_slots);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakDefendStart {
                uid,
                now,
                activity_id,
                stage_id,
                squad,
                reply,
            } => {
                let out = worker.vec_break_defend_start(&uid, now, &activity_id, &stage_id, &squad);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakDefendFinish { uid, now, reply } => {
                let out = worker.vec_break_defend_finish(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakOffenseStart {
                uid,
                now,
                activity_id,
                stage_id,
                squad,
                reply,
            } => {
                let out = worker.vec_break_offense_start(
                    &uid,
                    now,
                    activity_id.as_deref(),
                    &stage_id,
                    &squad,
                );
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakOffenseFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.vec_break_offense_finish(&uid, now, data.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::ActivityChainLogInReward {
                uid,
                now,
                index,
                reply,
            } => {
                let out = worker.chain_login_reward(&uid, now, index);
                let _ = reply.send(out);
            }
            ShardRequest::ActivityChainLogInFinalRewards { uid, now, reply } => {
                let out = worker.chain_login_final_rewards(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::ActivityOpenServerCheckInReward {
                uid,
                now,
                index,
                reply,
            } => {
                let out = worker.open_server_checkin_reward(&uid, now, index);
                let _ = reply.send(out);
            }
            ShardRequest::InviteSwitchAccept {
                uid,
                now,
                invite_type,
                invite_id,
                operate,
                reply,
            } => {
                let out = worker.invite_switch_accept(&uid, now, &invite_type, &invite_id, operate);
                let _ = reply.send(out);
            }
            ShardRequest::InviteProcess {
                uid,
                now,
                invite_type,
                invite_id,
                from_uid,
                from_idx,
                reply,
            } => {
                let out =
                    worker.invite_process(&uid, now, &invite_type, &invite_id, &from_uid, from_idx);
                let _ = reply.send(out);
            }
            ShardRequest::MailCollectionSnapshot { uid, reply } => {
                let out = worker.mail_collection_snapshot(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::TemplateTrapSetSquad {
                uid,
                now,
                trap_domain_id,
                trap_squad,
                reply,
            } => {
                let out = worker.template_trap_set_trap_squad(
                    &uid,
                    now,
                    trap_domain_id.as_deref(),
                    trap_squad.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::GalleryCommand { uid, now, action, args, thumbnail, origin, reply } => {
                let out = worker.gallery_command(&uid, now, &action, &args, thumbnail, &origin);
                let _ = reply.send(out);
            }
            ShardRequest::GalleryThumbnail { uid, leaf_id, version, reply } => {
                let out = worker.gallery_thumbnail(&uid, &leaf_id, version);
                let _ = reply.send(out);
            }
            ShardRequest::AprilFoolCommand { uid, now, family, action, args, reply } => {
                let _ = reply.send(worker.april_fool_command(&uid, now, &family, &action, &args));
            }
            ShardRequest::PerformanceStoryStart {
                uid,
                now,
                story_id,
                reply,
            } => {
                let out = worker.performance_story_start(&uid, now, &story_id);
                let _ = reply.send(out);
            }
            ShardRequest::VecBreakSeasonRecord { uid, now, reply } => {
                let out = worker.vec_break_season_record(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::DepotVoucherDetail {
                uid,
                item_id,
                reply,
            } => {
                let out = worker.depot_voucher_detail(&uid, &item_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotCharGachaInfo {
                uid,
                item_id,
                reply,
            } => {
                let out = worker.depot_char_gacha_info(&uid, &item_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotMaterialInfo {
                uid,
                item_id,
                reply,
            } => {
                let out = worker.depot_material_info(&uid, &item_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotVoucherGacha {
                uid,
                now,
                item_id,
                inst_id,
                char_id,
                reply,
            } => {
                let out =
                    worker.depot_voucher_gacha(&uid, now, &item_id, inst_id.as_deref(), &char_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotUseCharVoucher {
                uid,
                now,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.depot_use_char_voucher(&uid, now, &item_id, inst_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::DepotUseMaterialVoucher {
                uid,
                now,
                item_id,
                inst_id,
                count,
                reply,
            } => {
                let out = worker.depot_use_material_voucher(
                    &uid,
                    now,
                    &item_id,
                    inst_id.as_deref(),
                    count,
                );
                let _ = reply.send(out);
            }
            ShardRequest::DepotUseFullPotential {
                uid,
                now,
                item_id,
                char_inst_id,
                reply,
            } => {
                let out = worker.depot_use_full_potential(&uid, now, &item_id, char_inst_id);
                let _ = reply.send(out);
            }
            ShardRequest::DepotUseOptionVoucher {
                uid,
                now,
                item_id,
                inst_id,
                voucher_count,
                choices,
                reply,
            } => {
                let out = worker.depot_use_option_voucher(
                    &uid,
                    now,
                    &item_id,
                    inst_id.as_deref(),
                    voucher_count,
                    &choices,
                );
                let _ = reply.send(out);
            }
            ShardRequest::TowerCreateGame {
                uid,
                now,
                tower,
                is_hard,
                reply,
            } => {
                let out = worker.tower_create_game(&uid, now, &tower, is_hard);
                let _ = reply.send(out);
            }
            ShardRequest::TowerInitGodCard {
                uid,
                now,
                god_card_id,
                reply,
            } => {
                let out = worker.tower_init_god_card(&uid, now, &god_card_id);
                let _ = reply.send(out);
            }
            ShardRequest::TowerInitGame {
                uid,
                now,
                strategy,
                tactical,
                reply,
            } => {
                let out = worker.tower_init_game(&uid, now, &strategy, &tactical);
                let _ = reply.send(out);
            }
            ShardRequest::TowerInitCard {
                uid,
                now,
                slots,
                reply,
            } => {
                let out = worker.tower_init_card(&uid, now, &slots);
                let _ = reply.send(out);
            }
            ShardRequest::TowerBattleStart {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.tower_battle_start(&uid, now, &stage_id);
                let _ = reply.send(out);
            }
            ShardRequest::TowerBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.tower_battle_finish(&uid, now, &data);
                let _ = reply.send(out);
            }
            ShardRequest::TowerRecruit {
                uid,
                now,
                char_id,
                give_up,
                reply,
            } => {
                let out = worker.tower_recruit(&uid, now, &char_id, give_up);
                let _ = reply.send(out);
            }
            ShardRequest::TowerChooseSubGodCard {
                uid,
                now,
                sub_god_card_id,
                reply,
            } => {
                let out = worker.tower_choose_sub_god_card(&uid, now, &sub_god_card_id);
                let _ = reply.send(out);
            }
            ShardRequest::TowerSettleGame { uid, now, reply } => {
                let out = worker.tower_settle_game(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::TowerLayerReward {
                uid,
                now,
                tower,
                layers,
                reply,
            } => {
                let out = worker.tower_layer_reward(&uid, now, tower.as_deref(), &layers);
                let _ = reply.send(out);
            }
            ShardRequest::TowerSeasonMissionAward {
                uid,
                now,
                mission_ids,
                reply,
            } => {
                let out = worker.tower_season_mission_award(&uid, now, &mission_ids);
                let _ = reply.send(out);
            }
            ShardRequest::TowerSweepGame {
                uid,
                now,
                tower,
                is_hard,
                item_id,
                reply,
            } => {
                let out = worker.tower_sweep_game(
                    &uid,
                    now,
                    tower.as_deref(),
                    is_hard,
                    item_id.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::ShopList {
                uid,
                now,
                kind,
                char_id_list,
                reply,
            } => {
                let out = worker.shop_list(&uid, now, &kind, char_id_list);
                let _ = reply.send(out);
            }
            ShardRequest::ShopPurchaseState {
                uid,
                good_id_map,
                reply,
            } => {
                let out = worker.shop_purchase_state(&uid, good_id_map);
                let _ = reply.send(out);
            }
            ShardRequest::ShopCashPurchaseResult { uid, reply } => {
                let out = worker.shop_cash_purchase_result(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::ShopCheckForbidden { uid, reply } => {
                let out = worker.shop_check_forbidden(&uid);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyGood {
                uid,
                now,
                kind,
                good_id,
                count,
                reply,
            } => {
                let out = worker.shop_buy_good(&uid, now, &kind, &good_id, count);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyCashGood {
                uid,
                now,
                good_id,
                reply,
            } => {
                let out = worker.shop_buy_cash_good(&uid, now, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyFurniGood {
                uid,
                now,
                good_id,
                buy_count,
                cost_type,
                reply,
            } => {
                let out = worker.shop_buy_furni_good(
                    &uid,
                    now,
                    &good_id,
                    buy_count,
                    cost_type.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyFurniGroup {
                uid,
                now,
                group_id,
                goods,
                cost_type,
                reply,
            } => {
                let out = worker.shop_buy_furni_group(&uid, now, group_id.as_deref(), &goods, cost_type.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuySkinGood {
                uid,
                now,
                good_id,
                reply,
            } => {
                let out = worker.shop_buy_skin_good(&uid, now, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyGachaSkinGood {
                uid,
                now,
                good_id,
                reply,
            } => {
                let out = worker.shop_buy_gacha_skin_good(&uid, now, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyGpGood {
                uid,
                now,
                good_id,
                reply,
            } => {
                let out = worker.shop_buy_gp_good(&uid, now, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopBuyGpGoodWithTicket {
                uid,
                now,
                good_id,
                ticket_id,
                reply,
            } => {
                let out = worker.shop_buy_gp_good_with_ticket(&uid, now, &good_id, &ticket_id);
                let _ = reply.send(out);
            }
            ShardRequest::ShopDecomposePotential {
                uid,
                now,
                classic,
                char_inst_ids,
                reply,
            } => {
                let out = worker.shop_decompose_potential(&uid, now, classic, &char_inst_ids);
                let _ = reply.send(out);
            }
            ShardRequest::ShopUseVoucherSkin {
                uid,
                now,
                good_id,
                skin_id,
                item_id,
                inst_id,
                reply,
            } => {
                let out = worker.shop_use_voucher_skin(
                    &uid,
                    now,
                    &good_id,
                    skin_id.as_deref(),
                    item_id.as_deref(),
                    inst_id,
                );
                let _ = reply.send(out);
            }

            ShardRequest::CrisisGetInfo { uid, now, reply } => {
                let out = worker.crisis_get_info(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisBattleStart {
                uid,
                now,
                stage_id,
                rune,
                used_assist,
                reply,
            } => {
                let out = worker.crisis_battle_start(&uid, now, &stage_id, rune, used_assist);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisBattleFinish { uid, now, data, reply } => {
                let out = worker.crisis_battle_finish(&uid, now, &data);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisChallengeReward {
                uid,
                now,
                season_id,
                task_id,
                point_id,
                claim_all,
                reply,
            } => {
                let out = worker.crisis_challenge_reward(
                    &uid,
                    now,
                    &season_id,
                    task_id.as_deref(),
                    point_id.as_deref(),
                    claim_all,
                );
                let _ = reply.send(out);
            }
            ShardRequest::CrisisGetGoodList { uid, now, reply } => {
                let out = worker.crisis_get_good_list(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisBuyGoods {
                uid,
                now,
                good_id,
                count,
                perm,
                reply,
            } => {
                let out = worker.crisis_buy_goods(&uid, now, &good_id, count, perm);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisGetAllItems { uid, now, reply } => {
                let out = worker.crisis_get_all_items(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisUnlockMapRank {
                uid,
                now,
                map_id,
                reply,
            } => {
                let out = worker.crisis_unlock_map_rank(&uid, now, &map_id);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisUnlockRune {
                uid,
                now,
                season_id,
                rune_id,
                reply,
            } => {
                let out = worker.crisis_unlock_rune(&uid, now, &season_id, &rune_id);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2GetInfo { uid, now, reply } => {
                let out = worker.crisis_v2_get_info(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2BattleStart {
                uid,
                now,
                map_id,
                rune_slots,
                used_assist,
                reply,
            } => {
                let out =
                    worker.crisis_v2_battle_start(&uid, now, &map_id, rune_slots, used_assist);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2BattleFinish {
                uid,
                now,
                battle_data,
                battle_log,
                reply,
            } => {
                let out = worker.crisis_v2_battle_finish(&uid, now, &battle_data, &battle_log);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2GetSnapshot { uid, now, reply } => {
                let out = worker.crisis_v2_get_snapshot(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2GetGoodList { uid, now, reply } => {
                let out = worker.crisis_v2_get_good_list(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2BuyGood {
                uid,
                now,
                good_id,
                count,
                perm,
                reply,
            } => {
                let out = worker.crisis_v2_buy_good(&uid, now, &good_id, count, perm);
                let _ = reply.send(out);
            }
            ShardRequest::CrisisV2ConfirmMissions {
                uid,
                now,
                map_id,
                missions,
                reply,
            } => {
                let out = worker.crisis_v2_confirm_missions(&uid, now, map_id.as_deref(), missions);
                let _ = reply.send(out);
            }
            ShardRequest::GachaAdvanced {
                uid,
                now,
                pool_id,
                use_tkt,
                item_id,
                reply,
            } => {
                let out = worker.gacha_advanced(&uid, now, &pool_id, use_tkt, item_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::GachaTenAdvanced {
                uid,
                now,
                pool_id,
                use_tkt,
                item_list,
                reply,
            } => {
                let out = worker.gacha_ten_advanced(&uid, now, &pool_id, use_tkt, &item_list);
                let _ = reply.send(out);
            }
            ShardRequest::GachaPoolDetail {
                uid,
                pool_id,
                group_type,
                reply,
            } => {
                let out = worker.gacha_pool_detail(&uid, &pool_id, group_type);
                let _ = reply.send(out);
            }
            ShardRequest::GachaChoosePoolUp {
                uid,
                now,
                pool_id,
                choose_char,
                reply,
            } => {
                let out = worker.gacha_choose_pool_up(&uid, now, &pool_id, &choose_char);
                let _ = reply.send(out);
            }
            ShardRequest::GachaFreeChar {
                uid,
                now,
                pool_id,
                reply,
            } => {
                let out = worker.gacha_free_char(&uid, now, &pool_id);
                let _ = reply.send(out);
            }
            ShardRequest::RecalRuneBattleStart {
                uid,
                now,
                season_id,
                stage_id,
                runes,
                reply,
            } => {
                let out = worker.recal_rune_battle_start(&uid, now, &season_id, &stage_id, &runes);
                let _ = reply.send(out);
            }
            ShardRequest::RecalRuneBattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.recal_rune_battle_finish(&uid, now, data.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::RecalRuneSeasonReward {
                uid,
                now,
                season_id,
                reward_type,
                reply,
            } => {
                let out = worker.recal_rune_gain_season_reward(&uid, now, &season_id, reward_type);
                let _ = reply.send(out);
            }
            ShardRequest::TemplateShopGetGoodList {
                uid,
                now,
                shop_id,
                reply,
            } => {
                let out = worker.template_shop_get_good_list(&uid, now, &shop_id);
                let _ = reply.send(out);
            }
            ShardRequest::TemplateShopBuyGood {
                uid,
                now,
                shop_id,
                good_id,
                count,
                reply,
            } => {
                let out = worker.template_shop_buy_good(&uid, now, &shop_id, &good_id, count);
                let _ = reply.send(out);
            }
            ShardRequest::PayGetUnconfirmedOrderIdList { uid, now, reply } => {
                let out = worker.pay_get_unconfirmed_order_id_list(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::PayCreateOrder {
                uid,
                now,
                store_id,
                good_id,
                reply,
            } => {
                let out = worker.pay_create_order(&uid, now, store_id, &good_id);
                let _ = reply.send(out);
            }
            ShardRequest::PayConfirmOrder {
                uid,
                now,
                order_id,
                reply,
            } => {
                let out = worker.pay_confirm_order(&uid, now, &order_id);
                let _ = reply.send(out);
            }
            ShardRequest::TrainingGroundBattleStart {
                uid,
                now,
                stage_id,
                reply,
            } => {
                let out = worker.training_ground_battle_start(&uid, now, stage_id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::TrainingGroundBattleFinish {
                uid,
                now,
                data,
                is_cheat,
                reply,
            } => {
                let out = worker.training_ground_battle_finish(&uid, now, data.as_deref(), is_cheat.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2CreateGame {
                uid,
                now,
                theme,
                mode,
                mode_grade,
                predefined_id,
                activity_id,
                reply,
            } => {
                let out = worker.rlv2_create_game(
                    &uid,
                    now,
                    &theme,
                    &mode,
                    mode_grade,
                    predefined_id.as_deref(),
                    activity_id.as_deref(),
                );
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ChooseInitialRelic {
                uid,
                now,
                select,
                reply,
            } => {
                let out = worker.rlv2_choose_initial_relic(&uid, now, &select);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ChooseInitialRecruitSet {
                uid,
                now,
                select,
                reply,
            } => {
                let out = worker.rlv2_choose_initial_recruit_set(&uid, now, &select);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2GiveUpGame { uid, now, reply } => {
                let out = worker.rlv2_give_up_game(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2FinishEvent { uid, now, reply } => {
                let out = worker.rlv2_finish_event(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ConfirmPredict { uid, now, reply } => {
                let out = worker.rlv2_confirm_predict(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2MoveAndBattleStart {
                uid,
                now,
                to,
                reply,
            } => {
                let out = worker.rlv2_move_and_battle_start(&uid, now, &to);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2BattleFinish {
                uid,
                now,
                data,
                reply,
            } => {
                let out = worker.rlv2_battle_finish(&uid, now, &data);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ChooseBattleReward {
                uid,
                now,
                index,
                sub,
                reply,
            } => {
                let out = worker.rlv2_choose_battle_reward(&uid, now, index, sub);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2FinishBattleReward { uid, now, reply } => {
                let out = worker.rlv2_finish_battle_reward(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2MoveTo {
                uid,
                now,
                to,
                reply,
            } => {
                let out = worker.rlv2_move_to(&uid, now, &to);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2SelectChoice {
                uid,
                now,
                choice,
                reply,
            } => {
                let out = worker.rlv2_select_choice(&uid, now, &choice);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ActiveRecruitTicket {
                uid,
                now,
                id,
                reply,
            } => {
                let out = worker.rlv2_active_recruit_ticket(&uid, now, &id);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2RecruitChar {
                uid,
                now,
                ticket_index,
                option_id,
                reply,
            } => {
                let out = worker.rlv2_recruit_char(&uid, now, &ticket_index, &option_id);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2CloseRecruitTicket {
                uid,
                now,
                id,
                reply,
            } => {
                let out = worker.rlv2_close_recruit_ticket(&uid, now, &id);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2DiceChoice {
                uid,
                now,
                choice,
                reply,
            } => {
                let out = worker.rlv2_dice_choice(&uid, now, &choice);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2GameSettle { uid, now, reply } => {
                let out = worker.rlv2_game_settle(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ShopAction {
                uid,
                now,
                buy,
                recycle,
                leave,
                reply,
            } => {
                let out = worker.rlv2_shop_action(&uid, now, &buy, &recycle, leave);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2RefreshShop { uid, now, reply } => {
                let out = worker.rlv2_refresh_shop(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2BankPut { uid, now, reply } => {
                let out = worker.rlv2_bank_put(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2BankWithdraw {
                uid,
                now,
                count,
                reply,
            } => {
                let out = worker.rlv2_bank_withdraw(&uid, now, count);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ConfirmTraderReturn { uid, now, reply } => {
                let out = worker.rlv2_confirm_trader_return(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ShopBattleStart { uid, now, reply } => {
                let out = worker.rlv2_shop_battle_start(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ReadEndingChange { uid, now, reply } => {
                let out = worker.rlv2_read_ending_change(&uid, now);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2SetPinned {
                uid,
                now,
                id,
                reply,
            } => {
                let out = worker.rlv2_set_pinned(&uid, now, id.as_deref());
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ChooseInitialExploreTool {
                uid,
                now,
                select,
                reply,
            } => {
                let out = worker.rlv2_choose_initial_explore_tool(&uid, now, &select);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2ConfirmZoneReward {
                uid,
                now,
                item_type,
                reply,
            } => {
                let out = worker.rlv2_confirm_zone_reward(&uid, now, &item_type);
                let _ = reply.send(out);
            }
            ShardRequest::Rlv2RerollNode {
                uid,
                now,
                node_index,
                reply,
            } => {
                let out = worker.rlv2_reroll_node(&uid, now, &node_index);
                let _ = reply.send(out);
            }
            ShardRequest::Shutdown { reply } => {
                worker.shutdown();
                let _ = reply.send(());
                requested_shutdown = true;
            }
        }
        if requested_shutdown {
            break;
        }
        // 玩家请求处理完再顺带处理少量控制命令：管理面有进展，但玩家热路径优先。
        drain_control(&mut worker, &ctx_rx, 2);
        worker.maybe_snapshot();
    }
    if !requested_shutdown {
        worker.close();
    }
    tracing::info!(shard = id, "shard runtime stopped");
}

/// 处理一批管理面控制命令（最多 max 条），返回实际处理条数。
///
/// 只在玩家请求的间隙/超时空档调用，绝不放在 recv_timeout 之前：
/// 玩家请求永远优先，控制命令不能把热路径挤到队尾。
fn drain_control(worker: &mut ShardWorker, rx: &Receiver<ControlRequest>, max: usize) -> usize {
    let mut handled = 0;
    while handled < max {
        match rx.try_recv() {
            Ok(req) => {
                worker.handle_control(req);
                handled += 1;
            }
            // 没有命令，或路由器已销毁（关停中）：立即停手。
            Err(TryRecvError::Empty | TryRecvError::Disconnected) => break,
        }
    }
    handled
}

/// 统计分片目录下 *.log（wal-<seq>.log 与 cold.log）的字节数之和；读目录失败按 0。
fn store_log_bytes(dir: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("log") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}

/// 管理面输入校验：uid / 分区键不能为空，长度上限 64 字符。
fn validate_control_token(value: &str, what: &str) -> std::result::Result<(), ControlError> {
    if value.is_empty() {
        return Err(ControlError::new(format!("{what} must not be empty")));
    }
    if value.chars().count() > 64 {
        return Err(ControlError::new(format!("{what} too long (max 64 chars)")));
    }
    Ok(())
}

/// 一个分片执行线程：玩家 map + 种子 + 内容包 + 持久化。
struct ShardWorker {
    seed: PlayerSeed,
    package: Option<Arc<Package>>,
    /// 仓库凭证表（data/depot/voucher.json，只读）；None = 干员凭证池为空。
    voucher: Option<Arc<dtnext_rules::VoucherTable>>,
    /// 商店静态售卖表（data/shop/*.json，只读）；None = 列表退化空。
    shop: Option<Arc<dtnext_rules::ShopTables>>,
    /// 模板商店静态表（data/shop/templateShop.json，只读）；None = 商店数据退化为空。
    template_shop: Option<Arc<dtnext_rules::TemplateShopTables>>,
    /// 危机合约静态地图表（data/crisis、data/crisisV2，只读）；None = 退化最小体。
    crisis: Option<Arc<dtnext_rules::CrisisTables>>,
    rune_archive: Arc<dtnext_rules::rune::Tables>,
    /// 寻访静态卡池 + 详情表（data/gacha/gacha_detail_table.json，只读）；None = 寻访不可用。
    gacha: Option<Arc<dtnext_rules::GachaTables>>,
    /// 支付商品表（data/shop/AllProductList.json，只读）；None = 支付端点退化。
    pay: Option<Arc<dtnext_rules::PayTables>>,
    /// 旧支付订单文件（data/pay/orders.json）：仅在启动时做一次性导入，之后不再读写。
    pay_orders_path: Option<PathBuf>,
    /// 邮件种子模板（启动时从 mail_seed_file 载入）；空 = 不生成种子邮件。
    mail_seed: Vec<MailTemplate>,
    /// 重构符文静态表（内容包 crisis_v2_table 的 RecalRuneData）；缺包时为空表。
    recal_rune: Arc<dtnext_rules::RecalRuneTables>,
    /// 是否允许现金商品直接发货（默认 false）。    /// 训练场静态表（内容包 story_review_meta_table 的 TrainingCampData）；缺包时为空表。
    training_ground: Arc<dtnext_rules::TrainingGroundTables>,

    shop_free_cash: bool,
    /// 内容包里的制造配方（M2 生产累计）；缺包时为空表，tick 退回旧行为。
    manufact_formulas: HashMap<String, ManufactFormula>,
    /// 制造站单次排产上限（building_data.ManufactInputCapacity）。
    manufact_input_capacity: i64,
    /// 内容包里的加工站配方（B：加工站合成）；缺包时为空表，合成 no-op。
    workshop_formulas: HashMap<String, WorkshopFormula>,
    /// 内容包里的加工站蓄力表（charId → ws_bonus id）；缺包时为空表，蓄力不参与。
    workshop_bonus: HashMap<String, Vec<String>>,
    /// 物品目录（`item_table.Items` 的名称/稀有度）；`workshop_formula_drop` 替换产物用。
    item_catalog: dtnext_rules::ItemCatalog,
    /// 干员中文名 → charId 索引；合成概率具名条件（如「白铁进驻在宿舍」）用。
    char_names: dtnext_rules::CharNameIndex,
    /// 基建顶层常数（M2 被动结算：充能恢复、信赖）；缺包时用内置默认值。
    building_constants: BuildingConstants,
    /// 贸易站常数（赤金汇率、站级订单上限、加速单位）；缺包时用内置默认值。
    trading: TradingConstants,
    /// 会客室常数（线索库上限、信用奖励、过期天数、阵营）；缺包时用内置默认值。
    clue: ClueConstants,
    /// 家具目录（分解产物 id/数量、舒适度）；缺包时为空表，分解只做扣减。
    furniture: Arc<FurnitureIndex>,
    /// 信赖上限（favor_table.MaxFavor）；缺包时用官方默认 25570。
    max_favor: i64,
    max_players: usize,
    players: HashMap<String, PlayerWorker>,
    /// 单调递增的访问序号，用于 LRU 淘汰。
    access_seq: u64,
    /// 无持久化的分片用这个计数器给合成随机种子提供"序号"（有 WAL 时用记录序号）。
    synthesis_seq: u64,
    store: Option<ShardStore>,
    /// 自动快照间隔；None = 禁用自动快照（关停时仍会写最终快照）。
    snapshot_interval: Option<Duration>,
    /// 专精训练是否即时完成（只影响新请求；重放按 WAL payload 里的 instant 字段）。
    specialization_time_zero: bool,
    /// 非驻留玩家的好友名片模板：从种子存档构建一次，之后只替换 uid 字段。
    ///
    /// 种子是只读模板，所有「不在内存里的账号」名片内容（除 uid）都相同，
    /// 因此不必每次请求都重新解析 1.3MB 存档（实测把 65ms/次降到 ~0.1ms）。
    profile_baseline: Option<serde_json::Value>,
    /// 非驻留玩家的留言板模板（种子存档的 messageLeave 数值字段；构建一次）。
    board_baseline: Option<dtnext_rules::BoardContent>,
}

impl ShardWorker {
    fn new(
        seed: PlayerSeed,
        package: Option<Arc<Package>>,
        voucher: Option<Arc<dtnext_rules::VoucherTable>>,
        shop: Option<Arc<dtnext_rules::ShopTables>>,
        template_shop: Option<Arc<dtnext_rules::TemplateShopTables>>,
        crisis: Option<Arc<dtnext_rules::CrisisTables>>,
        rune_archive: Arc<dtnext_rules::rune::Tables>,
        gacha: Option<Arc<dtnext_rules::GachaTables>>,
        pay: Option<Arc<dtnext_rules::PayTables>>,
        pay_orders_path: Option<PathBuf>,
        mail_seed: Vec<MailTemplate>,
        mail_legacy_path: Option<PathBuf>,
        recal_rune: Arc<dtnext_rules::RecalRuneTables>,
        shop_free_cash: bool,
        training_ground: Arc<dtnext_rules::TrainingGroundTables>,

        max_players: usize,
        log_dir: Option<&std::path::Path>,
        shard_id: usize,
        snapshot_interval_ms: u64,
        specialization_time_zero: bool,
    ) -> Self {
        let mut store = None;
        if let Some(log_dir) = log_dir {
            match ShardStore::open(log_dir, shard_id) {
                Ok(opened) => store = Some(opened),
                Err(err) => tracing::warn!(
                    shard = shard_id,
                    error = %err,
                    "open shard persistence failed; running without durability"
                ),
            }
        }
        let snapshot_interval = if snapshot_interval_ms > 0 {
            Some(Duration::from_millis(snapshot_interval_ms))
        } else {
            None
        };
        let manufact_formulas = package
            .as_deref()
            .map(dtnext_rules::load_manufact_formulas)
            .unwrap_or_default();
        let manufact_input_capacity = package
            .as_deref()
            .map(dtnext_rules::manufact_input_capacity)
            .unwrap_or(dtnext_rules::MANUFACT_INPUT_CAPACITY);
        let building_constants = package
            .as_deref()
            .map(dtnext_rules::load_building_constants)
            .unwrap_or_default();
        let trading = package
            .as_deref()
            .map(dtnext_rules::load_trading_constants)
            .unwrap_or_default();
        let clue = package
            .as_deref()
            .map(dtnext_rules::load_clue_constants)
            .unwrap_or_default();
        let furniture = Arc::new(
            package
                .as_deref()
                .map(dtnext_rules::load_furniture_index)
                .unwrap_or_default(),
        );
        let max_favor = package
            .as_deref()
            .map(dtnext_rules::load_max_favor)
            .unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
        let workshop_formulas = package
            .as_deref()
            .map(dtnext_rules::load_workshop_formulas)
            .unwrap_or_default();
        let workshop_bonus = package
            .as_deref()
            .map(dtnext_rules::load_workshop_bonus)
            .unwrap_or_default();
        let item_catalog = package
            .as_deref()
            .map(dtnext_rules::load_item_catalog)
            .unwrap_or_default();
        let char_names = package
            .as_deref()
            .map(dtnext_rules::load_char_names)
            .unwrap_or_default();
        let mut worker = Self {
            seed,
            package,
            voucher,
            shop,
            template_shop,
            crisis,
            rune_archive,
            gacha,
            pay,
            pay_orders_path,
            mail_seed,
            recal_rune,
            manufact_formulas,
            manufact_input_capacity,
            training_ground,

            workshop_formulas,
            workshop_bonus,
            item_catalog,
            char_names,
            building_constants,
            trading,
            clue,
            furniture,
            max_favor,
            max_players,
            players: HashMap::new(),
            access_seq: 0,
            synthesis_seq: 0,
            store,
            snapshot_interval,
            shop_free_cash,
            specialization_time_zero,
            profile_baseline: None,
            board_baseline: None,
        };
        worker.import_legacy_mail(mail_legacy_path.as_deref());
        worker.import_legacy_pay_orders();
        worker
    }

    /// 先写 WAL 再改状态；持久化不可用时静默跳过。
    fn log_record(&mut self, ts: i64, uid: &str, op: u16, payload: &[u8]) {
        if let Some(store) = self.store.as_mut() {
            store.append(ts, uid, op, payload);
        }
    }

    fn prepare_social_period(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if self.package.is_none() {
            return Ok(());
        }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let day = dtnext_rules::social_credit::day_index(now);
        if player
            .player
            .get_i64(&["dnExt", "socialCredit", "day"])
            .is_some_and(|saved| saved >= day)
        {
            return Ok(());
        }
        self.social_command(uid, now, "refresh", &serde_json::Value::Null, false)?;
        Ok(())
    }

    fn social_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &serde_json::Value,
        take_delta: bool,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("社交内容包未加载"))?;
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let no_change = match action {
            "flag" => args
                .get("hasRequest")
                .and_then(serde_json::Value::as_bool)
                .is_some_and(|flag| {
                    player
                        .player
                        .get_i64(&["pushFlags", "hasFriendRequest"])
                        .unwrap_or(0)
                        == i64::from(flag)
                }),
            "receive" => args
                .get("id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| {
                    player
                        .player
                        .get(&["dnExt", "socialReceipts", id])
                        .is_some()
                }),
            "ack" => args
                .get("id")
                .and_then(serde_json::Value::as_str)
                .is_some_and(|id| player.player.get(&["dnExt", "socialOutbox", id]).is_none()),
            _ => false,
        };
        if no_change && !take_delta {
            return Ok(ShardReply {
                bytes: Bytes::from_static(
                    b"{\"data\":null,\"delta\":{\"modified\":{},\"deleted\":{}}}",
                ),
                gzip: false,
            });
        }
        let mut prepared = player.player.fork();
        let data = match dtnext_rules::building_events::apply(&mut prepared, &package, uid, now, action, args)
            .map_err(ShardError::from)? {
            Some(data) => data,
            None => dtnext_rules::social_events::apply(&mut prepared, &package, uid, now, action, args)
                .map_err(ShardError::from)?,
        };
        let mut parts = serde_json::Map::new();
        for key in prepared
            .persist_dirty_partitions()
            .into_iter()
            .map(str::to_string)
            .collect::<Vec<_>>()
        {
            if let Some(value) = prepared.get(&[&key]) {
                if Some(&value) != player.player.get(&[&key]).as_ref() {
                    parts.insert(key, value);
                }
            }
        }
        if !parts.is_empty() {
            let payload = serde_json::to_vec(&serde_json::json!({"version":1,"partitions":parts}))
                .map_err(|e| ShardError::internal(e.to_string()))?;
            let store = self
                .store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("社交写入需要可用的持久化日志"))?;
            store
                .append_checked(now, uid, persist::OP_SOCIAL_COMMIT, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared player");
            player.player = prepared;
            player.cache = None;
            player.building_cache = None;
        }
        let delta = if take_delta {
            self.players
                .get_mut(uid)
                .expect("prepared player")
                .take_delta_part()
        } else {
            String::from_utf8_lossy(EMPTY_DELTA).into_owned()
        };
        let delta: serde_json::Value = serde_json::from_str(&format!("{{{delta}}}"))
            .or_else(|_| serde_json::from_str(&delta))
            .map_err(|e| ShardError::internal(e.to_string()))?;
        let bytes = serde_json::to_vec(&serde_json::json!({"data":data,"delta":delta}))
            .map_err(|e| ShardError::internal(e.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    fn social_read(&mut self, uid: &str, now: i64) -> ShardResult {
        if !self.players.contains_key(uid) {
            self.social_profile(uid, true, None, &[])?;
        }
        let player = self.players.get_mut(uid).expect("existing player");
        let context =
            dtnext_rules::social_profile::social_profile_context(&mut player.player, uid, now);
        let outbox = dtnext_rules::ext::ext_get(&mut player.player, &["socialOutbox"])
            .unwrap_or_else(|| serde_json::json!({}));
        let pending = dtnext_rules::ext::ext_get(&mut player.player, &["battle", "pendingBattle"]);
        let last = dtnext_rules::ext::ext_get(&mut player.player, &["battle", "lastBattle"]);
        let bytes=serde_json::to_vec(&serde_json::json!({"context":context,"outbox":outbox,"pendingBattle":pending,"lastBattle":last})).map_err(|e|ShardError::internal(e.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 周期重置有独立 WAL，确保跨日后的第一个业务事件写入新桶且恢复顺序一致。
    fn prepare_mission_period(&mut self, uid: &str, now: i64) -> Result<()> {
        let Some(package) = self.package.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid)?;
        if !dtnext_rules::mission::mission_period_due(&mut player.player, now) {
            return Ok(());
        }
        self.log_record(now, uid, persist::OP_MISSION_PERIOD_REFRESH, &[]);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        dtnext_rules::mission::refresh_mission_period(&mut player.player, &package, now)?;
        Ok(())
    }

    /// 记下本场战斗的勋章结算结果（WAL op=210）：新达成 id + 累计计数增量 + 冻结的目标进度。
    /// 勋章与计数器已在战斗结算里写进存档，这条记录只为崩溃恢复补写 fts、计数器与 val。
    fn log_battle_medals(
        &mut self,
        ts: i64,
        uid: &str,
        medal_ids: &[String],
        counters: &[(String, i64)],
        vals: &[(String, i64, i64)],
    ) {
        if medal_ids.is_empty() && counters.is_empty() && vals.is_empty() {
            return;
        }
        let payload = serde_json::to_vec(&serde_json::json!({
            "medalIds": medal_ids,
            "counters": counters,
            "vals": vals,
        }))
        .unwrap_or_default();
        self.log_record(ts, uid, OP_MEDAL_BATTLE_ACHIEVE, &payload);
    }

    /// 记下本场战斗推进的模组（uniequip）任务（WAL op=211）：
    /// payload `{missions:[[missionId,value,target],...]}`；重放写 `equipment.missions`。
    fn log_equip_missions(
        &mut self,
        ts: i64,
        uid: &str,
        missions: &[dtnext_rules::EquipMissionAdvance],
    ) {
        if missions.is_empty() {
            return;
        }
        let rows: Vec<serde_json::Value> = missions
            .iter()
            .map(|mission| serde_json::json!([mission.mission_id, mission.value, mission.target]))
            .collect();
        let payload =
            serde_json::to_vec(&serde_json::json!({ "missions": rows })).unwrap_or_default();
        self.log_record(ts, uid, OP_EQUIP_MISSION_PROGRESS, &payload);
    }

    /// 与旧 syncData 记录分离，初始化/跨周只在有实际变化时追加日志。
    fn refresh_retro(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.package.clone() else { return Ok(()); };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let mut prepared = player.player.fork();
        let outcome = dtnext_rules::retro_refresh::refresh(&mut prepared, &package, now)
            .map_err(ShardError::from)?;
        if !outcome.changed { return Ok(()); }
        let mut partitions = serde_json::Map::new();
        for key in prepared.persist_dirty_partitions().into_iter().map(str::to_string).collect::<Vec<_>>() {
            if let Some(value) = prepared.get(&[&key]) {
                if Some(&value) != player.player.get(&[&key]).as_ref() {
                    partitions.insert(key, value);
                }
            }
        }
        let payload = serde_json::to_vec(&serde_json::json!({"retroVersion": 1, "partitions": partitions}))
            .map_err(|error| ShardError::internal(error.to_string()))?;
        self.log_record(now, uid, persist::OP_RETRO_REFRESH, &payload);
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.player = prepared;
        player.cache = None;
        player.building_cache = None;
        Ok(())
    }

    fn sync_data(&mut self, uid: &str, ts: i64, accept_gzip: bool) -> ShardResult {
        // 先确保状态已物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        self.refresh_retro(uid, ts)?;
        self.log_record(ts, uid, OP_SYNC_DATA, &[]);
        let package = self.package.clone();
        // 本轮 refresh_medals 首次点亮的勋章：只在本次响应里推一次。
        let mut finished_medals: Vec<String> = Vec::new();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        // 凭证区月度轮转**不放在 syncData**：官方存档（2026-11-11 抓取）证明登录/同步不推进
        // `shop.LS.curShopId`（存档仍是 10 月编号 90），轮转发生在列表/购买请求时；
        // 这里只在列表端点与购买端点执行（见 shop_list / buy_store_good）。
        // 信用商店每日 04:00 重置购买记录并把 curShopId 指向当天。
        if let Err(err) = dtnext_rules::credit_shop_refresh_daily(&mut player.player, ts) {
            tracing::warn!(uid, error = %err, "refresh credit shop on syncData failed");
        }
        // 任务引擎的周期重置/进度回算 + 勋章回算：两者合并在一个门控里（`sync_refresh`）。
        // 稳态（无状态变化、未跨日、距上次刷新 <60s）整段跳过：勋章逐枚回算约占 syncData 的 12ms。
        if let Some(package) = package.as_deref() {
            match dtnext_rules::refresh_sync(&mut player.player, package, ts) {
                // 本轮首次点亮且带 MedalRewardGroup 的勋章随 syncData 响应下发 medalFinish
                // （客户端 PlayerInitResponse.pushMessage 是正式字段；官服只在 rewardMedal 推这类章）。
                // 重放路径不推，见 apply_record。
                Ok(refresh) => finished_medals = refresh.medals.finished_ids,
                Err(err) => {
                    tracing::warn!(uid, error = %err, "refresh missions and medals on syncData failed")
                }
            }
            if let Err(err) =
                dtnext_rules::tower_refresh_period(&mut player.player, Some(package), ts)
            {
                tracing::warn!(uid, error = %err, "refresh tower reward period on syncData failed");
            }
        }
        Ok(player.sync_data_response(ts, accept_gzip, &finished_medals))
    }

    fn sync_status(&mut self, uid: &str, ts: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        Ok(player.sync_status_reply(ts))
    }

    fn sync_push_message(&mut self, uid: &str, ts: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        Ok(player.sync_push_message_reply(ts))
    }

    /// 模块 #2：/building/sync（时间线 tick + 完整 building + 独立缓存）。
    fn building_sync(&mut self, uid: &str, ts: i64, accept_gzip: bool) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        self.log_record(ts, uid, OP_BUILDING_SYNC, &[]);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let formulas = &self.manufact_formulas;
        let constants = &self.building_constants;
        let trading = &self.trading;
        player
            .building_sync_response(ts, accept_gzip, formulas, constants, trading, &self.clue)
            .map_err(anyhow_to_shard)
    }

    /// 模块 #2：/building/settleManufacture（先写 WAL，再结算，响应带 delta）。
    fn settle_manufacture(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_ids: &[String],
        supplement: i64,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "roomSlotIdList": room_slot_ids,
            "supplement": supplement,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SETTLE_MANUFACTURE, &payload);
        let formulas = &self.manufact_formulas;
        let input_capacity = self.manufact_input_capacity;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .settle_manufacture_response(now, room_slot_ids, supplement, input_capacity, formulas)
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/assignChar（先写 WAL，再改房间槽位，响应带 delta）。
    fn assign_char(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        char_inst_ids: &[i64],
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "roomSlotId": room_slot_id,
            "charInstIdList": char_inst_ids,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_ASSIGN_CHAR, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .assign_char_response(now, room_slot_id, char_inst_ids, package.as_deref())
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/batchChangeWorkChar（先写 WAL，再批量换班，响应带 delta）。
    fn batch_change_work_char(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: Option<&str>,
        char_inst_ids: Option<&[i64]>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "roomSlotId": room_slot_id,
            "charInstIdList": char_inst_ids,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_BATCH_CHANGE_WORK_CHAR, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .batch_change_work_char_response(now, room_slot_id, char_inst_ids, package.as_deref())
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/batchRestChar（先写 WAL，再清岗/补宿舍，响应带 delta）。
    fn batch_rest_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_ids: Option<&[i64]>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "charInstIdList": char_inst_ids });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_BATCH_REST_CHAR, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .batch_rest_char_response(now, char_inst_ids, package.as_deref())
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/useOnePresetQueue（先写 WAL，再应用预设队列，响应带 delta）。
    fn use_one_preset_queue(&mut self, uid: &str, now: i64, room_slot_id: &str, index: Option<i64>) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "slotId": room_slot_id, "index": index });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_USE_ONE_PRESET_QUEUE, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .use_one_preset_queue_response(now, room_slot_id, index, package.as_deref())
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/addPresetQueue（先写 WAL，再追加预设队列，响应带 delta）。
    fn add_preset_queue(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        char_inst_ids: Option<&[i64]>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let mut payload = serde_json::Map::new();
        payload.insert("slotId".into(), serde_json::json!(room_slot_id));
        if let Some(ids) = char_inst_ids {
            payload.insert("charInstIdList".into(), serde_json::json!(ids));
        }
        let payload = serde_json::to_vec(&serde_json::Value::Object(payload)).unwrap_or_default();
        self.log_record(now, uid, OP_ADD_PRESET_QUEUE, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .add_preset_queue_response(room_slot_id, char_inst_ids)
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/deletePresetQueue（先写 WAL，再按下标删除，响应带 delta）。
    fn delete_preset_queue(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "slotId": room_slot_id, "index": index });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_DELETE_PRESET_QUEUE, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .delete_preset_queue_response(room_slot_id, index)
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/editPresetQueue（先写 WAL，再覆盖指定下标，响应带 delta）。
    fn edit_preset_queue(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
        queue: Option<&[i64]>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "slotId": room_slot_id,
            "index": index,
            "queue": queue,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_EDIT_PRESET_QUEUE, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .edit_preset_queue_response(room_slot_id, index, queue)
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/changeManufactureSolution（先写 WAL，再结算+切配方，响应带 delta）。
    fn change_manufacture_solution(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        target_formula_id: &str,
        solution_count: i64,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "roomSlotId": room_slot_id,
            "targetFormulaId": target_formula_id,
            "solutionCount": solution_count,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_MANUFACTURE_SOLUTION, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let formulas = &self.manufact_formulas;
        let input_capacity = self.manufact_input_capacity;
        player
            .change_manufacture_solution_response(
                formulas,
                room_slot_id,
                target_formula_id,
                solution_count,
                input_capacity,
                now,
            )
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/buildRoom（先写 WAL，再扣成本建房间，响应带 delta）。
    fn build_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        room_id: &str,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "roomSlotId": room_slot_id,
            "roomId": room_id,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_BUILD_ROOM, &payload);
        let package = self.package.as_deref();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .build_room_response(now, room_slot_id, room_id, package)
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/upgradeRoom（先写 WAL，再升级，响应带 delta）。
    fn upgrade_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version": 2,
            "roomSlotId": room_slot_id,
            "targetLevel": target_level,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_UPGRADE_ROOM, &payload);
        let package = self.package.as_deref();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .upgrade_room_response(room_slot_id, target_level, package)
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/completeUpgradeRoom（先写 WAL，再完成结算，响应 202 + delta）。
    fn complete_upgrade_room(&mut self, uid: &str, now: i64, room_slot_id: &str, target_level: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::to_vec(&serde_json::json!({"version":2,"roomSlotId":room_slot_id,"targetLevel":target_level})).unwrap_or_default();
        self.log_record(now, uid, OP_COMPLETE_UPGRADE_ROOM, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .complete_upgrade_room_response(now, room_slot_id, target_level, package.as_deref())
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/degradeRoom（先写 WAL，再降级，响应带 delta）。
    fn degrade_room(&mut self, uid: &str, now: i64, room_slot_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "roomSlotId": room_slot_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_DEGRADE_ROOM, &payload);
        let package = self.package.as_deref();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player
            .degrade_room_response(room_slot_id, package)
            .map_err(ShardError::from)
    }

    /// 模块 #2：/building/changeBGM（先写 WAL，再校验音乐表并写 selected/inUse；未知音乐 → 400）。
    fn change_bgm(&mut self, uid: &str, now: i64, music_id: &str) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "musicId": music_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_BGM, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_bgm_response(music_id, package.as_deref())
    }

    /// 模块 #2：/building/setBuildingAssist（先写 WAL，再写入助战位；未知实例 → 400）。
    fn set_building_assist(
        &mut self,
        uid: &str,
        now: i64,
        slot_type: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "type": slot_type, "charInstId": char_inst_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_BUILDING_ASSIST, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_building_assist_response(slot_type, char_inst_id)
    }

    /// 模块 #2：/building/buyLabor（先写 WAL，再按中枢等级/常数兑换无人机）。
    fn buy_labor(
        &mut self,
        uid: &str,
        now: i64,
        buy_count: Option<i64>,
        cost_ap: Option<i64>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "buyCount": buy_count, "costAp": cost_ap });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_BUY_LABOR, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.buy_labor_response(buy_count, cost_ap, package.as_deref())
    }

    /// 模块 #2：/building/setPrivateDormOwner（先写 WAL，再迁移私人宿舍归属）。
    fn set_private_dorm_owner(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        char_inst_id: Option<i64>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version": 2, "slotId": slot_id, "charInstId": char_inst_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_PRIVATE_DORM_OWNER, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_private_dorm_owner_response(slot_id, char_inst_id)
    }

    /// 模块 #2：/building/cleanRoomSlot（先写 WAL，再清空槽位并重算心情档位）。
    fn clean_room_slot(&mut self, uid: &str, now: i64, room_slot_id: &str) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "roomSlotId": room_slot_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CLEAN_ROOM_SLOT, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.clean_room_slot_response(now, room_slot_id, package.as_deref())
    }

    /// 模块 #2：/building/settleSale（先写 WAL，再结算每个房间的全部贸易订单）。
    fn settle_sale(&mut self, uid: &str, now: i64, room_slot_ids: &[String]) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version": 2, "roomSlotIdList": room_slot_ids });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SETTLE_SALE, &payload);
        let trading = self.trading;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.settle_sale_response(now, room_slot_ids, &trading)
    }

    /// 模块 #2：/building/deliveryOrder（先写 WAL，再交付单笔贸易订单）。
    fn delivery_order(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        order_id: Option<i64>,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version": 2, "slotId": slot_id, "orderId": order_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_DELIVERY_ORDER, &payload);
        let trading = self.trading;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.delivery_order_response(now, slot_id, order_id, &trading)
    }

    /// 模块 #2：/building/deliveryBatchOrder（先写 WAL，再批量交付贸易订单）。
    fn delivery_batch_order(&mut self, uid: &str, now: i64, slot_list: &[String]) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version": 2, "slotList": slot_list });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_DELIVERY_BATCH_ORDER, &payload);
        let trading = self.trading;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.delivery_batch_order_response(now, slot_list, &trading)
    }

    /// 模块 #2：/building/accelerateOrder（先写 WAL，再用无人机推进订单生产）。
    fn accelerate_order(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        order_id: Option<i64>,
        cost: Option<i64>,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "slotId": slot_id, "orderId": order_id, "cost": cost });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_ACCELERATE_ORDER, &payload);
        let trading = self.trading;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.accelerate_order_response(now, slot_id, order_id, cost, &trading)
    }

    /// 模块 #2：会客室/线索（先写 WAL，再按 op 调规则层；getClueBox/getMeetingroomReward 为 200）。
    fn clue(&mut self, uid: &str, now: i64, op: &ClueOp) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = op.to_payload();
        self.log_record(now, uid, OP_CLUE, &payload);
        let clue = self.clue.clone();
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.clue_response(now, op, &clue, package.as_deref())
    }

    /// 模块 #2：/building/gainIntimacy（先写 WAL，再给单名干员加信赖）。
    fn gain_intimacy(&mut self, uid: &str, now: i64, char_inst_id: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version":2,"maxFavor":self.max_favor,"charInstId": char_inst_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_GAIN_INTIMACY, &payload);
        let basic = self.max_favor;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.gain_intimacy_response(basic, char_inst_id)
    }

    /// 模块 #2：/building/gainAllIntimacy（在岗 + 助战各加一次）。
    fn gain_all_intimacy(&mut self, uid: &str, now: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::to_vec(&serde_json::json!({"version":2,"maxFavor":self.max_favor})).unwrap_or_default();
        self.log_record(now, uid, OP_GAIN_ALL_INTIMACY, &payload);
        let basic = self.max_favor;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.gain_all_intimacy_response(basic)
    }

    /// 模块 #2：/building/gainAssistIntimacy（只领取指定干员的 assist 气泡）。
    fn gain_assist_intimacy(&mut self, uid: &str, now: i64, char_inst_id: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::to_vec(&serde_json::json!({"version":3,"maxFavor":self.max_favor,"charInstId":char_inst_id})).unwrap_or_default();
        self.log_record(now, uid, OP_GAIN_ASSIST_INTIMACY, &payload);
        let basic = self.max_favor;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.gain_assist_intimacy_response(basic, char_inst_id)
    }

    /// 模块 #2：/building/confirmPrivateDormIntimacy（直接抬到信赖上限）。
    fn confirm_private_dorm_intimacy(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let max_favor = self.max_favor;
        let payload = serde_json::json!({ "version":2,"charInstId": char_inst_id, "maxFavor": max_favor });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CONFIRM_PRIVATE_DORM_INTIMACY, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.confirm_private_dorm_intimacy_response(char_inst_id, max_favor)
    }

    /// 模块 #2：/building/getAssistReport（只读，不写 WAL）。
    fn get_assist_report(&mut self, uid: &str, now: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.get_assist_report_response(now)
    }

    /// 模块 #2：/building/getThumbnailUrl（只读，不写 WAL）。
    fn get_thumbnail_url(&mut self, uid: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.get_thumbnail_url_response()
    }

    /// 模块 #2：/building/upgradeDiyLevel（刷装修事件时间，不扣费）。
    fn upgrade_diy_level(&mut self, uid: &str, now: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        self.log_record(now, uid, OP_UPGRADE_DIY_LEVEL, &[]);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.upgrade_diy_level_response(now)
    }

    /// 模块 #2：/building/changeStrategy（直接写贸易站订单类型）。
    fn change_strategy(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        strategy: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "slotId": slot_id, "strategy": strategy });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_STRATEGY, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_strategy_response(slot_id, strategy)
    }

    /// 模块 #2：/building/changeSaleSolution（订单类型 + 库存上限，O_DIAMOND 有站级门控）。
    fn change_sale_solution(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        strategy: Option<&str>,
        stock_limit: Option<i64>,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "slotId": slot_id,
            "targetFormulaId": strategy,
            "solutionCount": stock_limit,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_SALE_SOLUTION, &payload);
        let trading = self.trading;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_sale_solution_response(slot_id, strategy, stock_limit, &trading)
    }

    /// 模块 #2：/building/deleteOrder（按 instId 从订单队列删除）。
    fn delete_order(&mut self, uid: &str, now: i64, slot_id: &str, order_id: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "slotId": slot_id, "orderId": order_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_DELETE_ORDER, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let trading = self.trading;
        player.delete_order_response(now, slot_id, order_id, &trading)
    }

    /// 模块 #2：/building/workshopDecomposition（家具分解 → 产物入库存）。
    fn workshop_decomposition(
        &mut self,
        uid: &str,
        now: i64,
        furni_id: &str,
        times: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version": 2, "furniId": furni_id, "times": times });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_WORKSHOP_DECOMPOSITION, &payload);
        let furniture = self.furniture.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.workshop_decomposition_response(furni_id, times, &furniture)
    }
    /// 模块 #2：/building/changePresetName（预设队列名称写 building.presetQueues[slot].name）。
    fn change_preset_name(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: Option<&str>,
        name: Option<&str>,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "slotId": slot_id, "name": name });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_PRESET_NAME, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_preset_name_response(slot_id, name)
    }

    /// 模块 #2：/building/saveDiyPresetSolution（写 building.diyPresetSolutions[key]）。
    fn save_diy_preset_solution(
        &mut self,
        uid: &str,
        now: i64,
        name: Option<&str>,
        solution_id: Option<i64>,
        solution: &serde_json::Value,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "name": name,
            "solutionId": solution_id,
            "solution": solution,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SAVE_DIY_PRESET_SOLUTION, &payload);
        let furniture = self.furniture.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.save_diy_preset_solution_response(name, solution_id, solution, &furniture)
    }

    /// 模块 #2：/building/changeDiySolution（写房间 diySolution 并重算 comfort）。
    fn change_diy_solution(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        solution: &serde_json::Value,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version": 2, "roomSlotId": room_slot_id, "solution": solution });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_DIY_SOLUTION, &payload);
        let furniture = self.furniture.clone();
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_diy_solution_response(room_slot_id, solution, &furniture, package.as_deref())
    }

    /// 模块 #2：/building/editLockQueue（lockPos → rooms.DORMITORY[slot].lockQueue）。
    fn edit_lock_queue(
        &mut self,
        uid: &str,
        now: i64,
        lock_pos: Option<&serde_json::Value>,
        slot_id: Option<&str>,
        locked: Option<bool>,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "lockPos": lock_pos,
            "slotId": slot_id,
            "locked": locked,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_EDIT_LOCK_QUEUE, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.edit_lock_queue_response(lock_pos, slot_id, locked)
    }

    /// 模块 #2：/building/accelerateSolution（无人机加速制造站方案）。
    fn accelerate_solution(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        cost: Option<i64>,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "slotId": slot_id, "cost": cost });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_ACCELERATE_SOLUTION, &payload);
        let reduce_time_unit = self
            .package
            .as_deref()
            .map(dtnext_rules::manufact_reduce_time_unit)
            .unwrap_or(dtnext_rules::DEFAULT_MANUFACT_REDUCE_TIME_UNIT);
        let formula = {
            let player = self
                .players
                .get_mut(uid)
                .expect("player entry was just ensured");
            player
                .player
                .get(&["building", "rooms", "MANUFACTURE", slot_id, "formulaId"])
                .and_then(|value| value.as_str().map(str::to_string))
                .and_then(|formula_id| self.manufact_formulas.get(&formula_id).cloned())
        };
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.accelerate_solution_response(now, slot_id, cost, formula.as_ref(), reduce_time_unit)
    }

    /// 模块 #2：/building/upgradeSpecialization（开始/即时完成专精训练；WAL op=42）。
    fn upgrade_specialization(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let instant = self.specialization_time_zero;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "skillIndex": skill_index,
            "instant": instant,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_UPGRADE_SPECIALIZATION, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.upgrade_specialization_response(
            now,
            char_inst_id,
            skill_index,
            instant,
            package.as_deref(),
        )
    }

    /// 模块 #2：/building/completeUpgradeSpecialization（领取已完成的专精；WAL op=43）。
    fn complete_upgrade_specialization(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: Option<i64>,
        target_skill: Option<i64>,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "targetSkill": target_skill,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_COMPLETE_UPGRADE_SPECIALIZATION, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.complete_upgrade_specialization_response(
            now,
            char_inst_id,
            target_skill,
            package.as_deref(),
        )
    }

    /// 社交：读好友名片（只读）。
    ///
    /// 详情模式恢复已有账号的状态库/WAL，不伪造陌生玩家资料。兼容列表/搜索模式仍对
    /// 非驻留账号使用种子投影，避免任意列表批量物化账号；该列表模式尚不保证冷账号实时性。
    fn social_player_ids(&self) -> ShardResult {
        let mut ids = std::collections::BTreeSet::new();
        ids.extend(self.players.keys().cloned());
        if let Some(store) = self.store.as_ref() {
            ids.extend(store.pending.keys().cloned());
            ids.extend(store.db.player_ids().map_err(anyhow_to_shard)?);
        }
        let bytes = serde_json::to_vec(&ids)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply { bytes: Bytes::from(bytes), gzip: false })
    }

    fn social_profile(&mut self, uid: &str, require_existing: bool, context:Option<&dtnext_rules::social_profile::SocialProfileContext>, sort_keys:&[String]) -> ShardResult {
        if require_existing && !self.players.contains_key(uid) {
            // 详情查询不能把任意陌生 uid 伪装成种子账号。已有账号走正常恢复路径，
            // 读出快照和 WAL 的最新状态；不记登录/同步操作，也不写业务 WAL。
            let known = match self.store.as_ref() {
                Some(store) => {
                    store.pending.contains_key(uid)
                        || store
                            .db
                            .load_player(uid)
                            .map_err(anyhow_to_shard)?
                            .is_some()
                }
                None => false,
            };
            if !known {
                return Err(ShardError::from(RuleError::bad_request("玩家不存在")));
            }
            self.player_mut(uid).map_err(anyhow_to_shard)?;
        }
        let mut profile = match self.players.get_mut(uid) {
            Some(player) => {
                let mut view=match context {Some(context)=>dtnext_rules::social_profile::social_profile_for(&mut player.player,uid,context),None=>dtnext_rules::social_profile(&mut player.player,uid)};
                if let Some(package)=self.package.as_ref(){view["activity"]=dtnext_rules::social_sort::social_sort_activity(&mut player.player,package,sort_keys);}
                view
            },
            None => {
                // 非驻留账号统一回退到种子基线（见 profile_baseline 注释）；模板只建一次。
                if self.profile_baseline.is_none() {
                    let mut state = self.seed.load().map_err(anyhow_to_shard)?;
                    self.profile_baseline = Some(dtnext_rules::social_profile(&mut state, uid));
                }
                self.profile_baseline
                    .clone()
                    .unwrap_or(serde_json::Value::Null)
            }
        };
        // 名片里的 uid 必须是被查询账号，而不是种子存档里的 status.uid。
        if let Some(object) = profile.as_object_mut() {
            object.insert(
                "uid".to_string(),
                serde_json::Value::String(uid.to_string()),
            );
        }
        let bytes =
            serde_json::to_vec(&profile).map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 社交：写 pushFlags[key]（好友申请红点；WAL op=44）。
    fn set_push_flag(&mut self, uid: &str, now: i64, key: &str, value: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "key": key, "value": value });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_PUSH_FLAG, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_push_flag_response(key, value)
    }

    /// 会客室：读一个账号的留言板内容（只读；玩家不在内存时用种子存档拼）。
    ///
    /// 返回 JSON：weeklyVisit / lastWeekVisit / lastWeekSpReward / lastShowTs，
    /// 由 reactor 拼进 getOthersMessageBoardContent 响应体（不修改对方状态）。
    fn message_board_snapshot(&mut self, uid: &str) -> ShardResult {
        let board = match self.players.get_mut(uid) {
            Some(player) => dtnext_rules::others_message_board_content(&mut player.player, 0),
            None => {
                if self.board_baseline.is_none() {
                    let mut state = self.seed.load().map_err(anyhow_to_shard)?;
                    self.board_baseline =
                        Some(dtnext_rules::others_message_board_content(&mut state, 0));
                }
                self.board_baseline.unwrap_or_default()
            }
        };
        let bytes = serde_json::to_vec(&serde_json::json!({
            "weeklyVisit": board.weekly_visit,
            "lastWeekVisit": board.last_week_visit,
            "lastWeekSpReward": board.last_week_sp_reward,
            "lastShowTs": board.last_show_ts,
        }))
        .map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #2：/building/visitBuilding（先写 WAL，再给访问方计访客信用）。
    fn visit_building(&mut self, uid: &str, now: i64, friend_id: &str) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "friendId": friend_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_VISIT_BUILDING, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.visit_building_response(now, friend_id, package.as_deref())
    }
    /// 任务领奖在准备态完成，成功追加 WAL 后发布。
    fn confirm_mission(&mut self, uid: &str, now: i64, mission_id: &str) -> ShardResult {
        self.commit_mission_medal_request(uid, now, OP_CONFIRM_MISSION,
            serde_json::json!({ "missionId": mission_id }),
            |player, package| player.confirm_mission_response(now, mission_id, package))
    }

    fn confirm_mission_list(&mut self, uid: &str, now: i64, mission_ids: &[String]) -> ShardResult {
        self.commit_mission_medal_request(uid, now, OP_CONFIRM_MISSION_LIST,
            serde_json::json!({ "missionIds": mission_ids }),
            |player, package| player.confirm_mission_list_response(now, mission_ids, package))
    }

    fn auto_confirm_missions(&mut self, uid: &str, now: i64, mission_type: &str) -> ShardResult {
        self.commit_mission_medal_request(uid, now, OP_AUTO_CONFIRM_MISSIONS,
            serde_json::json!({ "type": mission_type }),
            |player, package| player.auto_confirm_missions_response(now, mission_type, package))
    }

    fn confirm_mission_group(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_mission_medal_request(uid, now, OP_CONFIRM_MISSION_GROUP,
            serde_json::json!({ "missionGroupId": group_id }),
            |player, package| player.confirm_mission_group_response(now, group_id, package))
    }

    /// 原生字段为 missionIds；保留 missionGroupIds 兼容旧请求。
    fn confirm_multi_group_mission_list(
        &mut self, uid: &str, now: i64, mission_ids: &[String], group_ids: &[String],
    ) -> ShardResult {
        self.commit_mission_medal_request(uid, now, OP_CONFIRM_MULTI_GROUP_MISSION_LIST,
            serde_json::json!({ "missionIds": mission_ids, "missionGroupIds": group_ids }),
            |player, package| player.confirm_multi_group_mission_list_response(
                now, mission_ids, group_ids, package))
    }

    fn exchange_mission_rewards(&mut self, uid: &str, now: i64, reward_id: &str) -> ShardResult {
        self.commit_mission_medal_request(uid, now, OP_EXCHANGE_MISSION_REWARDS,
            serde_json::json!({ "targetRewardsId": reward_id }),
            |player, package| player.exchange_mission_rewards_response(now, reward_id, package))
    }

    /// 模块 #5：/charBuild/setDefaultSkill（先写 WAL，再写默认技能索引）。
    fn set_default_skill(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        default_skill_index: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "defaultSkillIndex": default_skill_index
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_DEFAULT_SKILL, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_default_skill_response(char_inst_id, default_skill_index)
    }

    /// 模块 #5：/charBuild/upgradeSkill（先写 WAL，再按技能表扣费升级）。
    fn upgrade_skill(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        target_level: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "targetLevel": target_level
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_UPGRADE_SKILL, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.upgrade_skill_response(char_inst_id, target_level, package.as_deref())
    }

    /// 模块 #5：/charBuild/changeCharSkin（先写 WAL，再校验皮肤归属后换装）。
    fn change_char_skin(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        skin_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "charInstId": char_inst_id, "skinId": skin_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_CHAR_SKIN, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_char_skin_response(char_inst_id, skin_id, package.as_deref())
    }

    /// 模块 #5：/charBuild/changeCharTemplate（先写 WAL，再切异格模板）。
    fn change_char_template(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "templateId": template_id
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_CHAR_TEMPLATE, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_char_template_response(char_inst_id, template_id, package.as_deref())
    }

    /// 模块 #5：/charBuild/changeSkinSpState（先写 WAL，再写 skin.skinSp）。
    fn change_skin_sp_state(
        &mut self,
        uid: &str,
        now: i64,
        skin_id: &str,
        is_special: bool,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "skinId": skin_id, "isSpecial": is_special });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_SKIN_SP_STATE, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_skin_sp_state_response(skin_id, is_special, package.as_deref())
    }

    /// 模块 #5：/charBuild/boostPotential（先写 WAL，再扣潜能道具并提升潜能）。
    fn boost_potential(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        target_rank: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "itemId": item_id,
            "targetRank": target_rank
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_BOOST_POTENTIAL, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.boost_potential_response(char_inst_id, item_id, target_rank, package.as_deref())
    }

    /// 模块 #5：/charBuild/setCharVoiceLan（先写 WAL，再逐实例写语音语言）。
    fn set_char_voice_lan(
        &mut self,
        uid: &str,
        now: i64,
        char_list: &[i64],
        voice_lan: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "charList": char_list, "voiceLan": voice_lan });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_CHAR_VOICE_LAN, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_char_voice_lan_response(char_list, voice_lan, package.as_deref())
    }

    /// 模块 #5：/charBuild/batchSetCharVoiceLan（先写 WAL，再写全体语音设置）。
    fn batch_set_char_voice_lan(&mut self, uid: &str, now: i64, voice_lan: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "voiceLan": voice_lan });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_BATCH_SET_CHAR_VOICE_LAN, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.batch_set_char_voice_lan_response(voice_lan, package.as_deref())
    }

    /// 模块 #5：/char/changeMarkStar（先写 WAL，再按 charId 写星级标记）。
    fn change_mark_star(
        &mut self,
        uid: &str,
        now: i64,
        marks: &serde_json::Map<String, serde_json::Value>,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "set": marks });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_MARK_STAR, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_mark_star_response(marks)
    }

    /// 模块 #6：/charBuild/upgradeChar（先写 WAL，再喂经验卡升级）。
    fn upgrade_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        exp_mats: &[(String, i64)],
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let mats: Vec<serde_json::Value> = exp_mats
            .iter()
            .map(|(id, count)| serde_json::json!({ "id": id, "count": count }))
            .collect();
        let payload = serde_json::json!({ "charInstId": char_inst_id, "expMats": mats });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_UPGRADE_CHAR, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.upgrade_char_response(char_inst_id, exp_mats, package.as_deref())
    }

    /// 模块 #6：/charBuild/evolveChar（先写 WAL，再精英化）。
    fn evolve_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        dest_evolve_phase: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "destEvolvePhase": dest_evolve_phase
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_EVOLVE_CHAR, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.evolve_char_response(char_inst_id, dest_evolve_phase, package.as_deref())
    }

    /// 模块 #6：/charBuild/evolveCharUseItem（先写 WAL，再用精二直升券）。
    fn evolve_char_use_item(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "charInstId": char_inst_id, "itemId": item_id, "instId": inst_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_EVOLVE_CHAR_USE_ITEM, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.evolve_char_use_item_response(char_inst_id, item_id, inst_id, now, package.as_deref())
    }

    /// 模块 #6：/charBuild/upgradeCharLevelMaxUseItem（先写 WAL，再用满级券）。
    fn upgrade_char_level_max_use_item(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "charInstId": char_inst_id, "itemId": item_id, "instId": inst_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.upgrade_char_level_max_use_item_response(char_inst_id, item_id, inst_id, now, package.as_deref())
    }

    /// 模块 #6：/charBuild/upgradeSpecializedSkillUseItem（先写 WAL，再用专精券）。
    fn upgrade_specialized_skill_use_item(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        skill_index: i64,
        item_id: &str,
        inst_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "skillIndex": skill_index,
            "itemId": item_id,
            "instId": inst_id
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.upgrade_specialized_skill_use_item_response(
            char_inst_id,
            skill_index,
            item_id,
            inst_id,
            now,
            package.as_deref(),
        )
    }

    /// 模块 #6：/charBuild/setEquipment（先写 WAL，再装备模组）。
    fn set_equipment(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let mut payload = serde_json::json!({
            "charInstId": char_inst_id,
            "equipId": equip_id
        });
        if let Some(template) = template_id {
            payload["templateId"] = serde_json::Value::String(template.to_string());
        }
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_EQUIPMENT, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_equipment_response(char_inst_id, template_id, equip_id, package.as_deref())
    }

    /// 模块 #6：/charBuild/unlockEquipment（先写 WAL，再解锁模组）。
    fn unlock_equipment(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let mut payload = serde_json::json!({
            "charInstId": char_inst_id,
            "equipId": equip_id
        });
        if let Some(template) = template_id {
            payload["templateId"] = serde_json::Value::String(template.to_string());
        }
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_UNLOCK_EQUIPMENT, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.unlock_equipment_response(char_inst_id, template_id, equip_id, package.as_deref())
    }

    /// 模块 #6：/charBuild/upgradeEquipment（先写 WAL，再升模组等级）。
    fn upgrade_equipment(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        target_level: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let mut payload = serde_json::json!({
            "charInstId": char_inst_id,
            "equipId": equip_id,
            "targetLevel": target_level
        });
        if let Some(template) = template_id {
            payload["templateId"] = serde_json::Value::String(template.to_string());
        }
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_UPGRADE_EQUIPMENT, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.upgrade_equipment_response(
            char_inst_id,
            template_id,
            equip_id,
            target_level,
            package.as_deref(),
        )
    }
    /// 模块 #7：/homeTheme/change（先写 WAL，再校验主题白名单）。
    fn set_home_theme(&mut self, uid: &str, now: i64, theme_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "themeId": theme_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_HOME_THEME, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_home_theme_response(theme_id, package.as_deref())
    }

    /// 模块 #7：/background/setBackground（先写 WAL，再校验背景白名单）。
    fn set_background(&mut self, uid: &str, now: i64, bg_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "bgId": bg_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_BACKGROUND, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_background_response(bg_id, package.as_deref())
    }

    /// 模块 #7：/setting/perf/setLowPower（先写 WAL，再写低电量开关）。
    fn set_low_power(&mut self, uid: &str, now: i64, new_value: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "newValue": new_value });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_LOW_POWER, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_low_power_response(new_value)
    }

    /// 模块 #7：/npcAudio/changeLan（先写 WAL，再校验干员/语种后写标记）。
    fn npc_audio_change_lan(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        voice_lan: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "charId": char_id, "voiceLan": voice_lan });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_NPC_AUDIO_CHANGE_LAN, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.npc_audio_change_lan_response(char_id, voice_lan, package.as_deref())
    }

    /// 模块 #7：/charRotation/setCurrent（先写 WAL，再同步整套界面配置）。
    fn char_rotation_set_current(&mut self, uid: &str, now: i64, preset_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "instId": preset_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHAR_ROTATION_SET_CURRENT, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.char_rotation_set_current_response(preset_id, package.as_deref())
    }

    /// 模块 #7：/charRotation/createPreset（先写 WAL，再新建默认预设）。
    fn char_rotation_create_preset(&mut self, uid: &str, now: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        self.log_record(now, uid, OP_CHAR_ROTATION_CREATE_PRESET, b"{}");
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.char_rotation_create_preset_response(package.as_deref())
    }

    /// 模块 #7：/charRotation/deletePreset（先写 WAL，再删预设键）。
    fn char_rotation_delete_preset(&mut self, uid: &str, now: i64, preset_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "instId": preset_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHAR_ROTATION_DELETE_PRESET, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.char_rotation_delete_preset_response(preset_id)
    }

    /// 模块 #7：/charRotation/updatePreset（先写 WAL，再按 data 覆盖预设）。
    fn char_rotation_update_preset(
        &mut self,
        uid: &str,
        now: i64,
        preset_id: &str,
        flag: i64,
        data: &serde_json::Value,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "instId": preset_id, "flag": flag, "data": data });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHAR_ROTATION_UPDATE_PRESET, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.char_rotation_update_preset_response(preset_id, flag, data, package.as_deref())
    }

    // ---------- 邮件（状态库 aux 行 "mail:<uid>"；替代原 reactor 侧 data/mails.json） ----------

    /// 读邮箱行；缺行返回 None（= 该账号尚未初始化）。
    fn mail_row(&mut self, uid: &str) -> Result<Option<Vec<MailItem>>, ShardError> {
        let Some(store) = self.store.as_ref() else {
            return Err(ShardError::unavailable("邮件存储需要分片持久化"));
        };
        let bytes = store
            .aux_get(&format!("{MAIL_ROW_PREFIX}{uid}"))
            .map_err(anyhow_to_shard)?;
        let Some(bytes) = bytes else {
            return Ok(None);
        };
        match serde_json::from_slice::<Vec<MailItem>>(&bytes) {
            Ok(list) => Ok(Some(list)),
            Err(err) => Err(ShardError::internal(format!("邮件存储损坏：{err}"))),
        }
    }

    /// 写邮箱行（整行覆盖；邮件量小，按行写即可）。
    fn mail_save_row(&mut self, uid: &str, list: &[MailItem]) -> Result<(), ShardError> {
        let bytes = serde_json::to_vec(list)
            .map_err(|err| ShardError::internal(format!("encode mail row: {err}")))?;
        let Some(store) = self.store.as_ref() else {
            return Err(ShardError::unavailable("邮件存储需要分片持久化"));
        };
        store
            .aux_set(&format!("{MAIL_ROW_PREFIX}{uid}"), &bytes)
            .map_err(anyhow_to_shard)
    }

    /// 取邮箱行；首次访问按种子模板生成（跨账号单调 mailId，最小 1000000）。
    fn mail_ensure_row(&mut self, uid: &str, now: i64) -> Result<Vec<MailItem>, ShardError> {
        if let Some(list) = self.mail_row(uid)? {
            return Ok(list);
        }
        let base = {
            let Some(store) = self.store.as_ref() else {
                return Err(ShardError::unavailable("邮件存储需要分片持久化"));
            };
            match store.aux_get(MAIL_SEQ_KEY).map_err(anyhow_to_shard)? {
                Some(bytes) => serde_json::from_slice::<i64>(&bytes).unwrap_or(999_999),
                None => 999_999,
            }
        };
        let mut next = base;
        let mut list = Vec::with_capacity(self.mail_seed.len());
        for template in &self.mail_seed {
            next += 1;
            list.push(MailItem::from_template(uid, next, template, now));
        }
        self.mail_save_row(uid, &list)?;
        if next != base {
            if let Some(store) = self.store.as_ref() {
                match serde_json::to_vec(&next) {
                    Ok(bytes) => {
                        if let Err(err) = store.aux_set(MAIL_SEQ_KEY, &bytes) {
                            tracing::warn!(error = %err, "persist mail id counter failed");
                        }
                    }
                    Err(err) => tracing::warn!(error = %err, "encode mail id counter failed"),
                }
            }
        }
        Ok(list)
    }

    /// 把旧邮件库（data/mails.json）一次性导入状态库；置导入标记后不再尝试。
    fn import_legacy_mail(&mut self, path: Option<&std::path::Path>) {
        let Some(path) = path else {
            return;
        };
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.aux_get(MAIL_IMPORTED_KEY) {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "read mail import marker failed; skipping import");
                return;
            }
        }
        if !path.exists() {
            if let Err(err) = store.aux_set(MAIL_IMPORTED_KEY, b"1") {
                tracing::warn!(error = %err, "write mail import marker failed");
            }
            return;
        }
        let bytes = match std::fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "read legacy mail store failed");
                return;
            }
        };
        let state: MailState = match serde_json::from_slice(&bytes) {
            Ok(state) => state,
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "parse legacy mail store failed; leaving file");
                return;
            }
        };
        let mut imported = 0usize;
        let mut max_id = 0i64;
        for (uid, list) in &state.user {
            let row = match serde_json::to_vec(list) {
                Ok(row) => row,
                Err(err) => {
                    tracing::warn!(uid = %uid, error = %err, "encode legacy mail row failed");
                    continue;
                }
            };
            match store.aux_set(&format!("{MAIL_ROW_PREFIX}{uid}"), &row) {
                Ok(()) => imported += 1,
                Err(err) => {
                    tracing::warn!(uid = %uid, error = %err, "import legacy mail row failed");
                    continue;
                }
            }
            if let Some(id) = list.iter().map(|mail| mail.mail_id).max() {
                max_id = max_id.max(id);
            }
        }
        if max_id > 0 {
            if let Ok(bytes) = serde_json::to_vec(&max_id) {
                if let Err(err) = store.aux_set(MAIL_SEQ_KEY, &bytes) {
                    tracing::warn!(error = %err, "import mail id counter failed");
                }
            }
        }
        if let Err(err) = store.aux_set(MAIL_IMPORTED_KEY, b"1") {
            tracing::warn!(error = %err, "write mail import marker failed");
        }
        tracing::info!(
            path = %path.display(),
            users = imported,
            "imported legacy mail store into state database"
        );
    }

    /// /mail/getMetaInfoList：元信息（响应只有 result，没有 delta）。
    fn mail_meta(&mut self, uid: &str, now: i64) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list);
        let meta = state.meta_list(uid);
        let payload = serde_json::json!({ "result": meta });
        let bytes = serde_json::to_vec(&payload)
            .map_err(|err| ShardError::internal(format!("encode mail meta: {err}")))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// /mail/listMailBox：请求三列表任一命中即返回整封邮件。
    fn mail_list(
        &mut self,
        uid: &str,
        now: i64,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list);
        let out = state.mailbox(uid, mail_ids, sys_mail_ids, survey_mail_ids);
        let normal: Vec<_> = out.iter().filter(|mail| !mail.is_survey()).collect();
        let surveys: Vec<_> = out.iter().filter_map(MailItem::as_survey_item).collect();
        let normal = serde_json::to_vec(&normal)
            .map_err(|err| ShardError::internal(format!("encode mail box: {err}")))?;
        let surveys = serde_json::to_vec(&surveys)
            .map_err(|err| ShardError::internal(format!("encode survey mail box: {err}")))?;
        Ok(ShardReply {
            bytes: Bytes::from(response::list_mail_box_body(&normal, &surveys, EMPTY_DELTA)),
            gzip: false,
        })
    }

    /// /mail/receiveMail：先在独立状态准备，再原子提交邮箱、奖励和收藏历史。
    fn mail_receive(
        &mut self,
        uid: &str,
        now: i64,
        mail_id: i64,
        request_type: Option<&str>,
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list);
        let claim = state.receive(uid, mail_id, request_type, now);
        if claim.claims.is_empty() {
            return Ok(ShardReply {
                bytes: Bytes::from(response::receive_mail_body(0, b"[]", EMPTY_DELTA)),
                gzip: false,
            });
        }
        let list = state.user.remove(uid).unwrap_or_default();
        self.mail_commit(uid, now, &list, &list, &claim, MailReplyKind::Single)
    }

    /// /mail/receiveAllMail：所有邮件和奖励作为同一事务提交。
    fn mail_receive_all(
        &mut self,
        uid: &str,
        now: i64,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list);
        let claim = state.receive_all(uid, mail_ids, sys_mail_ids, survey_mail_ids, now);
        if claim.claims.is_empty() {
            return Ok(ShardReply {
                bytes: Bytes::from(response::receive_all_mail_body(b"[]", EMPTY_DELTA)),
                gzip: false,
            });
        }
        let list = state.user.remove(uid).unwrap_or_default();
        self.mail_commit(uid, now, &list, &list, &claim, MailReplyKind::Batch)
    }

    /// /mail/removeAllReceivedMail：只删命中范围的已读邮件，保留独立收藏历史。
    fn mail_remove_all(
        &mut self,
        uid: &str,
        now: i64,
        mail_ids: &[i64],
        sys_mail_ids: &[i64],
        survey_mail_ids: &[String],
    ) -> ShardResult {
        let list = self.mail_ensure_row(uid, now)?;
        let mut state = MailState::default();
        state.user.insert(uid.to_string(), list.clone());
        let removed = state.remove_all_received(uid, mail_ids, sys_mail_ids, survey_mail_ids);
        if removed > 0 {
            let remaining = state.user.remove(uid).unwrap_or_default();
            return self.mail_commit(
                uid,
                now,
                &remaining,
                &list,
                &dtnext_mail::MailClaim::default(),
                MailReplyKind::Remove,
            );
        }
        tracing::info!(removed, "removeAllReceivedMail");
        Ok(ShardReply {
            bytes: Bytes::from(response::remove_all_received_mail_body(EMPTY_DELTA)),
            gzip: false,
        })
    }

    /// 保守兼容旧邮箱：仅成功读过/领过的普通邮件可回填，绝不从展示目录造历史。
    fn mail_collection_history(player: &mut PlayerState, list: &[MailItem]) -> BTreeSet<String> {
        let mut ids: BTreeSet<String> = player
            .get(&["dnExt", "mailCollection", "collections"])
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|value| value.as_str())
            .filter(|id| !id.is_empty())
            .map(str::to_owned)
            .collect();
        ids.extend(
            list.iter()
                .filter(|mail| !mail.is_survey() && (mail.receive_at != -1 || mail.state == 1))
                .map(|mail| mail.collection_id.as_str())
                .filter(|id| !id.is_empty())
                .map(str::to_owned),
        );
        ids
    }

    /// 邮件与玩家奖励必须落在一个 redb Immediate 事务里，不能靠“标记后回滚”补偿。
    fn mail_commit(
        &mut self,
        uid: &str,
        now: i64,
        inbox: &[MailItem],
        archive_source: &[MailItem],
        claim: &dtnext_mail::MailClaim,
        kind: MailReplyKind,
    ) -> ShardResult {
        let package = self.package.clone();
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let claimed: HashSet<i64> = claim.claims.iter().map(|(id, _)| *id).collect();
        let previously_read: Vec<_> = archive_source
            .iter()
            .filter(|mail| !claimed.contains(&mail.mail_id))
            .cloned()
            .collect();
        let previous = Self::mail_collection_history(&mut prepared, &previously_read);
        let history = Self::mail_collection_history(&mut prepared, archive_source);
        let newly_unlocked: Vec<_> = history
            .difference(&previous)
            .cloned()
            .collect();
        let rewards: Vec<_> = Self::mail_grant_items_from_rewards(&claim.items)
            .into_iter()
            .map(|item| dtnext_rules::RewardBundle::new(item.id, item.count, item.item_type))
            .collect();
        let outcome = dtnext_rules::grant::grant_rewards_with_chars(
            &mut prepared,
            package
                .as_deref()
                .ok_or_else(|| ShardError::unavailable("内容包未加载，无法领取附件"))?,
            now,
            &rewards,
        )
        .map_err(ShardError::from)?;
        if !history.is_empty() {
            prepared
                .set_value(
                    &["dnExt", "mailCollection", "collections"],
                    serde_json::json!(history),
                )
                .map_err(anyhow_to_shard)?;
        }
        // 普通附件仍按 type+id 聚合；干员保留逐次 charGet，不能把获取明细合并掉。
        let mut reward_items: Vec<serde_json::Value> = Vec::new();
        for item in &outcome.reward_items {
            if item.get("charGet").is_some_and(serde_json::Value::is_null) {
                if let Some(existing) = reward_items.iter_mut().find(|existing| {
                    existing.get("type") == item.get("type")
                        && existing.get("id") == item.get("id")
                        && existing.get("charGet").is_some_and(serde_json::Value::is_null)
                }) {
                    existing["count"] = serde_json::json!(existing["count"]
                        .as_i64()
                        .unwrap_or(0)
                        .saturating_add(item["count"].as_i64().unwrap_or(0)));
                    continue;
                }
            }
            reward_items.push(item.clone());
        }
        let items = serde_json::to_vec(&reward_items)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let mut staged = PlayerWorker::new(prepared, package);
        let part = staged.take_delta_part();
        let encoded = match kind {
            MailReplyKind::Single => response::receive_mail_body(0, &items, part.as_bytes()),
            MailReplyKind::Batch => response::receive_all_mail_body(&items, part.as_bytes()),
            MailReplyKind::Remove => response::remove_all_received_mail_body(part.as_bytes()),
        };
        let bytes = if newly_unlocked.is_empty() {
            encoded
        } else {
            let mut body: serde_json::Value = serde_json::from_slice(&encoded)
                .map_err(|err| ShardError::internal(err.to_string()))?;
            body["pushMessage"] = serde_json::json!(newly_unlocked
                .iter()
                .map(|id| serde_json::json!({
                    "path": "unlockMailCollection", "payload": { "collectionId": id },
                }))
                .collect::<Vec<_>>());
            serde_json::to_vec(&body).map_err(|err| ShardError::internal(err.to_string()))?
        };
        let parts = staged.player.take_full_partitions();
        let row = serde_json::to_vec(inbox)
            .map_err(|err| ShardError::internal(format!("encode mail row: {err}")))?;
        let store = self
            .store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("邮件存储需要分片持久化"))?;
        // 当前工作区已经包含 seq < next_seq 的所有操作；与邮箱一起提交这个恢复边界。
        store
            .db
            .save_player_and_aux_durable(
                uid,
                store.next_seq,
                &parts,
                &[],
                &[(format!("{MAIL_ROW_PREFIX}{uid}"), row)],
            )
            .map_err(anyhow_to_shard)?;
        store.dirty.remove(uid);
        store.full_save.remove(uid);
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.player = staged.player;
        player.cache = None;
        player.building_cache = None;
        tracing::info!(uid, claims = claim.claims.len(), items = outcome.items.len(), "mail transaction committed");
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #6：邮件附件发放（先写 WAL，再按条目入账）。
    fn mail_grant_items(
        &mut self,
        uid: &str,
        now: i64,
        items: &[MailGrantItem],
        all: bool,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload_items: Vec<serde_json::Value> = items
            .iter()
            .map(|item| {
                serde_json::json!({
                    "type": item.item_type,
                    "id": item.id,
                    "count": item.count,
                })
            })
            .collect();
        let payload = serde_json::json!({ "items": payload_items });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_GRANT_MAIL_ITEMS, &payload);
        let rewards: Vec<dtnext_rules::RewardBundle> = items
            .iter()
            .map(|item| {
                dtnext_rules::RewardBundle::new(item.id.clone(), item.count, item.item_type.clone())
            })
            .collect();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.mail_grant_items_response(now, &rewards, all)
    }

    /// 邮件附件（MailReward）→ 分片入账条目（过滤空 id / 非正数量）。
    fn mail_grant_items_from_rewards(items: &[dtnext_mail::MailReward]) -> Vec<MailGrantItem> {
        items
            .iter()
            .filter(|item| item.count > 0 && !item.id.is_empty())
            .map(|item| MailGrantItem {
                id: item.id.clone(),
                count: item.count,
                item_type: item.ty.clone(),
            })
            .collect()
    }

    /// 模块 #8：/quest/squadFormation（准备成功并写 WAL 后覆盖编队槽位；WAL op=89）。
    fn squad_formation(&mut self, uid: &str, now: i64, squad_id: i64, slots: &serde_json::Value) -> ShardResult {
        self.commit_quest_request(uid, now, OP_SQUAD_FORMATION, |player, _| {
            player.squad_formation_response(squad_id, slots)
        })
    }

    /// 模块 #8：/quest/changeSquadName（准备成功并写 WAL 后写编队名；WAL op=90）。
    fn change_squad_name(&mut self, uid: &str, now: i64, squad_id: i64, name: &str) -> ShardResult {
        self.commit_quest_request(uid, now, OP_CHANGE_SQUAD_NAME, |player, _| {
            player.change_squad_name_response(squad_id, name)
        })
    }

    /// 模块 #8：/quest/unlockHideStage（准备成功并写 WAL 后解锁隐藏关；WAL op=91）。
    fn unlock_hide_stage(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        self.commit_quest_request(uid, now, OP_UNLOCK_HIDE_STAGE, |player, package| { player.unlock_hide_stage_response(stage_id, package) })
    }

    /// 模块 #8：/quest/editStageSixStarTag（词条保存；WAL op=275）。
    fn edit_stage_six_star_tag(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        selected: &[String],
    ) -> ShardResult {
        self.commit_user_request(uid, now, OP_EDIT_SIX_STAR_TAG,
            serde_json::json!({ "stageId": stage_id, "selected": selected }),
            |player, package| player.edit_stage_six_star_tag_response(stage_id, selected, package))
    }

    /// 模块 #8：/quest/confirmSixStarReward（里程碑领奖；WAL op=276）。
    fn confirm_six_star_reward(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
    ) -> ShardResult {
        self.commit_user_request(uid, now, OP_CONFIRM_SIX_STAR_REWARD,
            serde_json::json!({ "groupId": group_id, "rewardIds": reward_ids }),
            |player, package| player.confirm_six_star_reward_response(now, group_id, reward_ids, package))
    }

    /// 模块 #8：/quest/finishStoryStage（准备成功并写 WAL 后结算首通奖励；WAL op=92）。
    fn finish_story_stage(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        self.commit_quest_request(uid, now, OP_FINISH_STORY_STAGE, |player, package| { player.finish_story_stage_response(now, stage_id, package) })
    }

    /// 模块 #9：/reslock/*（准备态通过后才记 WAL 和搬动物品；WAL op=96）。
    fn reslock(
        &mut self,
        uid: &str,
        now: i64,
        kind: dtnext_rules::ReslockKind,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> ShardResult {
        let payload = serde_json::json!({
            "op": kind.wire(),
            "itemId": item_id,
            "instId": inst_id,
            "count": count,
            "reslockVersion": 2,
        });
        self.commit_prepared_request(uid, now, OP_RESLOCK, payload, |player, package| {
            player.reslock_response(kind, item_id, inst_id, count, now, package)
        })
    }

    /// 勋章领奖和布局写入同样按准备、记录、发布顺序提交。
    fn medal_reward(&mut self, uid: &str, now: i64, medal_id: &str, group: &str) -> ShardResult {
        self.commit_mission_medal_request(uid, now, OP_MEDAL_REWARD,
            serde_json::json!({ "medalId": medal_id, "group": group }),
            |player, package| player.medal_reward_response(now, medal_id, group, package))
    }

    fn medal_set_custom_data(
        &mut self, uid: &str, index: Option<&str>, data: &serde_json::Value,
    ) -> ShardResult {
        self.commit_mission_medal_request(uid, 0, OP_MEDAL_SET_CUSTOM,
            serde_json::json!({ "index": index, "data": data }),
            |player, _| player.medal_set_custom_data_response(index, data))
    }

    /// 模块 #9：/businessCard/editNameCard（先写 WAL，再写 nameCardStyle；WAL op=99）。
    fn edit_name_card(
        &mut self,
        uid: &str,
        now: i64,
        flag: i64,
        content: &serde_json::Value,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "flag": flag, "content": content });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_EDIT_NAME_CARD, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.edit_name_card_response(flag, content, package.as_deref())
    }

    /// 签到和团队领奖使用相同的准备、WAL、提交顺序。
    fn check_in(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request(uid, now, OP_CHECK_IN, serde_json::json!({}),
            |player, package| player.check_in_response(now, package))
    }

    fn long_term_check_in_reward(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_LONG_TERM_CHECK_IN_REWARD,
            serde_json::json!({ "groupId": group_id }),
            |player, package| player.long_term_check_in_reward_response(now, group_id, package))
    }

    fn cg_get_collection(&mut self, uid: &str) -> ShardResult {
        let list = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::cg_collection(&mut player.player)
        };
        let cg_list = serde_json::to_vec(&list)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.tower_part(uid);
        Ok(ShardReply {
            bytes: Bytes::from(response::cg_get_collection_body(&cg_list, part.as_bytes())),
            gzip: false,
        })
    }

    fn cg_add_collection(&mut self, uid: &str, now: i64, cg_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_CG_COLLECTION,
            serde_json::json!({ "action": "add", "cgId": cg_id }),
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法校验 CG"))?;
                let list = dtnext_rules::add_cg_collection(&mut player.player, package, cg_id)
                    .map_err(ShardError::from)?;
                let cg_list = serde_json::to_vec(&list)
                    .map_err(|err| ShardError::internal(err.to_string()))?;
                let part = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::cg_add_collection_body(&cg_list, part.as_bytes())),
                    gzip: false,
                })
            })
    }

    fn cg_remove_collection(&mut self, uid: &str, now: i64, cg_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_CG_COLLECTION,
            serde_json::json!({ "action": "remove", "cgId": cg_id }),
            |player, _package| {
                let list = dtnext_rules::remove_cg_collection(&mut player.player, cg_id)
                    .map_err(ShardError::from)?;
                let cg_list = serde_json::to_vec(&list)
                    .map_err(|err| ShardError::internal(err.to_string()))?;
                let part = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::cg_remove_collection_body(&cg_list, part.as_bytes())),
                    gzip: false,
                })
            })
    }

    fn mainline_clue_mark(
        &mut self,
        uid: &str,
        now: i64,
        clue_id: &str,
        read: bool,
    ) -> ShardResult {
        self.commit_user_request(uid, now, OP_MAINLINE_CLUE,
            serde_json::json!({ "id": clue_id, "read": read }),
            move |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法校验主线线索"))?;
                dtnext_rules::mark_mainline_clue_read(&mut player.player, package, clue_id)
                    .map_err(ShardError::from)?;
                let part = player.take_delta_part();
                let body = if read {
                    response::mainline_clue_read_body(part.as_bytes())
                } else {
                    response::mainline_clue_unlock_body(part.as_bytes())
                };
                Ok(ShardReply {
                    bytes: Bytes::from(body),
                    gzip: false,
                })
            })
    }

    fn mainline_clue_rewards(&mut self, uid: &str, now: i64, ids: &[String]) -> ShardResult {
        self.commit_user_request(uid, now, OP_MAINLINE_CLUE,
            serde_json::json!({ "ids": ids }),
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法结算主线线索奖励"))?;
                let items = dtnext_rules::claim_mainline_clue_rewards(
                    &mut player.player,
                    package,
                    now,
                    ids,
                )
                .map_err(ShardError::from)?;
                let items = PlayerWorker::granted_items_json(&items)?;
                let part = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::mainline_clue_rewards_body(&items, part.as_bytes())),
                    gzip: false,
                })
            })
    }

    fn pin_special_operator(&mut self, uid: &str, now: i64, inst_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_PIN_SPECIAL_OPERATOR,
            serde_json::json!({ "instId": inst_id }),
            |player, _package| {
                let changed = dtnext_rules::pin_special_operator(&mut player.player, inst_id)
                    .map_err(ShardError::from)?;
                tracing::info!(inst_id, changed, "pinSpecialOperator");
                let part = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::troop_pin_special_operator_body(part.as_bytes())),
                    gzip: false,
                })
            })
    }

    fn team_collection_reward(&mut self, uid: &str, now: i64, reward_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_TEAM_COLLECTION_REWARD, serde_json::json!({"rewardId": reward_id}),
            |player, package| player.team_collection_reward_response(now, reward_id, package))
    }

    /// 低频写操作先在副本完成校验和响应编码，成功后才记录 WAL 并提交。
    fn commit_user_request(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        _request: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        let keys: Vec<String> = staged.player.persist_dirty_partitions()
            .into_iter().map(str::to_string).collect();
        let mut partitions = serde_json::Map::new();
        let player = self.players.get_mut(uid).expect("player was prepared");
        for key in keys {
            let value = staged.player.get(&[&key]);
            if value != player.player.get(&[&key]) {
                if let Some(value) = value { partitions.insert(key, value); }
            }
        }
        if !partitions.is_empty() {
            let payload = serde_json::to_vec(&serde_json::json!({"operation": operation, "partitions": partitions}))
                .map_err(|error| ShardError::internal(error.to_string()))?;
            self.log_record(now, uid, persist::OP_USER_COMMIT_V2, &payload);
        }
        // 响应可能消费了既有待发 delta，即使业务值未变也要提交其发送边界。
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.player = staged.player;
        player.cache = None;
        player.building_cache = None;
        Ok(reply)
    }

    /// 任务域提交结果而非重算奖励：失败或无变化不落 WAL，追加成功才发布候选状态。
    fn commit_quest_request(
        &mut self, uid: &str, now: i64, op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        let keys: Vec<String> = staged.player.persist_dirty_partitions().into_iter().map(str::to_owned).collect();
        let mut parts = serde_json::Map::new();
        let player = self.players.get_mut(uid).expect("prepared quest player");
        for key in keys {
            let after = staged.player.get(&[&key]);
            if after != player.player.get(&[&key]) {
                if let Some(after) = after { parts.insert(key, after); }
            }
        }
        if !parts.is_empty() {
            let bytes = serde_json::to_vec(&serde_json::json!({"questVersion": 2, "partitions": parts}))
                .map_err(|error| ShardError::internal(error.to_string()))?;
            self.store.as_mut().ok_or_else(|| ShardError::unavailable("任务持久化不可用"))?
                .append_checked(now, uid, op, &bytes).map_err(anyhow_to_shard)?;
        }
        let player = self.players.get_mut(uid).expect("prepared quest player");
        player.player = staged.player;
        player.cache = None;
        player.building_cache = None;
        Ok(reply)
    }

    /// 任务与勋章先完成规则和响应编码；日志追加失败时不发布候选状态。
    fn commit_mission_medal_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        payload["missionMedalVersion"] = serde_json::json!(2);
        let bytes = serde_json::to_vec(&payload)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        if let Some(store) = self.store.as_mut() {
            store.append_checked(now, uid, op, &bytes).map_err(anyhow_to_shard)?;
        }
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.player = staged.player;
        player.cache = None;
        player.building_cache = None;
        Ok(reply)
    }

    fn commit_prepared_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        let bytes = serde_json::to_vec(&payload)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        self.log_record(now, uid, op, &bytes);
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.player = staged.player;
        player.cache = None;
        player.building_cache = None;
        Ok(reply)
    }

    /// 寻访随机结果由准备态返回到 WAL；响应编码失败时不提交任何玩家变更。
    fn commit_gacha_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, &mut Option<serde_json::Value>) -> ShardResult,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut staged = PlayerWorker::new(prepared, self.package.clone());
        let mut payload = None;
        let reply = action(&mut staged, &mut payload)?;
        if let Some(mut payload) = payload {
            if payload.get("gachaVersion").is_none() {
                payload["gachaVersion"] = serde_json::json!(2);
            }
            let bytes = serde_json::to_vec(&payload)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            if let Some(store) = self.store.as_mut() {
                store.append_checked(now, uid, op, &bytes).map_err(anyhow_to_shard)?;
            }
        }
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.player = staged.player;
        player.cache = None;
        player.building_cache = None;
        Ok(reply)
    }

    fn commit_story_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        mut payload: serde_json::Value,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        payload["storyReviewVersion"] = serde_json::json!(2);
        self.commit_prepared_request(uid, now, op, payload, action)
    }

    /// 模块 #10：/storyreview/markStoryAcceKnown（WAL op=102）。
    fn story_review_mark_acce_known(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_story_request(uid, now, OP_STORY_REVIEW_MARK_ACCE_KNOWN,
            serde_json::json!({}), |player, _| player.story_review_mark_acce_known_response())
    }

    /// 模块 #10：/storyreview/readStory（先写 WAL，再累加 rc / 事件驱动补建条目；WAL op=103）。
    fn story_review_read(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        self.commit_story_request(uid, now, OP_STORY_REVIEW_READ,
            serde_json::json!({ "storyId": story_id }),
            |player, package| player.story_review_read_response(now, story_id, package))
    }

    /// 模块 #10：/storyreview/unlockStoryByCoin（先写 WAL，再扣碎片解锁；WAL op=104）。
    fn story_review_unlock(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        self.commit_story_request(uid, now, OP_STORY_REVIEW_UNLOCK_BY_COIN,
            serde_json::json!({ "storyId": story_id }),
            |player, package| player.story_review_unlock_response(now, story_id, package))
    }

    /// 模块 #10：/storyreview/rewardGroup（先写 WAL，再发组奖励；WAL op=105）。
    fn story_review_reward_group(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_story_request(uid, now, OP_STORY_REVIEW_REWARD_GROUP,
            serde_json::json!({ "groupId": group_id }),
            |player, package| player.story_review_reward_group_response(now, group_id, package))
    }

    /// 模块 #10：/storyreview/trailReward（先写 WAL，再发试玩奖励；WAL op=106）。
    fn story_review_trail_reward(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
    ) -> ShardResult {
        self.commit_story_request(uid, now, OP_STORY_REVIEW_TRAIL_REWARD,
            serde_json::json!({ "groupId": group_id, "rewardIdList": reward_ids }),
            |player, package| player.story_review_trail_reward_response(now, group_id, reward_ids, package))
    }

    /// 模块 #10：/story/finishStory（先写 WAL，再写 status.flags；WAL op=107）。
    fn finish_story(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        self.commit_story_request(uid, now, OP_FINISH_STORY,
            serde_json::json!({ "storyId": story_id }),
            |player, package| player.finish_story_response(now, story_id, package))
    }

    /// 模块 #12：/gacha/syncNormalGacha（WAL op=110）。
    fn recruit_sync(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_gacha_request(uid, now, OP_RECRUIT_SYNC, |staged, wal_payload| {
            let changed = {
                let player = &mut *staged;
                dtnext_rules::sync_normal_gacha(&mut player.player, now)
                    .map_err(ShardError::from)?
            };
            *wal_payload = Some(serde_json::json!({}));
            tracing::info!(changed, "syncNormalGacha");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::sync_normal_gacha_body(part.as_bytes())),
                gzip: false,
            })
        })
    }

    /// 模块 #12：/gacha/cancelNormalGacha（WAL op=111）。
    fn recruit_cancel(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        let package = self.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_CANCEL, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let tags = {
                let player = &mut *staged;
                dtnext_rules::cancel_normal_gacha(&mut player.player, &package, now, slot_id, None)
                    .map_err(ShardError::from)?
            };
            let payload =
                serde_json::to_vec(&serde_json::json!({ "slotId": slot_id, "tags": tags }))
                    .unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(slot_id, tags = tags.len(), "cancelNormalGacha");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::cancel_normal_gacha_body(0, part.as_bytes())),
                gzip: false,
            })
        })
    }

    /// 模块 #12：/gacha/buyRecruitSlot（WAL op=112）。
    fn recruit_buy_slot(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        let package = self.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_BUY_SLOT, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let tags = {
                let player = &mut *staged;
                dtnext_rules::buy_recruit_slot(&mut player.player, &package, slot_id, None)
                    .map_err(ShardError::from)?
            };
            let payload =
                serde_json::to_vec(&serde_json::json!({ "slotId": slot_id, "tags": tags }))
                    .unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(slot_id, "buyRecruitSlot");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::buy_recruit_slot_body(part.as_bytes())),
                gzip: false,
            })
        })
    }

    /// 模块 #12：/gacha/normalGacha（WAL op=113）。
    fn recruit_normal(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: i64,
        tag_list: &[i64],
        duration: i64,
    ) -> ShardResult {
        let package = self.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_NORMAL, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let tags = {
                let player = &mut *staged;
                dtnext_rules::normal_gacha(
                    &mut player.player,
                    &package,
                    now,
                    slot_id,
                    tag_list,
                    duration,
                    None,
                )
                .map_err(ShardError::from)?
            };
            let payload = serde_json::to_vec(&serde_json::json!({
                "slotId": slot_id,
                "tagList": tag_list,
                "duration": duration,
                "tags": tags,
            }))
            .unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(slot_id, duration, tags = tags.len(), "normalGacha");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::normal_gacha_body(part.as_bytes())),
                gzip: false,
            })
        })
    }

    /// 模块 #12：/gacha/boostNormalGacha（WAL op=114）。
    fn recruit_boost(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        let package = self.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_BOOST, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            {
                let player = &mut *staged;
                dtnext_rules::boost_normal_gacha(&mut player.player, &package, now, slot_id)
                    .map_err(ShardError::from)?;
            }
            let payload =
                serde_json::to_vec(&serde_json::json!({ "slotId": slot_id })).unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(slot_id, "boostNormalGacha");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::boost_normal_gacha_body(0, part.as_bytes())),
                gzip: false,
            })
        })
    }

    /// 模块 #12：/gacha/finishNormalGacha（WAL op=115）。
    fn recruit_finish(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        let package = self.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_FINISH, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::finish_normal_gacha(&mut player.player, &package, now, slot_id, None)
                    .map_err(ShardError::from)?
            };
            let payload = serde_json::to_vec(&serde_json::json!({
                "slotId": slot_id,
                "charId": outcome.record.char_id,
                "filterTags": outcome.record.filter_tags,
                "tags": outcome.record.tags,
            }))
            .unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(
                slot_id,
                char_id = outcome.char_get.char_id,
                is_new = outcome.char_get.is_new,
                "finishNormalGacha"
            );
            let items = PlayerWorker::granted_items_json(&outcome.char_get.items)?;
            let item_get: serde_json::Value =
                serde_json::from_slice(&items).unwrap_or(serde_json::Value::Null);
            let mut char_get = serde_json::Map::new();
            char_get.insert(
                "charInstId".to_string(),
                serde_json::json!(outcome.char_get.char_inst_id),
            );
            char_get.insert(
                "charId".to_string(),
                serde_json::json!(outcome.char_get.char_id),
            );
            char_get.insert(
                "isNew".to_string(),
                serde_json::json!(outcome.char_get.is_new),
            );
            char_get.insert("itemGet".to_string(), item_get);
            if let Some(potent) = outcome.char_get.potent {
                char_get.insert(
                    "potent".to_string(),
                    serde_json::json!({ "delta": potent.delta, "now": potent.now }),
                );
            }
            let char_get =
                serde_json::to_vec(&serde_json::Value::Object(char_get)).unwrap_or_default();
            // 本次招募首次点亮的累计型勋章（带奖励组才推）：官服在完成事件同一响应里弹 medalFinish，
            // 这里与 syncData 的 reward-group 口径一致；重放路径不发响应、不推。
            let push_message = if outcome.finished_medals.is_empty() {
                b"[]".to_vec()
            } else {
                serde_json::to_vec(&serde_json::json!([{
                    "path": "medalFinish",
                    "payload": { "idList": outcome.finished_medals },
                }]))
                .unwrap_or_else(|_| b"[]".to_vec())
            };
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::finish_normal_gacha_body(
                    0,
                    &char_get,
                    &push_message,
                    part.as_bytes(),
                )),
                gzip: false,
            })
        })
    }

    /// 模块 #12：/gacha/refreshTags（WAL op=116）。
    fn recruit_refresh_tags(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        let package = self.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_REFRESH_TAGS, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::refresh_normal_tags(&mut player.player, &package, slot_id, None, None)
                    .map_err(ShardError::from)?
            };
            let payload = serde_json::to_vec(&serde_json::json!({
                "slotId": slot_id,
                "tags": outcome.tags,
                "stock": outcome.stock,
            }))
            .unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(slot_id, consumed = outcome.stock.is_some(), "refreshTags");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::refresh_tags_body(part.as_bytes())),
                gzip: false,
            })
        })
    }

    /// 模块 #13：/retro/unlockRetroBlock（WAL op=117）。
    /// 模块 #15：/activity/getChainLogInReward（先写 WAL，再领连签当日奖励；WAL op=122）。
    fn chain_login_reward(&mut self, uid: &str, now: i64, index: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let reward = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::chain_login_reward(&mut player.player, &package, now, index)
                .map_err(ShardError::from)?
        };
        let payload =
            serde_json::to_vec(&serde_json::json!({ "index": index })).unwrap_or_default();
        self.log_record(now, uid, OP_CHAIN_LOGIN_REWARD, &payload);
        tracing::info!(index, claimed = reward.is_some(), "getChainLogInReward");
        let reward_json = Self::single_item_json(reward.as_ref())?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::activity_get_chain_log_in_reward_body(
                &reward_json,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #15：/activity/getChainLogInFinalRewards（先写 WAL，再领连签终奖；WAL op=123）。
    fn chain_login_final_rewards(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let rewards = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::chain_login_final_rewards(&mut player.player, &package, now)
                .map_err(ShardError::from)?
        };
        self.log_record(now, uid, OP_CHAIN_LOGIN_FINAL_REWARDS, b"{}");
        tracing::info!(items = rewards.len(), "getChainLogInFinalRewards");
        let rewards_json = Self::granted_items_json(&rewards)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::activity_get_chain_log_in_final_rewards_body(
                &rewards_json,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #15：/activity/getOpenServerCheckInReward（先写 WAL，再领累计签到；WAL op=124）。
    fn open_server_checkin_reward(&mut self, uid: &str, now: i64, index: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理开服签到请求"))?;
        let reward = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::open_server_checkin_reward(&mut player.player, &package, now, index)
                .map_err(ShardError::from)?
        };
        let payload =
            serde_json::to_vec(&serde_json::json!({ "index": index })).unwrap_or_default();
        self.log_record(now, uid, OP_OPEN_SERVER_CHECKIN_REWARD, &payload);
        tracing::info!(
            index,
            claimed = reward.is_some(),
            "getOpenServerCheckInReward"
        );
        let reward_json = Self::single_item_json(reward.as_ref())?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::activity_get_open_server_check_in_reward_body(
                &reward_json,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 单个奖励序列化（None → JSON null）。
    fn single_item_json(item: Option<&dtnext_rules::GrantedItem>) -> Result<Vec<u8>, ShardError> {
        match item {
            Some(item) => serde_json::to_vec(&item.to_json())
                .map_err(|err| ShardError::internal(err.to_string())),
            None => Ok(b"null".to_vec()),
        }
    }

    /// 模块 #15：/invite/switchInviteAccept（WAL op=125）。
    fn invite_switch_accept(
        &mut self,
        uid: &str,
        now: i64,
        invite_type: &str,
        invite_id: &str,
        operate: i64,
    ) -> ShardResult {
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::switch_invite_accept(&mut player.player, invite_type, invite_id, operate)
                .map_err(ShardError::from)?
        };
        let payload = serde_json::to_vec(&serde_json::json!({
            "inviteType": invite_type,
            "inviteId": invite_id,
            "operate": operate,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_INVITE_SWITCH_ACCEPT, &payload);
        tracing::info!(
            invite_type,
            invite_id,
            operate,
            changed,
            "switchInviteAccept"
        );
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::invite_switch_accept_body(0, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #15：/invite/processInvite（WAL op=126）。
    fn invite_process(
        &mut self,
        uid: &str,
        now: i64,
        invite_type: &str,
        invite_id: &str,
        from_uid: &str,
        from_idx: i64,
    ) -> ShardResult {
        let removed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::process_invite(
                &mut player.player,
                invite_type,
                invite_id,
                from_uid,
                from_idx,
            )
            .map_err(ShardError::from)?
        };
        let payload = serde_json::to_vec(&serde_json::json!({
            "inviteType": invite_type,
            "inviteId": invite_id,
            "fromUid": from_uid,
            "fromIdx": from_idx,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_INVITE_PROCESS, &payload);
        tracing::info!(
            invite_type,
            invite_id,
            from_uid,
            from_idx,
            removed,
            "processInvite"
        );
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::invite_process_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #16：/templateTrap/setTrapSquad（WAL op=127）。
    fn template_trap_set_trap_squad(
        &mut self,
        uid: &str,
        now: i64,
        trap_domain_id: Option<&str>,
        trap_squad: Option<&[String]>,
    ) -> ShardResult {
        let (applied, changed) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let outcome =
                dtnext_rules::set_trap_squad(&mut player.player, trap_domain_id, trap_squad)
                    .map_err(ShardError::from)?;
            (outcome.applied, outcome.changed)
        };
        let domain_id = trap_domain_id.unwrap_or_default();
        let squad: Vec<String> = trap_squad.map(<[String]>::to_vec).unwrap_or_default();
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({
                "trapDomainId": domain_id,
                "trapSquad": squad,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TEMPLATE_TRAP_SET_SQUAD, &payload);
        }
        tracing::info!(trap_domain_id = domain_id, applied, changed, "setTrapSquad");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        let mut bytes: Vec<u8> = Vec::new();
        if applied {
            let echo = serde_json::to_vec(&serde_json::json!({
                "trapDomainId": domain_id,
                "trapSquad": squad,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            let head = echo.strip_suffix(&[b'}']).unwrap_or(&echo);
            bytes.extend_from_slice(head);
            bytes.extend_from_slice(b",\"playerDataDelta\":{");
        } else {
            bytes.extend_from_slice(b"{\"result\":1,\"playerDataDelta\":{");
        }
        bytes.extend_from_slice(part.as_bytes());
        bytes.extend_from_slice(b"}}");
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #16：/performanceStory/startStory（WAL op=128）。
    fn performance_story_start(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let changed = dtnext_rules::start_story(&mut staged.player, package.as_deref(), story_id)
            .map_err(ShardError::from)?;
        let part = staged.take_delta_part();
        let reply = ShardReply {
            bytes: Bytes::from(response::performance_story_start_story_body(part.as_bytes())),
            gzip: false,
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({ "storyId": story_id }))
                .map_err(|error| ShardError::internal(error.to_string()))?;
            if let Some(store) = self.store.as_mut() {
                store.append_checked(now, uid, OP_PERFORMANCE_STORY_START, &payload)
                    .map_err(anyhow_to_shard)?;
            }
        }
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.player = staged.player;
        if changed {
            player.cache = None;
            player.building_cache = None;
        }
        tracing::info!(story_id, changed, "startPerformanceStory");
        Ok(reply)
    }

    /// 模块 #16：/vecBreakV2/getSeasonRecord（只读）。
    fn vec_break_season_record(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let seasons = dtnext_rules::season_record(&mut player.player, package.as_deref(), now)
            .map_err(ShardError::from)?;
        let seasons_json =
            serde_json::to_vec(&seasons).map_err(|err| ShardError::internal(err.to_string()))?;
        let season_count = seasons.as_object().map(|map| map.len()).unwrap_or(0);
        let part = player.take_delta_part();
        tracing::info!(season_count, "vecBreakSeasonRecord");
        Ok(ShardReply {
            bytes: Bytes::from(response::vec_break_v2_get_season_record_body(
                &seasons_json,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 手拼 depot 详情响应：凭证体 + playerDataDelta（详情端点没有可展开的 response layout）。
    fn depot_merged_body(body: serde_json::Value, part: &str) -> Result<Vec<u8>, ShardError> {
        let mut body = body;
        let delta: serde_json::Value = serde_json::from_str(&format!("{{{part}}}"))
            .unwrap_or_else(|_| serde_json::json!({ "modified": {}, "deleted": {} }));
        let map = body
            .as_object_mut()
            .ok_or_else(|| ShardError::internal("depot 响应体不是对象"))?;
        map.insert("playerDataDelta".to_string(), delta);
        serde_json::to_vec(&body).map_err(|err| ShardError::internal(err.to_string()))
    }

    /// 模块 #18：/tower/createGame（WAL op=134；未知塔/无层 → 200 result:1）。
    fn tower_create_game(
        &mut self,
        uid: &str,
        now: i64,
        tower: &str,
        is_hard: bool,
    ) -> ShardResult {
        let applied = {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::create_game(&mut player.player, package.as_deref(), tower, is_hard, now)
                .map_err(ShardError::from)?
        };
        if applied {
            let payload = serde_json::to_vec(&serde_json::json!({
                "tower": tower,
                "isHard": is_hard,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_CREATE_GAME, &payload);
        }
        tracing::info!(tower, is_hard, applied, "towerCreateGame");
        let part = self.tower_part(uid);
        tower_plain_body(applied, &part)
    }

    /// 模块 #18：/tower/initGodCard（WAL op=135）。
    fn tower_init_god_card(&mut self, uid: &str, now: i64, god_card_id: &str) -> ShardResult {
        {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::init_god_card(&mut player.player, package.as_deref(), god_card_id)
                .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({ "godCardId": god_card_id }))
            .unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_INIT_GOD_CARD, &payload);
        tracing::info!(god_card_id, "towerInitGodCard");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/initGame（WAL op=136）。
    fn tower_init_game(
        &mut self,
        uid: &str,
        now: i64,
        strategy: &str,
        tactical: &serde_json::Value,
    ) -> ShardResult {
        {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::init_game(&mut player.player, package.as_deref(), strategy, tactical)
                .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({
            "strategy": strategy,
            "tactical": tactical,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_INIT_GAME, &payload);
        tracing::info!(strategy, "towerInitGame");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/initCard（WAL op=137；空槽位 → 200 result:1）。
    fn tower_init_card(&mut self, uid: &str, now: i64, slots: &serde_json::Value) -> ShardResult {
        let slots = tower_slots(slots);
        let applied = {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::init_card(&mut player.player, package.as_deref(), &slots)
                .map_err(ShardError::from)?
        };
        if applied {
            let payload = serde_json::to_vec(&serde_json::json!({
                "slots": slots
                    .iter()
                    .map(|slot| serde_json::json!({
                        "charInstId": slot.char_inst_id,
                        "skillIndex": slot.skill_index,
                        "currentEquip": slot.current_equip,
                    }))
                    .collect::<Vec<_>>(),
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_INIT_CARD, &payload);
        }
        tracing::info!(slots = slots.len(), applied, "towerInitCard");
        let part = self.tower_part(uid);
        tower_plain_body(applied, &part)
    }

    /// 模块 #18：/tower/battleStart（WAL op=138；登记战斗凭证）。
    fn tower_battle_start(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::battle_start(&mut player.player, stage_id).map_err(ShardError::from)?;
        }
        let payload =
            serde_json::to_vec(&serde_json::json!({ "stageId": stage_id })).unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_BATTLE_START, &payload);
        tracing::info!(stage_id, "towerBattleStart");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/battleFinish（WAL op=139；只记解密结论 + 种子）。
    fn tower_battle_finish(&mut self, uid: &str, now: i64, data: &str) -> ShardResult {
        let seed = self.tower_seed_for(uid, now, "battleFinish");
        let package = self.package.clone();
        let login_time = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::login_time_of(&mut player.player)
        };
        let outcome = {
            let player = self
                .players
                .get_mut(uid)
                .expect("player entry was just ensured");
            dtnext_rules::battle_finish(
                &mut player.player,
                package.as_deref(),
                login_time,
                data,
                seed,
            )
            .map_err(ShardError::from)?
        };
        if !outcome.decrypt_failed {
            // WAL 只记解密结论：trap 存 [id, alias] 对；drop/reward/isNewRecord 由同种子重放重现。
            let trap: Vec<serde_json::Value> = outcome
                .trap
                .iter()
                .map(|trap| serde_json::json!([trap.id, trap.alias]))
                .collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "completeState": outcome.complete_state,
                "trap": trap,
                "seed": seed,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_BATTLE_FINISH, &payload);
        }
        tracing::info!(
            passed = outcome.passed,
            decrypt_failed = outcome.decrypt_failed,
            "towerBattleFinish"
        );
        let trap_json = serde_json::to_vec(
            &outcome
                .trap
                .iter()
                .map(dtnext_rules::TrapInfo::to_json)
                .collect::<Vec<_>>(),
        )
        .map_err(|err| ShardError::internal(err.to_string()))?;
        let drop_json = serde_json::to_vec(
            &outcome
                .drop
                .iter()
                .map(dtnext_rules::TallyDrop::to_json)
                .collect::<Vec<_>>(),
        )
        .map_err(|err| ShardError::internal(err.to_string()))?;
        let reward_json = serde_json::to_vec(&outcome.reward.to_json())
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.tower_part(uid);
        Self::tower_bytes(response::tower_battle_finish_body(
            &drop_json,
            outcome.is_new_record,
            &trap_json,
            &reward_json,
            b"[]",
            b"\"\"",
            part.as_bytes(),
        ))
    }

    /// 模块 #18：/tower/recruit（WAL op=140；每层两轮，第二轮回 STANDBY）。
    fn tower_recruit(&mut self, uid: &str, now: i64, char_id: &str, give_up: bool) -> ShardResult {
        let seed = self.tower_seed_for(uid, now, "recruit");
        {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::recruit(
                &mut player.player,
                package.as_deref(),
                char_id,
                give_up,
                now,
                seed,
            )
            .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({
            "charId": char_id,
            "giveUp": give_up,
            "seed": seed,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_RECRUIT, &payload);
        tracing::info!(char_id, give_up, "towerRecruit");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/chooseSubGodCard（WAL op=141）。
    fn tower_choose_sub_god_card(
        &mut self,
        uid: &str,
        now: i64,
        sub_god_card_id: &str,
    ) -> ShardResult {
        {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::choose_sub_god_card(
                &mut player.player,
                package.as_deref(),
                sub_god_card_id,
            )
            .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({ "subGodCardId": sub_god_card_id }))
            .unwrap_or_default();
        self.log_record(now, uid, OP_TOWER_CHOOSE_SUB_GOD_CARD, &payload);
        tracing::info!(sub_god_card_id, "towerChooseSubGodCard");
        let part = self.tower_part(uid);
        tower_plain_body(true, &part)
    }

    /// 模块 #18：/tower/settleGame（WAL op=142；结算后清空对局）。
    fn tower_settle_game(&mut self, uid: &str, now: i64) -> ShardResult {
        let outcome = {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::settle_game(&mut player.player, package.as_deref(), now)
                .map_err(ShardError::from)?
        };
        let part = self.tower_part(uid);
        if !is_empty_part(&part) {
            self.log_record(now, uid, OP_TOWER_SETTLE_GAME, b"{}");
        }
        tracing::info!(
            cleared_layers = outcome.cleared_layers,
            granted = outcome.granted.len(),
            "towerSettleGame"
        );
        Self::tower_bytes(response::tower_settle_game_body(now, part.as_bytes()))
    }

    /// 模块 #18：/tower/layerReward（WAL op=143）。
    fn tower_layer_reward(
        &mut self,
        uid: &str,
        now: i64,
        tower: Option<&str>,
        layers: &serde_json::Value,
    ) -> ShardResult {
        let items = {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::layer_reward(
                &mut player.player,
                package.as_deref(),
                tower,
                Some(layers),
                now,
            )
            .map_err(ShardError::from)?
        };
        let part = self.tower_part(uid);
        if !is_empty_part(&part) {
            let payload = serde_json::to_vec(&serde_json::json!({
                "tower": tower,
                "layers": layers,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_LAYER_REWARD, &payload);
        }
        tracing::info!(
            layers = layers.as_array().map(|list| list.len()).unwrap_or(0),
            items = items.len(),
            "towerLayerReward"
        );
        let js = Self::granted_items_json(&items)?;
        Self::tower_bytes(response::tower_layer_reward_body(&js, part.as_bytes()))
    }

    /// 模块 #18：/tower/seasonMissonsAward（WAL op=144）。
    fn tower_season_mission_award(
        &mut self,
        uid: &str,
        now: i64,
        mission_ids: &[String],
    ) -> ShardResult {
        let items = {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let wanted = if mission_ids.is_empty() {
                None
            } else {
                Some(mission_ids)
            };
            dtnext_rules::season_mission_award(&mut player.player, package.as_deref(), wanted, now)
                .map_err(ShardError::from)?
        };
        let part = self.tower_part(uid);
        if !items.is_empty() {
            let payload = serde_json::to_vec(&serde_json::json!({ "missionIds": mission_ids }))
                .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_SEASON_MISSION_AWARD, &payload);
        }
        tracing::info!(
            mission_ids = mission_ids.len(),
            items = items.len(),
            "towerSeasonMissionAward"
        );
        let js = Self::granted_items_json(&items)?;
        Self::tower_bytes(response::tower_season_missons_award_body(
            &js,
            part.as_bytes(),
        ))
    }

    /// 模块 #18：/tower/sweepGame（WAL op=145；需 canSweep，itemId 可省略）。
    fn tower_sweep_game(
        &mut self,
        uid: &str,
        now: i64,
        tower: Option<&str>,
        is_hard: Option<bool>,
        item_id: Option<&str>,
    ) -> ShardResult {
        let outcome = {
            let package = self.package.clone();
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::sweep_game(
                &mut player.player,
                package.as_deref(),
                tower,
                is_hard,
                item_id,
                now,
            )
            .map_err(ShardError::from)?
        };
        let part = self.tower_part(uid);
        if outcome.ok {
            let payload = serde_json::to_vec(&serde_json::json!({
                "tower": tower,
                "isHard": is_hard,
                "itemId": item_id,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_TOWER_SWEEP_GAME, &payload);
        }
        tracing::info!(ok = outcome.ok, tower = %outcome.tower, "towerSweepGame");
        if !outcome.ok {
            return tower_plain_body(false, &part);
        }
        let reward = serde_json::to_vec(&outcome.reward.to_json())
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let tower_json = serde_json::to_vec(&serde_json::json!(outcome.tower))
            .map_err(|err| ShardError::internal(err.to_string()))?;
        Self::tower_bytes(response::tower_sweep_game_body(
            &reward,
            now,
            &tower_json,
            outcome.is_hard,
            outcome.best,
            part.as_bytes(),
        ))
    }

    /// 取玩家 delta 内层（无脏分区时空增量）。
    fn tower_part(&mut self, uid: &str) -> String {
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.take_delta_part()
    }

    /// 随机种子：WAL 序号 + now + tag 的 FNV-1a；重放不重算（种子已记入 payload）。
    fn tower_seed_for(&mut self, uid: &str, now: i64, tag: &str) -> u64 {
        let seq = match self.store.as_ref() {
            Some(store) => store.next_seq,
            None => {
                self.synthesis_seq = self.synthesis_seq.wrapping_add(1);
                self.synthesis_seq
            }
        };
        dtnext_rules::tower_seed(uid, seq, now, tag)
    }

    fn tower_bytes(bytes: Vec<u8>) -> ShardResult {
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }
    /// 模块 #19：/shop/* 列表投影（只读；静态售卖表 + 存档已购 + 空字段补齐）。
    fn shop_list(
        &mut self,
        uid: &str,
        now: i64,
        kind: &str,
        char_id_list: Option<Vec<String>>,
    ) -> ShardResult {
        let Some(kind) = dtnext_rules::ShopListKind::from_wire(kind) else {
            return Err(ShardError::internal(format!(
                "unknown shop list kind: {kind}"
            )));
        };
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let gacha = self.gacha.clone();
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut rotated = false;
        if matches!(
            kind,
            dtnext_rules::ShopListKind::Low
                | dtnext_rules::ShopListKind::High
                | dtnext_rules::ShopListKind::Classic
                | dtnext_rules::ShopListKind::Extra
        ) {
            rotated |=
                dtnext_rules::refresh_monthly_shop(&mut prepared, now).map_err(ShardError::from)?;
        }
        if kind == dtnext_rules::ShopListKind::Low {
            rotated |= dtnext_rules::refresh_ls_shop(&mut prepared, &tables, now)
                .map_err(ShardError::from)?;
        }
        if kind == dtnext_rules::ShopListKind::Gp {
            rotated |= dtnext_rules::refresh_gp_shop(&mut prepared, &tables, now)
                .map_err(ShardError::from)?;
        }
        if kind == dtnext_rules::ShopListKind::Social {
            rotated |= dtnext_rules::credit_shop::refresh_daily(&mut prepared, now)
                .map_err(ShardError::from)?;
        }
        let _ = char_id_list;
        let body = tables.list_body(
            kind,
            package.as_deref(),
            &mut prepared,
            now,
            gacha.as_deref(),
        );
        if rotated {
            let outcome = dtnext_rules::BuyOutcome {
                accepted: true,
                ..Default::default()
            };
            let op = if kind == dtnext_rules::ShopListKind::Gp {
                OP_SHOP_REFRESH_GP
            } else {
                OP_SHOP_REFRESH_MONTHLY
            };
            self.commit_shop_result(
                uid,
                now,
                op,
                &outcome,
                prepared,
                serde_json::json!({"list":format!("{kind:?}")}),
            )?;
        }
        let part = self.tower_part(uid);
        let bytes = Self::depot_merged_body(body, &part)?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #19：/shop/getGoodPurchaseState（只读；扁平 goodId→1/-1）。
    fn shop_purchase_state(
        &mut self,
        uid: &str,
        good_id_map: Option<serde_json::Value>,
    ) -> ShardResult {
        let tables = self.shop.clone().unwrap_or_default();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = tables.purchase_state(&mut player.player, good_id_map.as_ref());
        let count = body
            .get("result")
            .and_then(serde_json::Value::as_object)
            .map(|map| map.len())
            .unwrap_or(0);
        let part = player.take_delta_part();
        tracing::info!(count, "shop getGoodPurchaseState");
        let bytes = Self::depot_merged_body(body, &part)?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #19：/shop/getCashGoodPurchaseResult（只读；回填 CASH.info）。
    fn shop_cash_purchase_result(&mut self, uid: &str) -> ShardResult {
        let tables = self.shop.clone().unwrap_or_default();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = tables.cash_purchase_result(&mut player.player);
        let part = player.take_delta_part();
        let bytes = Self::depot_merged_body(body, &part)?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #19：/shop/checkForbidden（只读；正常账号两个空数组）。
    fn shop_check_forbidden(&mut self, uid: &str) -> ShardResult {
        let tables = self.shop.clone().unwrap_or_default();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = tables.check_forbidden();
        let part = player.take_delta_part();
        let bytes = Self::depot_merged_body(body, &part)?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 8 个同构商店的响应体（result + items + delta）。
    fn shop_store_body(
        kind: dtnext_rules::ShopListKind,
        result: i64,
        items: &[u8],
        part: &str,
    ) -> Vec<u8> {
        use dtnext_rules::ShopListKind as K;
        let delta = part.as_bytes();
        match kind {
            K::High => response::shop_buy_high_good_body(result, items, delta),
            K::Classic => response::shop_buy_classic_good_body(result, items, delta),
            K::Extra => response::shop_buy_extra_good_body(result, items, delta),
            K::Lmtgs => response::shop_buy_lmtgs_good_body(result, items, delta),
            K::Epgs => response::shop_buy_epgs_good_body(result, items, delta),
            K::Rep => response::shop_buy_rep_good_body(result, items, delta),
            K::Social => response::shop_buy_social_good_body(result, items, delta),
            _ => response::shop_buy_low_good_body(result, items, delta),
        }
    }

    /// 模块 #19：/shop/buy*Good 同构商店购买（Low/High/Classic/Extra/LMTGS/EPGS/REP/Social）。
    fn commit_shop_result(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        outcome: &dtnext_rules::BuyOutcome,
        mut prepared: PlayerState,
        request: serde_json::Value,
    ) -> Result<(), ShardError> {
        if !outcome.accepted {
            return Err(ShardError::from(RuleError::bad_request(
                "商品不可购买、已达限购或余额不足",
            )));
        }
        let player = self.players.get_mut(uid).expect("shop player was prepared");
        let mut receipt =
            shop_wal::receipt(&mut player.player, &mut prepared).map_err(anyhow_to_shard)?;
        receipt["request"] = request;
        let bytes = serde_json::to_vec(&receipt)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        if let Some(store) = self.store.as_mut() {
            store
                .append_checked(now, uid, op, &bytes)
                .map_err(anyhow_to_shard)?;
        }
        let player = self.players.get_mut(uid).expect("shop player was prepared");
        player.player = prepared;
        player.cache = None;
        player.building_cache = None;
        Ok(())
    }

    fn shop_buy_good(
        &mut self,
        uid: &str,
        now: i64,
        kind: &str,
        good_id: &str,
        count: i64,
    ) -> ShardResult {
        let Some(list_kind) = dtnext_rules::ShopListKind::from_wire(kind) else {
            return Err(ShardError::internal(format!(
                "unknown shop list kind: {kind}"
            )));
        };
        let Some(op) = shop_buy_op(list_kind) else {
            return Err(ShardError::internal(format!(
                "shop kind {kind} has no buy endpoint"
            )));
        };
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let gacha = self.gacha.clone();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::buy_store_good(
                &mut prepared,
                package.as_deref(),
                now,
                &tables,
                gacha.as_deref(),
                list_kind,
                good_id,
                count,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            op,
            &outcome,
            prepared,
            serde_json::json!({
                "kind": kind,
                "goodId": good_id,
                "count": count,
            }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(
            kind,
            good_id,
            count,
            accepted = outcome.accepted,
            "shopBuyGood"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let result = i64::from(!outcome.accepted);
        Self::tower_bytes(Self::shop_store_body(list_kind, result, &items, &part))
    }

    /// 模块 #19：/shop/buyCashGood（外部支付未接入；shop_free_cash 关闭时业务拒绝）。
    fn shop_buy_cash_good(&mut self, uid: &str, now: i64, good_id: &str) -> ShardResult {
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let free_cash = self.shop_free_cash;
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::buy_cash_good(
                &mut prepared,
                package.as_deref(),
                now,
                &tables,
                good_id,
                free_cash,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            OP_SHOP_BUY_CASH_GOOD,
            &outcome,
            prepared,
            serde_json::json!({ "goodId": good_id }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(good_id, accepted = outcome.accepted, "shopBuyCashGood");
        let items = Self::granted_items_json(&outcome.items)?;
        let result = i64::from(!outcome.accepted);
        Self::tower_bytes(response::shop_buy_cash_good_body(
            result,
            &items,
            part.as_bytes(),
        ))
    }

    /// 模块 #19：/shop/buyFurniGood（COIN_FURN=3401 / DIAMOND=4002）。
    fn shop_buy_furni_good(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        buy_count: i64,
        cost_type: Option<&str>,
    ) -> ShardResult {
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::buy_furni_good(
                &mut prepared,
                package.as_deref(),
                now,
                &tables,
                good_id,
                buy_count,
                cost_type,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            OP_SHOP_BUY_FURNI_GOOD,
            &outcome,
            prepared,
            serde_json::json!({
                "goodId": good_id,
                "buyCount": buy_count,
                "costType": cost_type,
            }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(
            good_id,
            buy_count,
            accepted = outcome.accepted,
            "shopBuyFurniGood"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let result = i64::from(!outcome.accepted);
        Self::tower_bytes(response::shop_buy_furni_good_body(
            result,
            &items,
            part.as_bytes(),
        ))
    }

    /// 模块 #19：/shop/buyFurniGroup（整组家具；全成或全败）。
    fn shop_buy_furni_group(
        &mut self,
        uid: &str,
        now: i64,
        group_id: Option<&str>,
        goods: &serde_json::Value,
        cost_type: Option<&str>,
    ) -> ShardResult {
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::buy_furni_group(
                &mut prepared,
                package.as_deref(),
                now,
                &tables,
                group_id,
                goods,
                cost_type,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            OP_SHOP_BUY_FURNI_GROUP,
            &outcome,
            prepared,
            serde_json::json!({
                "groupId": group_id,
                "goods": goods,
                "costType": cost_type,
            }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(group_id, accepted = outcome.accepted, "shopBuyFurniGroup");
        let items = Self::granted_items_json(&outcome.items)?;
        let result = i64::from(!outcome.accepted);
        Self::tower_bytes(response::shop_buy_furni_group_body(
            result,
            &items,
            part.as_bytes(),
        ))
    }

    /// 模块 #19：/shop/buySkinGood（响应只有 delta；静态表价或 SS_<skinId> 动态价）。
    fn shop_buy_skin_good(&mut self, uid: &str, now: i64, good_id: &str) -> ShardResult {
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::buy_skin_good(
                &mut prepared,
                package.as_deref(),
                now,
                &tables,
                good_id,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            OP_SHOP_BUY_SKIN_GOOD,
            &outcome,
            prepared,
            serde_json::json!({ "goodId": good_id }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(good_id, skin = ?outcome.skin_id, accepted = outcome.accepted, "shopBuySkinGood");
        Self::tower_bytes(response::shop_buy_skin_good_body(part.as_bytes()))
    }

    /// 模块 #19：/shop/buyGachaSkinGood（无盲盒数据，恒业务拒绝 + skinId null）。
    fn shop_buy_gacha_skin_good(&mut self, _uid: &str, _now: i64, _good_id: &str) -> ShardResult {
        Err(ShardError::from(RuleError::bad_request(
            "当前没有已配置的盲盒皮肤商品",
        )))
    }

    /// 模块 #19：/shop/buyGPGood（外部支付未接入；shop_free_cash 关闭时业务拒绝）。
    fn shop_buy_gp_good(&mut self, uid: &str, now: i64, good_id: &str) -> ShardResult {
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let free_cash = self.shop_free_cash;
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::buy_gp_good(
                &mut prepared,
                package.as_deref(),
                now,
                &tables,
                good_id,
                free_cash,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            OP_SHOP_BUY_GP_GOOD,
            &outcome,
            prepared,
            serde_json::json!({ "goodId": good_id }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(good_id, accepted = outcome.accepted, "shopBuyGPGood");
        let items = Self::granted_items_json(&outcome.items)?;
        let result = i64::from(!outcome.accepted);
        Self::tower_bytes(response::shop_buy_gp_good_body(
            result,
            &items,
            part.as_bytes(),
        ))
    }

    /// 模块 #19：/shop/buyGPGoodWithTicket（组合包票券按 Usage 里的价格抵扣）。
    fn shop_buy_gp_good_with_ticket(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        ticket_id: &str,
    ) -> ShardResult {
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::buy_gp_good_with_ticket(
                &mut prepared,
                package.as_deref(),
                now,
                &tables,
                good_id,
                ticket_id,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            OP_SHOP_BUY_GP_GOOD_WITH_TICKET,
            &outcome,
            prepared,
            serde_json::json!({
                "goodId": good_id,
                "ticketId": ticket_id,
            }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(
            good_id,
            ticket_id,
            accepted = outcome.accepted,
            "shopBuyGPGoodWithTicket"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let result = i64::from(!outcome.accepted);
        Self::tower_bytes(response::shop_buy_gp_good_with_ticket_body(
            result,
            &items,
            part.as_bytes(),
        ))
    }

    /// 模块 #19：/shop/decomposePotentialItem|decomposeClassicPotentialItem（潜能道具 → 转换物）。
    fn shop_decompose_potential(
        &mut self,
        uid: &str,
        now: i64,
        classic: bool,
        char_inst_ids: &[String],
    ) -> ShardResult {
        let Some(package) = self.package.clone() else {
            return Err(ShardError::internal("内容包未加载，无法分解潜能道具"));
        };
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::decompose_potential_item(
                &mut prepared,
                &package,
                now,
                classic,
                char_inst_ids,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            if classic {
                OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL
            } else {
                OP_SHOP_DECOMPOSE_POTENTIAL
            },
            &outcome,
            prepared,
            serde_json::json!({
                "classic": classic,
                "charInstIds": char_inst_ids,
            }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(
            classic,
            count = char_inst_ids.len(),
            accepted = outcome.accepted,
            "shopDecomposePotential"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let body = if classic {
            response::shop_decompose_classic_potential_item_body(&items, part.as_bytes())
        } else {
            response::shop_decompose_potential_item_body(&items, part.as_bytes())
        };
        Self::tower_bytes(body)
    }

    /// 模块 #19：/shop/useVoucherSkin（皮肤凭证；响应只有 delta）。
    fn shop_use_voucher_skin(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        skin_id: Option<&str>,
        item_id: Option<&str>,
        inst_id: Option<i64>,
    ) -> ShardResult {
        let package = self.package.clone();
        let tables = self.shop.clone().unwrap_or_default();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::use_voucher_skin(
                &mut prepared,
                package.as_deref(),
                now,
                &tables,
                good_id,
                skin_id,
                item_id,
                inst_id,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        self.commit_shop_result(
            uid,
            now,
            OP_SHOP_USE_VOUCHER_SKIN,
            &outcome,
            prepared,
            serde_json::json!({
                "goodId": good_id,
                "skinId": skin_id,
                "itemId": item_id,
                "instId": inst_id,
            }),
        )?;
        let part = self.tower_part(uid);
        tracing::info!(good_id, skin = ?outcome.skin_id, accepted = outcome.accepted, "shopUseVoucherSkin");
        Self::tower_bytes(response::shop_use_voucher_skin_body(part.as_bytes()))
    }

    // 其它历史模式仍使用此兼容值；危机合约实时开局改为独立战斗号。
    const CRISIS_BATTLE_ID: &'static str = "abcdefgh-1234-5678-a1b2c3d4e5f6";

    /// 危机合约结果收据：先准备/编码，再追加 WAL，最后发布状态。
    /// 收据复用已验证的分区差异编码，重放不重新解释已退市的赛季数据。
    fn crisis_transaction(
        &mut self, uid: &str, now: i64, op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let initial = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(initial, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        let player = self.players.get_mut(uid).expect("crisis player prepared");
        let receipt = shop_wal::receipt(&mut player.player, &mut staged.player)
            .map_err(anyhow_to_shard)?;
        let changed = receipt.get("ops").and_then(serde_json::Value::as_array)
            .is_some_and(|ops| !ops.is_empty());
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({"crisisVersion":1,"receipt":receipt}))
                .map_err(|e| ShardError::internal(e.to_string()))?;
            if let Some(store) = self.store.as_mut() {
                store.append_checked(now, uid, op, &payload).map_err(anyhow_to_shard)?;
            }
        }
        let player = self.players.get_mut(uid).expect("crisis player prepared");
        player.player = staged.player;
        player.cache = None;
        player.building_cache = None;
        Ok(reply)
    }

    fn crisis_get_info(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_GET_INFO, |player, _| {
            let out = dtnext_rules::v1_get_info(&mut player.player, &tables, now);
            let data = serde_json::to_vec(&out.data).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_get_info_body(out.ts, &data, player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_battle_start(&mut self, uid: &str, now: i64, stage_id: &str, rune: Vec<String>, used_assist: bool) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        let battle_id = training_battle_id(now, uid);
        self.crisis_transaction(uid, now, OP_CRISIS_BATTLE_START, |player, _| {
            dtnext_rules::crisis::v1_battle_start_live(&mut player.player, &tables, now, stage_id, &rune, used_assist, &battle_id)
                .map_err(ShardError::from)?;
            let id = serde_json::to_vec(&battle_id).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_battle_start_body(0, &id, br#""abcde""#, br#""abcdefg""#, player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_battle_finish(&mut self, uid: &str, now: i64, data: &str) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        let season_id = tables.v1_season_id();
        self.crisis_transaction(uid, now, OP_CRISIS_BATTLE_FINISH, |player, package| {
            let before = crisis_assist_count(&mut player.player, "CrisisUseAssist", &season_id);
            let out = dtnext_rules::crisis::v1_battle_finish_live(&mut player.player, &tables, now, Some(data))
                .map_err(ShardError::from)?;
            settle_crisis_assist_event(&mut player.player, package, now, "CrisisUseAssist", &season_id, before)
                .map_err(ShardError::from)?;
            let update = serde_json::to_vec(&serde_json::json!({"point":{"before":out.before,"after":out.after}}))
                .map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_battle_finish_body(0, out.score, &update, player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_challenge_reward(&mut self, uid: &str, now: i64, season_id: &str, task_id: Option<&str>, point_id: Option<&str>, claim_all: bool) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        let op = if claim_all { OP_CRISIS_CHALLENGE_REWARD_ALL } else if point_id.is_some() { OP_CRISIS_CHALLENGE_REWARD_POINT } else { OP_CRISIS_CHALLENGE_REWARD_TASK };
        self.crisis_transaction(uid, now, op, |player, _| {
            let state = &mut player.player;
            let out = if claim_all {
                dtnext_rules::crisis::v1_challenge_reward_all_live(state, &tables, now, season_id)
            } else if let Some(id) = point_id {
                dtnext_rules::crisis::v1_challenge_reward_point_live(state, &tables, now, season_id, id)
            } else {
                dtnext_rules::crisis::v1_challenge_reward_task_live(state, &tables, now, season_id, task_id.unwrap_or_default())
            }.map_err(ShardError::from)?;
            let items = Self::granted_items_json(&out.items)?;
            let part = player.take_delta_part();
            Self::tower_bytes(match op {
                OP_CRISIS_CHALLENGE_REWARD_ALL => response::crisis_challenge_reward_all_body(&items, part.as_bytes()),
                OP_CRISIS_CHALLENGE_REWARD_POINT => response::crisis_challenge_reward_point_body(&items, part.as_bytes()),
                _ => response::crisis_challenge_reward_task_body(&items, part.as_bytes()),
            })
        })
    }

    fn crisis_get_good_list(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        let package = self.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::crisis::shop::list(&mut player.player, package.as_deref(), &tables, now, false).map_err(ShardError::from)?;
        Self::crisis_good_list_bytes(&body, &player.take_delta_part(), false)
    }

    fn crisis_buy_goods(&mut self, uid: &str, now: i64, good_id: &str, count: i64, perm: Option<i64>) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_BUY_GOODS, |player, package| {
            let out = dtnext_rules::crisis::shop::buy(&mut player.player, package, &tables, now, false, good_id, count, perm).map_err(ShardError::from)?;
            Self::tower_bytes(response::crisis_buy_goods_body(&Self::granted_items_json(&out.items)?, player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_get_all_items(&mut self, uid: &str, _now: i64) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::v1_get_all_items(&mut player.player);
        let shop = serde_json::to_vec(&body["shop"]).map_err(|e| ShardError::internal(e.to_string()))?;
        let boxes = serde_json::to_vec(&body["box"]).map_err(|e| ShardError::internal(e.to_string()))?;
        Self::tower_bytes(response::crisis_get_all_items_body(&shop, &boxes, player.take_delta_part().as_bytes()))
    }

    fn crisis_unlock_map_rank(&mut self, uid: &str, now: i64, map_id: &str) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_UNLOCK_MAP_RANK, |player, _| {
            dtnext_rules::crisis::v1_unlock_map_rank_live(&mut player.player, &tables, map_id).map_err(ShardError::from)?;
            Self::tower_bytes(response::crisis_unlock_map_rank_body(player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_unlock_rune(&mut self, uid: &str, now: i64, season_id: &str, rune_id: &str) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_UNLOCK_RUNE, |player, _| {
            dtnext_rules::crisis::v1_unlock_rune_live(&mut player.player, &tables, season_id, rune_id).map_err(ShardError::from)?;
            Self::tower_bytes(response::crisis_unlock_rune_body(player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_good_list_bytes(body: &serde_json::Value, part: &str, v2: bool) -> ShardResult {
        let permanent = serde_json::to_vec(&body["permanent"]).map_err(|e| ShardError::internal(e.to_string()))?;
        let season = serde_json::to_vec(&body["season"]).map_err(|e| ShardError::internal(e.to_string()))?;
        let progress = serde_json::to_vec(&body["progressGoodList"]).map_err(|e| ShardError::internal(e.to_string()))?;
        Self::tower_bytes(if v2 { response::crisis_v2_get_good_list_body(&permanent, &season, &progress, part.as_bytes()) }
            else { response::crisis_get_good_list_body(&permanent, &season, &progress, part.as_bytes()) })
    }

    fn crisis_v2_get_info(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_GET_INFO, |player, _| {
            let out = dtnext_rules::v2_get_info(&mut player.player, &tables, now);
            let info = serde_json::to_vec(&out.info).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_v2_get_info_body(out.ts, &info, player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_v2_battle_start(&mut self, uid: &str, now: i64, map_id: &str, rune_slots: Vec<String>, used_assist: bool) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        let battle_id = training_battle_id(now, uid);
        self.crisis_transaction(uid, now, OP_CRISIS_V2_BATTLE_START, |player, _| {
            dtnext_rules::crisis::v2_battle_start_live(&mut player.player, &tables, now, map_id, &rune_slots, used_assist, &battle_id)
                .map_err(ShardError::from)?;
            let id = serde_json::to_vec(&battle_id).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_v2_battle_start_body(0, &id, player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_v2_battle_finish(&mut self, uid: &str, now: i64, battle_data: &str, battle_log: &str) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        let season_id = tables.v2_season_id();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_BATTLE_FINISH, |player, package| {
            let before = crisis_assist_count(&mut player.player, "CrisisV2UseAssist", &season_id);
            let out = dtnext_rules::v2_battle_finish(&mut player.player, &tables, now, Some(battle_data), Some(battle_log))
                .map_err(ShardError::from)?;
            settle_crisis_assist_event(&mut player.player, package, now, "CrisisV2UseAssist", &season_id, before).map_err(ShardError::from)?;
            let map = serde_json::to_vec(&out.map_id).unwrap();
            let runes = serde_json::to_vec(&out.rune_ids).unwrap();
            let record = serde_json::to_vec(&out.score_record).unwrap();
            let current = serde_json::to_vec(&out.score_current).unwrap();
            let count = serde_json::to_vec(&out.rune_count).unwrap();
            Self::tower_bytes(response::crisis_v2_battle_finish_body(0, &map, &runes, out.is_new_record, &record, &current, &count, b"[]", b"[]", now, player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_v2_get_snapshot(&mut self, uid: &str, _now: i64) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::v2_get_snapshot();
        let simple = serde_json::to_vec(&body["simple"]).unwrap();
        let detail = serde_json::to_vec(&body["detail"]).unwrap();
        Self::tower_bytes(response::crisis_v2_get_snapshot_body(&simple, &detail, player.take_delta_part().as_bytes()))
    }

    fn crisis_v2_get_good_list(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        let package = self.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::crisis::shop::list(&mut player.player, package.as_deref(), &tables, now, true).map_err(ShardError::from)?;
        Self::crisis_good_list_bytes(&body, &player.take_delta_part(), true)
    }

    fn crisis_v2_buy_good(&mut self, uid: &str, now: i64, good_id: &str, count: i64, perm: Option<i64>) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_BUY_GOOD, |player, package| {
            let out = dtnext_rules::crisis::shop::buy(&mut player.player, package, &tables, now, true, good_id, count, perm).map_err(ShardError::from)?;
            Self::tower_bytes(response::crisis_v2_buy_good_body(&Self::granted_items_json(&out.items)?, player.take_delta_part().as_bytes()))
        })
    }

    fn crisis_v2_confirm_missions(&mut self, uid: &str, now: i64, map_id: Option<&str>, missions: serde_json::Value) -> ShardResult {
        let tables = self.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_CONFIRM_MISSIONS, |player, package| {
            let out = dtnext_rules::v2_confirm_missions(&mut player.player, package, &tables, now, map_id, &missions).map_err(ShardError::from)?;
            let rewards = Self::granted_items_json(&out.items)?;
            Self::tower_bytes(response::crisis_v2_confirm_missions_body(&rewards, player.take_delta_part().as_bytes()))
        })
    }
    /// 单次抽卡的 charGet JSON（charInstId/charId/isNew/itemGet[/potent]）。
    fn char_get_json(outcome: &dtnext_rules::CharGetOutcome) -> Result<Vec<u8>, ShardError> {
        let items = PlayerWorker::granted_items_json(&outcome.items)?;
        let item_get: serde_json::Value =
            serde_json::from_slice(&items).unwrap_or(serde_json::Value::Null);
        let mut map = serde_json::Map::new();
        map.insert(
            "charInstId".to_string(),
            serde_json::json!(outcome.char_inst_id),
        );
        map.insert(
            "charId".to_string(),
            serde_json::Value::String(outcome.char_id.clone()),
        );
        map.insert("isNew".to_string(), serde_json::json!(outcome.is_new));
        map.insert("itemGet".to_string(), item_get);
        if let Some(potent) = &outcome.potent {
            map.insert(
                "potent".to_string(),
                serde_json::json!({ "delta": potent.delta, "now": potent.now }),
            );
        }
        serde_json::to_vec(&serde_json::Value::Object(map))
            .map_err(|err| ShardError::internal(err.to_string()))
    }

    /// 模块 #21：/gacha/advancedGacha（高级寻访单抽；WAL op=182）。
    fn gacha_advanced(
        &mut self,
        uid: &str,
        now: i64,
        pool_id: &str,
        use_tkt: i64,
        item_id: Option<&str>,
    ) -> ShardResult {
        let package = self.package.clone();
        let gacha = self.gacha.clone();
        self.commit_gacha_request(uid, now, OP_GACHA_ADVANCED, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let gacha = gacha.clone();
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::gacha::advanced_gacha_v3(
                    &mut player.player,
                    &package,
                    gacha.as_deref(),
                    now,
                    pool_id,
                    use_tkt,
                    item_id,
                    None,
                    None,
                    rand::random::<u64>(),
                )
                .map_err(ShardError::from)?
            };
            let pity = outcome.pity;
            let outcome = outcome.chars;
            let char_id = outcome
                .first()
                .map(|item| item.char_id.clone())
                .unwrap_or_default();
            let payload = serde_json::to_vec(&serde_json::json!({
                "gachaVersion": 3,
                "pity": pity,
                "poolId": pool_id,
                "useTkt": use_tkt,
                "itemId": item_id,
                "charIds": [char_id],
            }))
            .unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(pool = pool_id, char_id = %char_id, "advancedGacha");
            let char_get = match outcome.first() {
                Some(item) => Self::char_get_json(item)?,
                None => return Err(ShardError::internal("寻访未返回干员")),
            };
            let player = &mut *staged;
            let part = player.take_delta_part();
            Self::tower_bytes(response::advanced_gacha_body(0, &char_get, part.as_bytes()))
        })
    }

    /// 模块 #21：/gacha/tenAdvancedGacha（高级寻访十连；WAL op=183）。
    fn gacha_ten_advanced(
        &mut self,
        uid: &str,
        now: i64,
        pool_id: &str,
        use_tkt: i64,
        item_list: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        let gacha = self.gacha.clone();
        self.commit_gacha_request(uid, now, OP_GACHA_TEN_ADVANCED, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let gacha = gacha.clone();
            let pairs = gacha_item_pairs(item_list);
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::gacha::ten_advanced_gacha_v3(
                    &mut player.player,
                    &package,
                    gacha.as_deref(),
                    now,
                    pool_id,
                    use_tkt,
                    &pairs,
                    None,
                    None,
                    rand::random::<u64>(),
                )
                .map_err(ShardError::from)?
            };
            let pity = outcome.pity;
            let outcome = outcome.chars;
            let char_ids: Vec<String> = outcome.iter().map(|item| item.char_id.clone()).collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "gachaVersion": 3,
                "pity": pity,
                "poolId": pool_id,
                "useTkt": use_tkt,
                "itemList": item_list,
                "charIds": char_ids,
            }))
            .unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(pool = pool_id, count = char_ids.len(), "tenAdvancedGacha");
            let mut list = Vec::with_capacity(outcome.len());
            for item in &outcome {
                let bytes = Self::char_get_json(item)?;
                list.push(serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null));
            }
            let body = serde_json::to_vec(&serde_json::Value::Array(list)).unwrap_or_default();
            let player = &mut *staged;
            let part = player.take_delta_part();
            Self::tower_bytes(response::ten_advanced_gacha_body(0, &body, part.as_bytes()))
        })
    }

    /// 模块 #21：/gacha/getPoolDetail（卡池详情；只读，不写 WAL）。
    fn gacha_pool_detail(
        &mut self,
        uid: &str,
        pool_id: &str,
        group_type: Option<i64>,
    ) -> ShardResult {
        if !matches!(group_type.unwrap_or(0), 0..=4) {
            return Err(ShardError::from(dtnext_rules::RuleError::bad_request(
                "未知卡池详情分组",
            )));
        }
        let gacha = self.gacha.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let detail = dtnext_rules::pool_detail(gacha.as_deref(), &mut player.player, pool_id)
            .map_err(ShardError::from)?;
        let has_rate_up = dtnext_rules::gacha::pool_has_rate_up(
            gacha.as_deref(), &mut player.player, pool_id,
        ).map_err(ShardError::from)?;
        let part = player.take_delta_part();
        let body =
            serde_json::to_vec(&detail).map_err(|err| ShardError::internal(err.to_string()))?;
        Self::tower_bytes(response::get_pool_detail_body(
            &body,
            group_type.unwrap_or(0),
            has_rate_up,
            part.as_bytes(),
        ))
    }

    /// 模块 #21：/gacha/choosePoolUp（选择卡池 UP；WAL op=184）。
    fn gacha_choose_pool_up(
        &mut self,
        uid: &str,
        now: i64,
        pool_id: &str,
        choose_char: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        let gacha = self.gacha.clone();
        self.commit_gacha_request(uid, now, OP_GACHA_CHOOSE_POOL_UP, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let gacha = gacha.clone();
            let applied = {
                let player = &mut *staged;
                dtnext_rules::choose_pool_up(
                    gacha.as_deref(),
                    &package,
                    &mut player.player,
                    pool_id,
                    choose_char,
                )
                .map_err(ShardError::from)?
            };
            if applied {
                let payload = serde_json::to_vec(&serde_json::json!({
                    "poolId": pool_id,
                    "chooseChar": choose_char,
                }))
                .unwrap_or_default();
                *wal_payload = Some(
                    serde_json::from_slice(&payload)
                        .map_err(|error| ShardError::internal(error.to_string()))?,
                );
            }
            tracing::info!(pool = pool_id, applied, "choosePoolUp");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Self::tower_bytes(response::choose_pool_up_body(
                if applied { 0 } else { 1 },
                part.as_bytes(),
            ))
        })
    }

    /// 模块 #21：/gacha/getFreeChar（限定池 300 抽赠送；WAL op=185）。
    fn gacha_free_char(&mut self, uid: &str, now: i64, pool_id: &str) -> ShardResult {
        let package = self.package.clone();
        let gacha = self.gacha.clone();
        self.commit_gacha_request(uid, now, OP_GACHA_FREE_CHAR, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let gacha = gacha.clone();
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::gacha::claim_free_char_v3(
                    &mut player.player,
                    &package,
                    gacha.as_deref(),
                    now,
                    pool_id,
                )
                .map_err(ShardError::from)?
            };
            let result = if outcome.is_some() { 0 } else { 1 };
            let items = match &outcome {
                Some(get) => {
                    let char_get: serde_json::Value =
                        serde_json::from_slice(&Self::char_get_json(get)?)
                            .map_err(|error| ShardError::internal(error.to_string()))?;
                    serde_json::to_vec(&serde_json::json!([{
                        "type": "CHAR", "id": get.char_id, "count": 1, "charGet": char_get,
                    }]))
                    .map_err(|error| ShardError::internal(error.to_string()))?
                }
                None => b"[]".to_vec(),
            };
            if outcome.is_some() {
                let payload = serde_json::to_vec(&serde_json::json!({ "poolId": pool_id, "gachaVersion": 3 }))
                    .unwrap_or_default();
                *wal_payload = Some(
                    serde_json::from_slice(&payload)
                        .map_err(|error| ShardError::internal(error.to_string()))?,
                );
            }
            tracing::info!(pool = pool_id, claimed = outcome.is_some(), "getFreeChar");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Self::tower_bytes(response::get_free_char_body(
                result,
                &items,
                part.as_bytes(),
            ))
        })
    }

    /// 模板商店列表只读；op189 只保留给历史补币日志恢复。
    fn template_shop_get_good_list(&mut self, uid: &str, now: i64, shop_id: &str) -> ShardResult {
        let tables = self
            .template_shop
            .as_deref()
            .ok_or_else(|| ShardError::unavailable("模板商店目录未加载"))?;
        let outcome = tables
            .get_good_list(shop_id, now)
            .map_err(ShardError::from)?;
        let data = serde_json::to_vec(&outcome.data)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let part = player.take_delta_part();
        Self::tower_bytes(response::template_shop_get_good_list_body(
            &data,
            outcome.next_sync_time,
            part.as_bytes(),
        ))
    }

    /// op190 记录已结算结果；规则、响应和 WAL 全部成功才发布准备态。
    fn template_shop_buy_good(
        &mut self,
        uid: &str,
        now: i64,
        shop_id: &str,
        good_id: &str,
        count: i64,
    ) -> ShardResult {
        let tables = self
            .template_shop
            .clone()
            .ok_or_else(|| ShardError::unavailable("模板商店目录未加载"))?;
        let package = self.package.clone();
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let outcome = tables
            .buy_good(
                &mut staged.player,
                package.as_deref(),
                now,
                shop_id,
                good_id,
                count,
            )
            .map_err(ShardError::from)?;
        if !outcome.applied {
            // 原生 TemplateBuyGoodResponse 没有 result；不能用 result:1 伪装一次成功购买。
            return Err(ShardError::from(RuleError::bad_request(
                "模板商店商品不可购买、已售罄或余额不足",
            )));
        }
        let items = serde_json::to_vec(&outcome.items)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = staged.take_delta_part();
        let reply = Self::tower_bytes(response::template_shop_buy_good_body(
            &items,
            part.as_bytes(),
        ))?;
        let player = self
            .players
            .get_mut(uid)
            .expect("template shop player was prepared");
        let mut receipt =
            shop_wal::receipt(&mut player.player, &mut staged.player).map_err(anyhow_to_shard)?;
        receipt["request"] = serde_json::json!({"shopId":shop_id,"goodId":good_id,"count":count,"price":outcome.price});
        let bytes =
            serde_json::to_vec(&receipt).map_err(|err| ShardError::internal(err.to_string()))?;
        if let Some(store) = self.store.as_mut() {
            store
                .append_checked(now, uid, OP_TEMPLATE_SHOP_BUY, &bytes)
                .map_err(anyhow_to_shard)?;
        }
        let player = self
            .players
            .get_mut(uid)
            .expect("template shop player was prepared");
        player.player = staged.player;
        player.cache = None;
        player.building_cache = None;
        tracing::info!(
            shop_id,
            good_id,
            count,
            price = outcome.price,
            "templateShop buyGood"
        );
        Ok(reply)
    }

    /// 读支付订单行（"pay:orders"）：缺行 = 空；无状态库 = 空（端点降级为不接单）。
    fn pay_orders_load(&mut self) -> Result<Vec<dtnext_rules::PayOrder>, ShardError> {
        let Some(store) = self.store.as_ref() else {
            return Ok(Vec::new());
        };
        let Some(bytes) = store.aux_get(PAY_ORDERS_KEY).map_err(anyhow_to_shard)? else {
            return Ok(Vec::new());
        };
        serde_json::from_slice::<Vec<dtnext_rules::PayOrder>>(&bytes)
            .map_err(|err| ShardError::internal(format!("decode pay orders row: {err}")))
    }

    /// 写支付订单行（整行覆盖并立即 fsync；订单没有 WAL 重放兜底）。
    fn pay_orders_save(&mut self, orders: &[dtnext_rules::PayOrder]) -> Result<(), ShardError> {
        let bytes = serde_json::to_vec(orders)
            .map_err(|err| ShardError::internal(format!("encode pay orders row: {err}")))?;
        let Some(store) = self.store.as_ref() else {
            return Err(ShardError::unavailable("支付订单存储需要分片持久化"));
        };
        store
            .aux_set(PAY_ORDERS_KEY, &bytes)
            .map_err(anyhow_to_shard)
    }

    /// 把旧订单文件（data/pay/orders.json）一次性导入状态库；置标记后不再探测。
    fn import_legacy_pay_orders(&mut self) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.aux_get(PAY_IMPORTED_KEY) {
            Ok(Some(_)) => return,
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "read pay import marker failed; skipping import");
                return;
            }
        }
        // 已有订单行说明此前导入已落库（只是标记没写成）：信任现有行，不覆盖。
        match store.aux_get(PAY_ORDERS_KEY) {
            Ok(Some(_)) => {
                if let Err(err) = store.aux_set(PAY_IMPORTED_KEY, b"1") {
                    tracing::warn!(error = %err, "write pay import marker failed");
                }
                return;
            }
            Ok(None) => {}
            Err(err) => {
                tracing::warn!(error = %err, "read pay orders row failed; skipping import");
                return;
            }
        }
        let Some(path) = self.pay_orders_path.clone() else {
            if let Err(err) = store.aux_set(PAY_IMPORTED_KEY, b"1") {
                tracing::warn!(error = %err, "write pay import marker failed");
            }
            return;
        };
        if !path.exists() {
            if let Err(err) = store.aux_set(PAY_IMPORTED_KEY, b"1") {
                tracing::warn!(error = %err, "write pay import marker failed");
            }
            return;
        }
        let orders = match std::fs::read(&path) {
            Ok(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Vec::new(),
            Ok(bytes) => match serde_json::from_slice::<Vec<dtnext_rules::PayOrder>>(&bytes) {
                Ok(orders) => orders,
                Err(err) => {
                    tracing::warn!(path = %path.display(), error = %err, "parse legacy pay orders failed; leaving file");
                    return;
                }
            },
            Err(err) => {
                tracing::warn!(path = %path.display(), error = %err, "read legacy pay orders failed");
                return;
            }
        };
        let bytes = match serde_json::to_vec(&orders) {
            Ok(bytes) => bytes,
            Err(err) => {
                tracing::warn!(error = %err, "encode legacy pay orders failed");
                return;
            }
        };
        if let Err(err) = store.aux_set(PAY_ORDERS_KEY, &bytes) {
            tracing::warn!(error = %err, "import legacy pay orders failed");
            return;
        }
        if let Err(err) = store.aux_set(PAY_IMPORTED_KEY, b"1") {
            tracing::warn!(error = %err, "write pay import marker failed");
        }
        tracing::info!(
            path = %path.display(),
            imported = orders.len(),
            "imported legacy pay orders into state database"
        );
    }

    /// 模块 #24：/pay/getUnconfirmedOrderIdList（只读；不记 WAL）。
    fn pay_get_unconfirmed_order_id_list(&mut self, uid: &str, _now: i64) -> ShardResult {
        let uid_num = uid.parse::<i64>().unwrap_or(0);
        let ids = match self.pay_orders_load() {
            Ok(orders) => dtnext_rules::pay_unconfirmed_order_ids(&orders, uid_num),
            Err(err) => {
                tracing::warn!(error = ?err, "pay orders load failed");
                Vec::new()
            }
        };
        let part = self.tower_part(uid);
        let list = serde_json::to_vec(&ids).unwrap_or_default();
        tracing::info!(
            uid = uid_num,
            count = ids.len(),
            "pay getUnconfirmedOrderIdList"
        );
        Self::tower_bytes(response::pay_get_unconfirmed_order_id_list_body(
            &list,
            part.as_bytes(),
        ))
    }

    /// 模块 #24：/pay/createOrder（只写订单文件，不记 WAL）。
    fn pay_create_order(
        &mut self,
        uid: &str,
        now: i64,
        store_id: i64,
        good_id: &str,
    ) -> ShardResult {
        let pay = self.pay.clone();
        let uid_num = uid.parse::<i64>().unwrap_or(0);
        let default_pay = dtnext_rules::PayTables::default();
        if self.store.is_none() {
            // 没有状态库就没有 durable 订单行：不接单，避免"下单成功但永远无法确认"。
            let part = self.tower_part(uid);
            tracing::info!(
                uid = uid_num,
                store_id,
                good_id,
                "pay createOrder without state store; rejected"
            );
            return Self::tower_bytes(response::pay_create_order_body(
                1,
                b"\"\"",
                b"\"\"",
                0,
                part.as_bytes(),
            ));
        }
        let mut orders = self.pay_orders_load()?;
        let outcome = dtnext_rules::pay_create_order(
            pay.as_deref().unwrap_or(&default_pay),
            uid_num,
            store_id,
            good_id,
            now,
            &mut orders,
        );
        if outcome.accepted {
            if let Err(err) = self.pay_orders_save(&orders) {
                tracing::warn!(error = ?err, "pay orders save failed");
            }
        }
        let part = self.tower_part(uid);
        let result = if outcome.accepted { 0 } else { 1 };
        let order_id = if outcome.accepted {
            serde_json::to_vec(&outcome.order_id).unwrap_or_default()
        } else {
            b"\"\"".to_vec()
        };
        let extension = if outcome.accepted {
            serde_json::to_vec(outcome.extension.as_deref().unwrap_or_default()).unwrap_or_default()
        } else {
            b"\"\"".to_vec()
        };
        tracing::info!(
            uid = uid_num,
            store_id,
            good_id,
            accepted = outcome.accepted,
            "pay createOrder"
        );
        Self::tower_bytes(response::pay_create_order_body(
            result,
            &order_id,
            &extension,
            0,
            part.as_bytes(),
        ))
    }

    /// 模块 #24：/pay/confirmOrder（发货成功才记 WAL op=191 并写订单文件）。
    fn pay_confirm_order(&mut self, uid: &str, now: i64, order_id: &str) -> ShardResult {
        let pay = self.pay.clone();
        let shop = self.shop.clone();
        let package = self.package.clone();
        // 私服免支付（fake）模式改为配置门控：默认 shop_free_cash=false 走 real 模式
        // （只认已支付订单），配置开启时保留免支付便利；异常礼包仍由 buy_cash_good
        // 的 fail-closed 校验拦截（CS_6 等不可售）。先复制出来，避免与 player_mut 借用冲突。
        let fake_mode = self.shop_free_cash;
        let uid_num = uid.parse::<i64>().unwrap_or(0);
        let default_pay = dtnext_rules::PayTables::default();
        let default_shop = dtnext_rules::ShopTables::default();
        let mut orders = self.pay_orders_load()?;
        let existing = orders
            .iter()
            .find(|order| order.order_id == order_id)
            .cloned();
        let (outcome, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let outcome = dtnext_rules::pay_confirm_order(
                &mut player.player,
                package.as_deref(),
                now,
                pay.as_deref().unwrap_or(&default_pay),
                shop.as_deref().unwrap_or(&default_shop),
                &mut orders,
                uid_num,
                order_id,
                fake_mode,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            (outcome, part)
        };
        if outcome.result == 0 {
            if let Some(order) = existing.as_ref() {
                let payload = serde_json::to_vec(&serde_json::json!({
                    "orderId": order.order_id,
                    "goodId": order.good_id,
                    "storeId": order.store_id,
                    "amount": order.amount,
                    "productName": order.product_name,
                }))
                .unwrap_or_default();
                self.log_record(now, uid, OP_PAY_CONFIRM, &payload);
                if let Err(err) = self.pay_orders_save(&orders) {
                    tracing::warn!(error = ?err, "pay orders save failed");
                }
            }
        }
        let items: Vec<serde_json::Value> =
            outcome.items.iter().map(|item| item.to_json()).collect();
        let receive_items = serde_json::to_vec(&serde_json::json!({
            "items": items,
            "checkInItems": [],
        }))
        .unwrap_or_default();
        let good_id = serde_json::to_vec(&outcome.good_id).unwrap_or_default();
        tracing::info!(
            order_id,
            result = outcome.result,
            items = outcome.items.len(),
            "pay confirmOrder"
        );
        Self::tower_bytes(response::pay_confirm_order_body(
            outcome.result,
            &good_id,
            &receive_items,
            part.as_bytes(),
        ))
    }

    /// 通用战斗内核：/campaignV2/battleStart（WAL op=194；被拒不记）。
    fn campaign_v2_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
        use_practice_ticket: bool,
        squad: &serde_json::Value,
        assist_friend: Option<&str>,
        provider_uid: Option<&str>,
        provider_is_friend: bool,
        is_replay: bool,
    ) -> ShardResult {
        let package = self.package.clone();
        let battle_id = training_battle_id(now, uid);
        let (outcome, mut prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::battle::campaign_battle_start(
                &mut prepared,
                package.as_deref(),
                now,
                stage_id.unwrap_or(""),
                &dtnext_rules::BattleStartOptions {
                    use_practice_ticket,
                    assist_friend,
                    is_replay,
                },
                squad,
                &battle_id,
            )
            .map_err(ShardError::from)?;
            if outcome.result == 0 {
                if let Some(provider) = provider_uid.filter(|value| !value.is_empty() && *value != uid) {
                    dtnext_rules::ext::ext_set(&mut prepared, &["battle", "pendingBattle", "providerUid"], serde_json::json!(provider))
                        .map_err(ShardError::from)?;
                    dtnext_rules::ext::ext_set(&mut prepared, &["battle", "pendingBattle", "providerIsFriend"], serde_json::json!(provider_is_friend))
                        .map_err(ShardError::from)?;
                }
            }
            (outcome, prepared)
        };
        if outcome.result == 0 {
            let campaign_kind = prepared.get_i64(&["dnExt", "battle", "pendingBattle", "campaignKind"]);
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": &outcome.stage_id,
                "battleId": &outcome.battle_id,
                "isPractice": use_practice_ticket,
                "apCharged": outcome.ap_charged,
                "apFailReturn": outcome.ap_fail_return,
                "practiceCost": outcome.practice_cost,
                "loginTime": outcome.login_time,
                "squad": squad,
                "assistFriend": assist_friend,
                "providerUid": provider_uid,
                "providerIsFriend": provider_is_friend,
                "isReplay": is_replay,
                "campaignKind": campaign_kind,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store.as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_CAMPAIGN_V2_BATTLE_START, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.player = prepared;
            player.cache = None;
            player.building_cache = None;
        }
        let part = self.tower_part(uid);
        tracing::info!(
            stage_id = stage_id.unwrap_or(""),
            result = outcome.result,
            "campaignV2 battleStart"
        );
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        Self::tower_bytes(response::campaign_v2_battle_start_body(
            outcome.result,
            &battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }

    /// 通用战斗内核：/campaignV2/battleFinish（WAL op=195；命中凭证才记）。
    fn campaign_v2_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            return self.campaign_v2_battle_finish_shell(uid, 1);
        };
        let package = self.package.clone();
        let (outcome, social_patch, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let pending = dtnext_rules::ext::ext_get(&mut prepared, &["battle", "pendingBattle"]);
            let outcome = dtnext_rules::battle::campaign_battle_finish(
                &mut prepared,
                package.as_deref(),
                now,
                data,
            )
            .map_err(ShardError::from)?;
            let mut social_patch = serde_json::Map::new();
            if outcome.applied && outcome.complete_state >= 2 && outcome.assist_friend
                && !outcome.is_practice && !outcome.is_replay
            {
                if let (Some(package), Some(battle_id)) = (package.as_deref(), pending.as_ref()
                    .and_then(|value| value.get("battleId"))
                    .and_then(serde_json::Value::as_str).filter(|value| !value.is_empty()))
                {
                    let provider = pending.as_ref().filter(|value|
                        value.get("providerIsFriend").and_then(serde_json::Value::as_bool) == Some(true))
                        .and_then(|value| value.get("providerUid"))
                        .and_then(serde_json::Value::as_str).filter(|value| !value.is_empty() && *value != uid);
                    dtnext_rules::social_events::apply(&mut prepared, package, uid, now, "assist",
                        &serde_json::json!({"event": battle_id, "target": provider}))
                        .map_err(ShardError::from)?;
                    let paths: [(&str, &[&str]); 3] = [
                        ("credit", &["dnExt", "socialCredit"]),
                        ("outbox", &["dnExt", "socialOutbox"]),
                        ("yesterdayReward", &["social", "yesterdayReward"]),
                    ];
                    for (key, path) in paths {
                        if let Some(value) = prepared.get(path) { social_patch.insert(key.to_string(), value); }
                    }
                }
            }
            (outcome, serde_json::Value::Object(social_patch), prepared)
        };
        if outcome.applied {
            let first_rewards: Vec<serde_json::Value> = outcome
                .first_rewards
                .iter()
                .map(|item| item.to_json())
                .collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": outcome.stage_id.clone().unwrap_or_default(),
                "completeState": outcome.complete_state,
                "isPractice": outcome.is_practice,
                "campaign": outcome.campaign,
                "campaignKind": outcome.campaign_kind,
                "apFailReturn": outcome.ap_fail_return,
                "expGain": outcome.exp_gain,
                "goldGain": outcome.gold_gain,
                "firstClear": outcome.first_clear,
                "stateAfter": outcome.state_after,
                "completeTimesDelta": outcome.complete_times_delta,
                "noCostCnt": outcome.no_cost_cnt,
                "firstRewards": first_rewards,
                "dropRewards": Self::finish_reward_json(&outcome.drop_rewards),
                "unusualRewards": Self::finish_reward_json(&outcome.unusual_rewards),
                "additionalRewards": Self::finish_reward_json(&outcome.additional_rewards),
                "furnitureRewards": Self::finish_reward_json(&outcome.furniture_rewards),
                "favorGain": outcome.favor_gain,
                "squad": &outcome.squad,
                "kills": outcome.kills,
                "enemies": outcome.enemies,
                "writeDex": outcome.write_dex,
                "assistFriend": outcome.assist_friend,
                "isReplay": outcome.is_replay,
                "autoReplayCancelled": outcome.auto_replay_cancelled,
                "socialPatch": social_patch,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store.as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_CAMPAIGN_V2_BATTLE_FINISH, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.player = prepared;
            player.cache = None;
            player.building_cache = None;
            self.log_battle_medals(
                now,
                uid,
                &outcome.medals,
                &outcome.medal_counters,
                &outcome.medal_vals,
            );
            self.log_equip_missions(now, uid, &outcome.equip_missions);
        }
        let part = self.tower_part(uid);
        let rewards = Self::granted_items_json(&outcome.rewards)?;
        let first_rewards = Self::granted_items_json(&outcome.first_rewards)?;
        let unusual_rewards = Self::granted_items_json(&outcome.unusual_rewards)?;
        let additional_rewards = Self::granted_items_json(&outcome.additional_rewards)?;
        let furniture_rewards = Self::granted_items_json(&outcome.furniture_rewards)?;
        let unlock_stages =
            serde_json::to_vec(&outcome.unlock_stages).unwrap_or_else(|_| b"[]".to_vec());
        let exp_scale = serde_json::to_vec(&outcome.exp_scale).unwrap_or_default();
        let gold_scale = serde_json::to_vec(&outcome.gold_scale).unwrap_or_default();
        let diamonds = if outcome.campaign_gained > 0 {
            serde_json::to_vec(&serde_json::json!([{
                "id": "4003", "count": outcome.campaign_gained, "type": "DIAMOND_SHD"
            }])).unwrap_or_default()
        } else { b"[]".to_vec() };
        tracing::info!(
            stage_id = outcome.stage_id.as_deref().unwrap_or(""),
            applied = outcome.applied,
            result = outcome.result,
            complete_state = outcome.complete_state,
            "campaignV2 battleFinish"
        );
        Self::tower_bytes(response::campaign_v2_battle_finish_body(
            outcome.result,
            outcome.ap_fail_return,
            &exp_scale,
            &gold_scale,
            &rewards,
            &first_rewards,
            &unlock_stages,
            &unusual_rewards,
            &additional_rewards,
            &furniture_rewards,
            b"[]",
            false,
            b"[]",
            b"[]",
            b"[]",
            &diamonds,
            outcome.campaign_fee_before,
            outcome.campaign_fee_after,
            part.as_bytes(),
        ))
    }

    /// /campaignV2/battleFinish 的空壳响应（缺 data / 无凭证 / 重复结算）。
    fn campaign_v2_battle_finish_shell(&mut self, uid: &str, result: i64) -> ShardResult {
        let part = self.tower_part(uid);
        Self::tower_bytes(response::campaign_v2_battle_finish_body(
            result,
            0,
            b"0",
            b"0",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            false,
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            0,
            0,
            part.as_bytes(),
        ))
    }

    /// 通用战斗内核：/quest/battleStart（WAL op=196；开战成功才记）。
    fn quest_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
        use_practice_ticket: bool,
        squad: &serde_json::Value,
        assist_friend: Option<&str>,
        provider_uid: Option<&str>,
        provider_is_friend: bool,
        is_replay: bool,
        six_star_tags: Option<&[String]>,
    ) -> ShardResult {
        let package = self.package.clone();
        let battle_id = training_battle_id(now, uid);
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::standard_battle_start(
                &mut prepared,
                package.as_deref(),
                now,
                stage_id.unwrap_or(""),
                &dtnext_rules::BattleStartOptions {
                    use_practice_ticket,
                    assist_friend,
                    is_replay,
                },
                squad,
                &battle_id,
            )
            .map_err(ShardError::from)?;
            if outcome.result == 0 {
                dtnext_rules::ext::ext_set(&mut prepared, &["battle", "pendingBattle", "entry"], serde_json::json!("quest"))
                    .map_err(ShardError::from)?;
                if let Some(provider) = provider_uid.filter(|value| !value.is_empty() && *value != uid) {
                    dtnext_rules::ext::ext_set(&mut prepared, &["battle", "pendingBattle", "providerUid"], serde_json::json!(provider))
                        .map_err(ShardError::from)?;
                    dtnext_rules::ext::ext_set(&mut prepared, &["battle", "pendingBattle", "providerIsFriend"], serde_json::json!(provider_is_friend))
                        .map_err(ShardError::from)?;
                }
                if let Some(tags) = six_star_tags {
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "sixStarTags"],
                        serde_json::json!(tags),
                    )
                    .map_err(ShardError::from)?;
                }
            }
            (outcome, prepared)
        };
        if outcome.result == 0 {
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": &outcome.stage_id,
                "battleId": &outcome.battle_id,
                "isPractice": use_practice_ticket,
                "apCharged": outcome.ap_charged,
                "apFailReturn": outcome.ap_fail_return,
                "practiceCost": outcome.practice_cost,
                "loginTime": outcome.login_time,
                "squad": squad,
                "assistFriend": assist_friend,
                "providerUid": provider_uid,
                "providerIsFriend": provider_is_friend,
                "isReplay": is_replay,
                "sixStarTags": six_star_tags,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store.as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_QUEST_BATTLE_START, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.player = prepared;
            player.cache = None;
            player.building_cache = None;
        }
        let part = self.tower_part(uid);
        tracing::info!(
            stage_id = stage_id.unwrap_or(""),
            result = outcome.result,
            "quest battleStart"
        );
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        Self::tower_bytes(response::quest_battle_start_body(
            outcome.result,
            &battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }

    /// 通用战斗内核：/quest/battleFinish（WAL op=197；命中凭证且结算成功才记）。
    fn quest_battle_finish(&mut self, uid: &str, now: i64, data: Option<&str>) -> ShardResult {
        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            return self.quest_battle_finish_shell(uid, 1);
        };
        let wrong_entry = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::ext::ext_get(&mut player.player, &["battle", "pendingBattle"])
                .is_some_and(|pending| {
                    pending.get("entry").and_then(serde_json::Value::as_str)
                        .is_some_and(|entry| entry != "quest")
                        || pending.get("stageId").and_then(serde_json::Value::as_str)
                            .is_some_and(|stage| stage.starts_with("mem_"))
                })
        };
        if wrong_entry {
            return self.quest_battle_finish_shell(uid, 1);
        }
        let package = self.package.clone();
        let (outcome, social_patch, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let pending = dtnext_rules::ext::ext_get(&mut prepared, &["battle", "pendingBattle"]);
            let outcome = dtnext_rules::standard_battle_finish(
                &mut prepared,
                package.as_deref(),
                now,
                data,
            )
            .map_err(ShardError::from)?;
            let mut social_patch = serde_json::Map::new();
            if outcome.applied && outcome.complete_state >= 2 && outcome.assist_friend
                && !outcome.is_practice && !outcome.is_replay
            {
                if let (Some(package), Some(battle_id)) = (package.as_deref(), pending.as_ref()
                    .and_then(|value| value.get("battleId"))
                    .and_then(serde_json::Value::as_str).filter(|value| !value.is_empty()))
                {
                    let provider = pending.as_ref().filter(|value|
                        value.get("providerIsFriend").and_then(serde_json::Value::as_bool) == Some(true))
                        .and_then(|value| value.get("providerUid"))
                        .and_then(serde_json::Value::as_str).filter(|value| !value.is_empty() && *value != uid);
                    dtnext_rules::social_events::apply(&mut prepared, package, uid, now, "assist",
                        &serde_json::json!({"event": battle_id, "target": provider}))
                        .map_err(ShardError::from)?;
                    let paths: [(&str, &[&str]); 3] = [
                        ("credit", &["dnExt", "socialCredit"]),
                        ("outbox", &["dnExt", "socialOutbox"]),
                        ("yesterdayReward", &["social", "yesterdayReward"]),
                    ];
                    for (key, path) in paths {
                        if let Some(value) = prepared.get(path) { social_patch.insert(key.to_string(), value); }
                    }
                }
            }
            (outcome, serde_json::Value::Object(social_patch), prepared)
        };
        if outcome.applied {
            let first_rewards: Vec<serde_json::Value> = outcome
                .first_rewards
                .iter()
                .map(|item| item.to_json())
                .collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": outcome.stage_id.clone().unwrap_or_default(),
                "completeState": outcome.complete_state,
                "isPractice": outcome.is_practice,
                "campaign": outcome.campaign,
                "apFailReturn": outcome.ap_fail_return,
                "expGain": outcome.exp_gain,
                "goldGain": outcome.gold_gain,
                "firstClear": outcome.first_clear,
                "stateAfter": outcome.state_after,
                "completeTimesDelta": outcome.complete_times_delta,
                "noCostCnt": outcome.no_cost_cnt,
                "firstRewards": first_rewards,
                "dropRewards": Self::finish_reward_json(&outcome.drop_rewards),
                "unusualRewards": Self::finish_reward_json(&outcome.unusual_rewards),
                "additionalRewards": Self::finish_reward_json(&outcome.additional_rewards),
                "furnitureRewards": Self::finish_reward_json(&outcome.furniture_rewards),
                "favorGain": outcome.favor_gain,
                "squad": &outcome.squad,
                "kills": outcome.kills,
                "enemies": outcome.enemies,
                "writeDex": outcome.write_dex,
                "assistFriend": outcome.assist_friend,
                "isReplay": outcome.is_replay,
                "autoReplayCancelled": outcome.auto_replay_cancelled,
                "socialPatch": social_patch,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store.as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_QUEST_BATTLE_FINISH, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.player = prepared;
            player.cache = None;
            player.building_cache = None;
            self.log_battle_medals(
                now,
                uid,
                &outcome.medals,
                &outcome.medal_counters,
                &outcome.medal_vals,
            );
            self.log_equip_missions(now, uid, &outcome.equip_missions);
        }
        let part = self.tower_part(uid);
        let rewards = Self::granted_items_json(&outcome.rewards)?;
        let first_rewards = Self::granted_items_json(&outcome.first_rewards)?;
        let unusual_rewards = Self::granted_items_json(&outcome.unusual_rewards)?;
        let additional_rewards = Self::granted_items_json(&outcome.additional_rewards)?;
        let furniture_rewards = Self::granted_items_json(&outcome.furniture_rewards)?;
        let unlock_stages =
            serde_json::to_vec(&outcome.unlock_stages).unwrap_or_else(|_| b"[]".to_vec());
        let exp_scale = serde_json::to_vec(&outcome.exp_scale).unwrap_or_default();
        let gold_scale = serde_json::to_vec(&outcome.gold_scale).unwrap_or_default();
        tracing::info!(
            stage_id = outcome.stage_id.as_deref().unwrap_or(""),
            applied = outcome.applied,
            result = outcome.result,
            complete_state = outcome.complete_state,
            "quest battleFinish"
        );
        Self::tower_bytes(response::quest_battle_finish_body(
            outcome.result,
            outcome.ap_fail_return,
            &exp_scale,
            &gold_scale,
            &rewards,
            &first_rewards,
            &unlock_stages,
            &unusual_rewards,
            &additional_rewards,
            &furniture_rewards,
            b"[]",
            false,
            b"[]",
            part.as_bytes(),
        ))
    }

    /// /quest/battleFinish 的空壳响应（缺 data / 无凭证 / 重复结算）。
    fn quest_battle_finish_shell(&mut self, uid: &str, result: i64) -> ShardResult {
        let part = self.tower_part(uid);
        Self::tower_bytes(response::quest_battle_finish_body(
            result,
            0,
            b"0",
            b"0",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            false,
            b"[]",
            part.as_bytes(),
        ))
    }

    /// /charBuild/addonStage/battleStart（WAL op=208；开战成功才记）。
    fn char_build_addon_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        stage_id: Option<&str>,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        let battle_id = training_battle_id(now, uid);
        let mini = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::battle::paradox_battle_start(
                &mut player.player,
                package.as_deref(),
                now,
                char_id,
                stage_id,
                squad,
                &battle_id,
            )
            .map_err(ShardError::from)?
        };
        if mini.wrote {
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": &mini.outcome.stage_id,
                "battleId": &mini.outcome.battle_id,
                "isPractice": false,
                "apCharged": mini.outcome.ap_charged,
                "apFailReturn": mini.outcome.ap_fail_return,
                "practiceCost": mini.outcome.practice_cost,
                "loginTime": mini.outcome.login_time,
                "squad": squad,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_CHAR_BUILD_ADDON_START, &payload);
        }
        let outcome = &mini.outcome;
        let part = self.tower_part(uid);
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        tracing::info!(
            stage_id = stage_id.unwrap_or(""),
            result = outcome.result,
            wrote = mini.wrote,
            "charBuild addonStage battleStart"
        );
        Self::tower_bytes(response::char_build_addon_battle_start_body(
            outcome.result,
            &battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }

    /// /charBuild/addonStage/battleFinish（WAL op=209；悖论模拟进度条目同帧记录）。
    fn char_build_addon_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
    ) -> ShardResult {
        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            return self.char_build_addon_battle_finish_shell(uid, 1);
        };
        let package = self.package.clone();
        let (outcome, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let outcome = dtnext_rules::battle::paradox_battle_finish(
                &mut player.player,
                package.as_deref(),
                now,
                data,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            (outcome, part)
        };
        if outcome.applied {
            let first_rewards: Vec<serde_json::Value> = outcome
                .first_rewards
                .iter()
                .map(|item| item.to_json())
                .collect();
            let addon = outcome.addon.as_ref().map(|addon| {
                serde_json::json!({
                    "charId": &addon.char_id,
                    "stageId": &addon.stage_id,
                    "value": addon.value,
                })
            });
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": outcome.stage_id.clone().unwrap_or_default(),
                "completeState": outcome.complete_state,
                "isPractice": outcome.is_practice,
                "campaign": outcome.campaign,
                "apFailReturn": outcome.ap_fail_return,
                "expGain": outcome.exp_gain,
                "goldGain": outcome.gold_gain,
                "firstClear": outcome.first_clear,
                "stateAfter": outcome.state_after,
                "completeTimesDelta": outcome.complete_times_delta,
                "noCostCnt": outcome.no_cost_cnt,
                "firstRewards": first_rewards,
                "dropRewards": Self::finish_reward_json(&outcome.drop_rewards),
                "unusualRewards": Self::finish_reward_json(&outcome.unusual_rewards),
                "additionalRewards": Self::finish_reward_json(&outcome.additional_rewards),
                "furnitureRewards": Self::finish_reward_json(&outcome.furniture_rewards),
                "favorGain": outcome.favor_gain,
                "squad": &outcome.squad,
                "kills": outcome.kills,
                "enemies": outcome.enemies,
                "writeDex": outcome.write_dex,
                "assistFriend": outcome.assist_friend,
                "isReplay": outcome.is_replay,
                "autoReplayCancelled": outcome.auto_replay_cancelled,
                "addon": addon,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_CHAR_BUILD_ADDON_FINISH, &payload);
            self.log_battle_medals(
                now,
                uid,
                &outcome.medals,
                &outcome.medal_counters,
                &outcome.medal_vals,
            );
            self.log_equip_missions(now, uid, &outcome.equip_missions);
        }
        let rewards = Self::granted_items_json(&outcome.rewards)?;
        let first_rewards = Self::granted_items_json(&outcome.first_rewards)?;
        let unusual_rewards = Self::granted_items_json(&outcome.unusual_rewards)?;
        let additional_rewards = Self::granted_items_json(&outcome.additional_rewards)?;
        let furniture_rewards = Self::granted_items_json(&outcome.furniture_rewards)?;
        let unlock_stages =
            serde_json::to_vec(&outcome.unlock_stages).unwrap_or_else(|_| b"[]".to_vec());
        let exp_scale = serde_json::to_vec(&outcome.exp_scale).unwrap_or_default();
        let gold_scale = serde_json::to_vec(&outcome.gold_scale).unwrap_or_default();
        tracing::info!(
            stage_id = outcome.stage_id.as_deref().unwrap_or(""),
            applied = outcome.applied,
            result = outcome.result,
            complete_state = outcome.complete_state,
            "charBuild addonStage battleFinish"
        );
        Self::tower_bytes(response::char_build_addon_battle_finish_body(
            outcome.result,
            outcome.ap_fail_return,
            &exp_scale,
            &gold_scale,
            &rewards,
            &first_rewards,
            &unlock_stages,
            &unusual_rewards,
            &additional_rewards,
            &furniture_rewards,
            b"[]",
            false,
            b"[]",
            part.as_bytes(),
        ))
    }

    /// /charBuild/addonStage/battleFinish 的空壳响应（缺 data / 无凭证 / 重复结算）。
    fn char_build_addon_battle_finish_shell(&mut self, uid: &str, result: i64) -> ShardResult {
        let part = self.tower_part(uid);
        Self::tower_bytes(response::char_build_addon_battle_finish_body(
            result,
            0,
            b"0",
            b"0",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            false,
            b"[]",
            part.as_bytes(),
        ))
    }

    /// /quest/getBattleReplay（只读，不写 WAL；缺省回空串）。
    fn quest_get_battle_replay(&mut self, uid: &str, stage_id: &str) -> ShardResult {
        let replay = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::quest_get_battle_replay(&mut player.player, stage_id)
        };
        let part = self.tower_part(uid);
        let replay = serde_json::to_vec(&replay).unwrap_or_default();
        Self::tower_bytes(response::quest_get_battle_replay_body(
            &replay,
            part.as_bytes(),
        ))
    }

    /// /quest/saveBattleReplay（WAL op=198；未知 battleId → 400）。
    fn quest_save_battle_replay(&mut self, uid: &str, now: i64, battle_id: &str, battle_replay: &str) -> ShardResult {
        self.commit_quest_request(uid, now, OP_QUEST_SAVE_REPLAY, |player, _| {
            let stage_id = dtnext_rules::quest_save_battle_replay(&mut player.player, battle_id, battle_replay)
                .map_err(ShardError::from)?;
            if stage_id.is_none() {
                return Err(ShardError::from(dtnext_rules::RuleError::bad_request("无法保存回放：未找到战斗的关卡记录")));
            }
            let part = player.take_delta_part();
            Self::tower_bytes(response::quest_save_battle_replay_body(part.as_bytes()))
        })
    }

    /// 模块 #25：/trainingGround/battleStart（WAL op=192；被拒不记）。
    fn training_ground_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
    ) -> ShardResult {
        let tables = self.training_ground.clone();
        let battle_id = training_battle_id(now, uid);
        let (started, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let started = dtnext_rules::training_ground_battle_start(
                &mut prepared, &tables, now, stage_id, &battle_id,
            ).map_err(ShardError::from)?;
            (started, prepared)
        };
        if started.result == 0 {
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": stage_id.unwrap_or("").trim(),
                "battleId": &started.battle_id,
                "loginTime": started.login_time,
            })).map_err(|err| ShardError::internal(err.to_string()))?;
            self.store.as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_TRAINING_GROUND_BATTLE_START, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared training player");
            player.player = prepared;
            player.cache = None;
        }
        let part = self.tower_part(uid);
        let battle_id = serde_json::to_vec(&started.battle_id).unwrap_or_default();
        Self::tower_bytes(response::training_ground_battle_start_body(
            started.result, &battle_id, 0, 0, false, false, part.as_bytes(),
        ))
    }

    /// 训练场结算：先验证及准备状态，WAL 追加成功后才发布进度和奖励。
    fn training_ground_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
        is_cheat: Option<&str>,
    ) -> ShardResult {
        let tables = self.training_ground.clone();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::training_ground_battle_finish(
                &mut prepared, &tables, data, is_cheat, now,
            ).map_err(ShardError::from)?;
            (outcome, prepared)
        };
        if outcome.applied {
            let items: Vec<serde_json::Value> = outcome.items.iter().map(|item| item.to_json()).collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": outcome.stage_id.clone().unwrap_or_default(),
                "first": outcome.first,
                "items": items,
            })).map_err(|err| ShardError::internal(err.to_string()))?;
            self.store.as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_TRAINING_GROUND_BATTLE_FINISH, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared training player");
            player.player = prepared;
            player.cache = None;
        }
        let part = self.tower_part(uid);
        let items = Self::granted_items_json(&outcome.items)?;
        Self::tower_bytes(response::training_ground_battle_finish_body(
            outcome.result, &items, part.as_bytes(),
        ))
    }

    /// battleStart 的 WAL payload（活动小游戏复用通用战斗内核字段）。
    fn battle_start_payload(
        outcome: &dtnext_rules::StandardBattleStartOutcome,
        squad: &serde_json::Value,
        is_practice: bool,
        assist_friend: Option<&str>,
        is_replay: bool,
    ) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "stageId": &outcome.stage_id,
            "battleId": &outcome.battle_id,
            "isPractice": is_practice,
            "apCharged": outcome.ap_charged,
            "apFailReturn": outcome.ap_fail_return,
            "practiceCost": outcome.practice_cost,
            "loginTime": outcome.login_time,
            "squad": squad,
            "assistFriend": assist_friend,
            "isReplay": is_replay,
        }))
        .unwrap_or_default()
    }

    /// 活动小游戏：/activity/arcade/battleStart（最小开战响应，不落档、不写 WAL）。
    fn arcade_battle_start(&mut self, uid: &str, now: i64) -> ShardResult {
        let battle_id = training_battle_id(now, uid);
        let outcome = dtnext_rules::minimal_battle_start(&battle_id);
        let part = self.tower_part(uid);
        tracing::info!(battle_id = %outcome.battle_id, "arcade battleStart");
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        Self::tower_bytes(response::activity_arcade_battle_start_body(
            outcome.result,
            &battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }

    /// 活动小游戏：/activity/football/battleStart（关卡命中才走标准内核；WAL op=199）。
    fn football_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        let battle_id = training_battle_id(now, uid);
        let mini = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::mini_battle_start(
                &mut player.player,
                package.as_deref(),
                now,
                stage_id,
                &dtnext_rules::BattleStartOptions::default(),
                squad,
                &battle_id,
            )
            .map_err(ShardError::from)?
        };
        if mini.wrote {
            let payload = Self::battle_start_payload(&mini.outcome, squad, false, None, false);
            self.log_record(now, uid, OP_FOOTBALL_BATTLE_START, &payload);
        }
        let part = self.tower_part(uid);
        let outcome = mini.outcome;
        tracing::info!(
            stage_id = stage_id.unwrap_or(""),
            result = outcome.result,
            wrote = mini.wrote,
            "football battleStart"
        );
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        Self::tower_bytes(response::activity_football_battle_start_body(
            outcome.result,
            &battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }

    /// 活动小游戏：/activity/arcade/battleFinish（只回增量，不写档）。
    fn arcade_battle_finish(&mut self, uid: &str) -> ShardResult {
        let part = self.tower_part(uid);
        Self::tower_bytes(response::activity_arcade_battle_finish_body(
            part.as_bytes(),
        ))
    }

    /// 活动小游戏：/activity/football/battleFinish（固定响应，不写档）。
    fn football_battle_finish(&mut self, uid: &str) -> ShardResult {
        let part = self.tower_part(uid);
        Self::tower_bytes(response::activity_football_battle_finish_body(
            0,
            0,
            b"0",
            b"0",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            false,
            b"[]",
            0,
            99,
            true,
            0,
            0,
            part.as_bytes(),
        ))
    }

    /// /activity/vecBreakV2/changeBuffList（WAL op=207；空活动号回 result 1）。
    fn vec_break_change_buff(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        buff_list: &[String],
    ) -> ShardResult {
        let package = self.package.clone();
        if activity_id.trim().is_empty() {
            let part = self.tower_part(uid);
            return tower_plain_body(false, &part);
        }
        let (changed, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let changed = dtnext_rules::vec_break_change_buff(
                &mut player.player,
                package.as_deref(),
                activity_id,
                buff_list,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            (changed, part)
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({
                "activityId": activity_id,
                "buffList": buff_list,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_VEC_BREAK_CHANGE_BUFF, &payload);
        }
        tracing::info!(activity_id, changed, "vecBreak changeBuffList");
        tower_plain_body(true, &part)
    }

    /// /activity/vecBreakV2/setDefend（WAL op=206；空活动号回 result 1）。
    fn vec_break_set_defend(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        stage_id: &str,
        squad_slots: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        if activity_id.trim().is_empty() {
            let part = self.tower_part(uid);
            return tower_plain_body(false, &part);
        }
        let (changed, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let changed = dtnext_rules::vec_break_set_defend(
                &mut player.player,
                package.as_deref(),
                activity_id,
                stage_id,
                squad_slots,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            (changed, part)
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({
                "activityId": activity_id,
                "stageId": stage_id,
                "squadSlots": squad_slots,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_VEC_BREAK_SET_DEFEND, &payload);
        }
        tracing::info!(activity_id, stage_id, changed, "vecBreak setDefend");
        tower_plain_body(true, &part)
    }

    /// start 的 WAL payload 追加 activityId（其余字段与通用战斗内核同形）。
    fn vec_break_start_payload(
        outcome: &dtnext_rules::StandardBattleStartOutcome,
        squad: &serde_json::Value,
        activity_id: &str,
        buff_snapshot: Option<&[String]>,
    ) -> Vec<u8> {
        let base = Self::battle_start_payload(outcome, squad, false, None, false);
        let mut payload: serde_json::Value =
            serde_json::from_slice(&base).unwrap_or_else(|_| serde_json::json!({}));
        if let Some(map) = payload.as_object_mut() {
            map.insert("activityId".to_string(), serde_json::json!(activity_id));
            if let Some(snapshot) = buff_snapshot {
                map.insert("buffSnapshot".to_string(), serde_json::json!(snapshot));
            }
        }
        serde_json::to_vec(&payload).unwrap_or_default()
    }

    /// /activity/vecBreakV2/defendBattleStart（WAL op=202；开战成功才记）。
    fn vec_break_defend_start(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        stage_id: &str,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        let battle_id = training_battle_id(now, uid);
        let started = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::vec_break_defend_start(
                &mut player.player,
                package.as_deref(),
                now,
                activity_id,
                stage_id,
                squad,
                &battle_id,
            )
            .map_err(ShardError::from)?
        };
        if started.wrote {
            let payload =
                Self::vec_break_start_payload(&started.outcome, squad, &started.activity_id, None);
            self.log_record(now, uid, OP_VEC_BREAK_DEFEND_START, &payload);
        }
        let part = self.tower_part(uid);
        let outcome = started.outcome;
        tracing::info!(
            activity_id = %started.activity_id,
            stage_id,
            result = outcome.result,
            wrote = started.wrote,
            "vecBreak defendBattleStart"
        );
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        Self::tower_bytes(response::vec_break_v2_defend_start_body(
            outcome.result,
            &battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }

    /// /activity/vecBreakV2/defendBattleFinish（WAL op=204；有上下文才记）。
    fn vec_break_defend_finish(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self.package.clone();
        let (outcome, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let outcome =
                dtnext_rules::vec_break_defend_finish(&mut player.player, package.as_deref(), now)
                    .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            (outcome, part)
        };
        if outcome.applied {
            let payload = serde_json::to_vec(&serde_json::json!({
                "activityId": &outcome.activity_id,
                "stageId": &outcome.stage_id,
                "firstClear": outcome.first_clear,
                "defendSquad": &outcome.defend_squad,
                "gain": outcome.gain,
                "timeLimited": outcome.time_limited,
                "msAfter": outcome.ms_after,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_VEC_BREAK_DEFEND_FINISH, &payload);
        }
        tracing::info!(
            activity_id = %outcome.activity_id,
            stage_id = %outcome.stage_id,
            applied = outcome.applied,
            gain = outcome.gain,
            ms_after = outcome.ms_after,
            "vecBreak defendBattleFinish"
        );
        Self::tower_bytes(response::vec_break_v2_defend_finish_body(
            0,
            0,
            b"0",
            b"0",
            false,
            outcome.ms_before,
            outcome.ms_after,
            outcome.fin_ts,
            part.as_bytes(),
        ))
    }

    /// /activity/vecBreakV2/battleStart（WAL op=203；开战成功才记）。
    fn vec_break_offense_start(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: Option<&str>,
        stage_id: &str,
        squad: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        let battle_id = training_battle_id(now, uid);
        let started = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::vec_break_offense_start(
                &mut player.player,
                package.as_deref(),
                now,
                activity_id,
                stage_id,
                squad,
                &battle_id,
            )
            .map_err(ShardError::from)?
        };
        if started.wrote {
            let payload = Self::vec_break_start_payload(
                &started.outcome,
                squad,
                &started.activity_id,
                Some(&started.buff_snapshot),
            );
            self.log_record(now, uid, OP_VEC_BREAK_OFFENSE_START, &payload);
        }
        let part = self.tower_part(uid);
        let outcome = started.outcome;
        tracing::info!(
            activity_id = %started.activity_id,
            stage_id,
            result = outcome.result,
            wrote = started.wrote,
            "vecBreak battleStart"
        );
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        Self::tower_bytes(response::vec_break_v2_battle_start_body(
            outcome.result,
            &battle_id,
            outcome.ap_fail_return,
            outcome.is_ap_protect,
            outcome.in_ap_protect_period,
            outcome.notify_power_score_not_enough_if_failed,
            part.as_bytes(),
        ))
    }

    /// /activity/vecBreakV2/battleFinish（标准内核结算 + 里程碑；WAL op=205）。
    fn vec_break_offense_finish(&mut self, uid: &str, now: i64, data: Option<&str>) -> ShardResult {
        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            return self.vec_break_finish_shell(uid, 1);
        };
        let package = self.package.clone();
        let (outcome, milestone, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let context =
                dtnext_rules::vec_break_offense_context(&mut player.player, package.as_deref())
                    .map_err(ShardError::from)?;
            let outcome = dtnext_rules::standard_battle_finish(
                &mut player.player,
                package.as_deref(),
                now,
                data,
            )
            .map_err(ShardError::from)?;
            // 里程碑只在标准结算真正落档后判定（战报不匹配/重复提交不推进点数）。
            let milestone = if outcome.applied {
                dtnext_rules::vec_break_offense_milestone(
                    &mut player.player,
                    package.as_deref(),
                    now,
                    &context,
                    outcome.first_clear,
                )
                .map_err(ShardError::from)?
            } else {
                let empty = dtnext_rules::VecBreakOffenseContext {
                    activity_id: context.activity_id.clone(),
                    stage_id: String::new(),
                    prev_state: 0,
                };
                dtnext_rules::vec_break_offense_milestone(
                    &mut player.player,
                    package.as_deref(),
                    now,
                    &empty,
                    false,
                )
                .map_err(ShardError::from)?
            };
            let part = player.take_delta_part();
            (outcome, milestone, part)
        };
        if outcome.applied || milestone.gain > 0 {
            let first_rewards: Vec<serde_json::Value> = outcome
                .first_rewards
                .iter()
                .map(|item| item.to_json())
                .collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": outcome.stage_id.clone().unwrap_or_default(),
                "completeState": outcome.complete_state,
                "isPractice": outcome.is_practice,
                "campaign": outcome.campaign,
                "apFailReturn": outcome.ap_fail_return,
                "expGain": outcome.exp_gain,
                "goldGain": outcome.gold_gain,
                "firstClear": outcome.first_clear,
                "stateAfter": outcome.state_after,
                "completeTimesDelta": outcome.complete_times_delta,
                "noCostCnt": outcome.no_cost_cnt,
                "firstRewards": first_rewards,
                "dropRewards": Self::finish_reward_json(&outcome.drop_rewards),
                "unusualRewards": Self::finish_reward_json(&outcome.unusual_rewards),
                "additionalRewards": Self::finish_reward_json(&outcome.additional_rewards),
                "furnitureRewards": Self::finish_reward_json(&outcome.furniture_rewards),
                "favorGain": outcome.favor_gain,
                "squad": &outcome.squad,
                "kills": outcome.kills,
                "enemies": outcome.enemies,
                "writeDex": outcome.write_dex,
                "assistFriend": outcome.assist_friend,
                "isReplay": outcome.is_replay,
                "autoReplayCancelled": outcome.auto_replay_cancelled,
                "applied": outcome.applied,
                "activityId": &milestone.activity_id,
                "vecBreakGain": milestone.gain,
                "vecBreakMsAfter": milestone.ms_after,
                "bestShowTs": milestone.best_show_ts,
                "buffSnapshot": &milestone.medal_clear_snapshot,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_VEC_BREAK_OFFENSE_FINISH, &payload);
            self.log_battle_medals(
                now,
                uid,
                &outcome.medals,
                &outcome.medal_counters,
                &outcome.medal_vals,
            );
            self.log_equip_missions(now, uid, &outcome.equip_missions);
        }
        let rewards = Self::granted_items_json(&outcome.rewards)?;
        let first_rewards = Self::granted_items_json(&outcome.first_rewards)?;
        let unusual_rewards = Self::granted_items_json(&outcome.unusual_rewards)?;
        let additional_rewards = Self::granted_items_json(&outcome.additional_rewards)?;
        let furniture_rewards = Self::granted_items_json(&outcome.furniture_rewards)?;
        let unlock_stages =
            serde_json::to_vec(&outcome.unlock_stages).unwrap_or_else(|_| b"[]".to_vec());
        let exp_scale = serde_json::to_vec(&outcome.exp_scale).unwrap_or_default();
        let gold_scale = serde_json::to_vec(&outcome.gold_scale).unwrap_or_default();
        tracing::info!(
            stage_id = outcome.stage_id.as_deref().unwrap_or(""),
            applied = outcome.applied,
            result = outcome.result,
            milestone_gain = milestone.gain,
            ms_after = milestone.ms_after,
            "vecBreak battleFinish"
        );
        Self::tower_bytes(response::vec_break_v2_battle_finish_body(
            outcome.result,
            outcome.ap_fail_return,
            &exp_scale,
            &gold_scale,
            &rewards,
            &first_rewards,
            &unlock_stages,
            &unusual_rewards,
            &additional_rewards,
            &furniture_rewards,
            b"[]",
            false,
            b"[]",
            milestone.ms_before,
            milestone.ms_after,
            now,
            part.as_bytes(),
        ))
    }

    /// /activity/vecBreakV2/battleFinish 的空壳响应（缺 data）。
    fn vec_break_finish_shell(&mut self, uid: &str, result: i64) -> ShardResult {
        let part = self.tower_part(uid);
        Self::tower_bytes(response::vec_break_v2_battle_finish_body(
            result,
            0,
            b"0",
            b"0",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            b"[]",
            false,
            b"[]",
            0,
            0,
            0,
            part.as_bytes(),
        ))
    }
    /// 模块 #22：/recalRune/battleStart（WAL op=186）。
    fn recal_rune_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        season_id: &str,
        stage_id: &str,
        runes: &[String],
    ) -> ShardResult {
        let tables = self.recal_rune.clone();
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::recal_rune_battle_start(
                &mut player.player,
                &tables,
                season_id,
                stage_id,
                runes,
                now,
            )
            .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({
            "seasonId": season_id,
            "stageId": stage_id,
            "runes": runes,
        }))
        .unwrap_or_default();
        let part = self.tower_part(uid);
        self.log_record(now, uid, OP_RECAL_RUNE_BATTLE_START, &payload);
        tracing::info!(
            season_id,
            stage_id,
            runes = runes.len(),
            "recalRune battleStart"
        );
        let battle_id = serde_json::to_vec(Self::CRISIS_BATTLE_ID).unwrap_or_default();
        Self::tower_bytes(response::recal_rune_battle_start_body(
            0,
            &battle_id,
            part.as_bytes(),
        ))
    }

    /// 模块 #22：/recalRune/battleFinish（WAL op=187）。
    fn recal_rune_battle_finish(&mut self, uid: &str, now: i64, data: Option<&str>) -> ShardResult {
        let tables = self.recal_rune.clone();
        let (outcome, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let login_time = dtnext_rules::login_time_of(&mut player.player);
            let outcome = dtnext_rules::recal_rune_battle_finish(
                &mut player.player,
                &tables,
                login_time,
                data,
                now,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            (outcome, part)
        };
        let payload = serde_json::to_vec(&serde_json::json!({
            "seasonId": &outcome.season_id,
            "stageId": &outcome.stage_id,
            "state": outcome.state,
            "score": outcome.score,
            "runes": &outcome.runes,
            "hp": outcome.hp,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_RECAL_RUNE_BATTLE_FINISH, &payload);
        tracing::info!(
            season_id = %outcome.season_id,
            stage_id = %outcome.stage_id,
            score = outcome.score,
            new_record = outcome.new_record,
            "recalRune battleFinish"
        );
        let season_id = serde_json::to_vec(&outcome.season_id).unwrap_or_default();
        let stage_id = serde_json::to_vec(&outcome.stage_id).unwrap_or_default();
        let runes = serde_json::to_vec(&outcome.runes).unwrap_or_default();
        Self::tower_bytes(response::recal_rune_battle_finish_body(
            &season_id,
            &stage_id,
            outcome.state,
            outcome.score,
            outcome.new_record,
            &runes,
            outcome.hp,
            outcome.ts,
            part.as_bytes(),
        ))
    }

    /// 模块 #22：/recalRune/gainSeasonReward（WAL op=188；只在真领取时记）。
    fn recal_rune_gain_season_reward(
        &mut self,
        uid: &str,
        now: i64,
        season_id: &str,
        reward_type: i64,
    ) -> ShardResult {
        let tables = self.recal_rune.clone();
        let package = self.package.clone();
        let (outcome, part) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let outcome = dtnext_rules::recal_rune_gain_season_reward(
                &mut player.player,
                &tables,
                package.as_deref(),
                now,
                season_id,
                reward_type,
            )
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            (outcome, part)
        };
        if outcome.changed {
            let items_json: Vec<serde_json::Value> =
                outcome.items.iter().map(|item| item.to_json()).collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "seasonId": season_id,
                "senior": reward_type == 1,
                "items": items_json,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_RECAL_RUNE_SEASON_REWARD, &payload);
        }
        tracing::info!(
            season_id,
            reward_type,
            items = outcome.items.len(),
            changed = outcome.changed,
            "recalRune gainSeasonReward"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        Self::tower_bytes(response::recal_rune_gain_season_reward_body(
            &items,
            part.as_bytes(),
        ))
    }

    /// 凭证详情使用原生 plain 响应，不消费玩家 delta。
    fn depot_voucher_detail(&mut self, uid: &str, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::voucher_info(self.package.as_deref(), self.voucher.as_deref(), item_id)
            .map(|info| dtnext_rules::detail_json(&info))
            .unwrap_or_else(|| serde_json::json!({}));
        Self::depot_plain_body(body)
    }

    fn depot_char_gacha_info(&mut self, uid: &str, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = dtnext_rules::char_info_json(self.package.as_deref(), self.voucher.as_deref(), item_id)
            .unwrap_or(serde_json::Value::Null);
        Self::depot_plain_body(serde_json::json!({ "info": info }))
    }

    fn depot_material_info(&mut self, uid: &str, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = dtnext_rules::depot::material_info_json_with_table(self.package.as_deref(), self.voucher.as_deref(), item_id).unwrap_or(serde_json::Value::Null);
        Self::depot_plain_body(serde_json::json!({ "info": info }))
    }

    fn depot_plain_body(body: serde_json::Value) -> ShardResult {
        let bytes = serde_json::to_vec(&body)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        Ok(ShardReply { bytes: Bytes::from(bytes), gzip: false })
    }

    /// 在独立状态上完成规则和响应编码；成功发生变更后才记 WAL、提交。
    fn commit_depot_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut dtnext_state::PlayerState, Option<&Package>)
            -> Result<(serde_json::Value, serde_json::Value), ShardError>,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let version = prepared.version();
        let package = self.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let (body, mut payload) = action(&mut staged.player, package.as_deref())?;
        let changed = staged.player.version() != version;
        let part = staged.take_delta_part();
        let bytes = Self::depot_merged_body(body, &part)?;
        if changed {
            payload["depotVersion"] = serde_json::json!(2);
            let payload = serde_json::to_vec(&payload)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            self.log_record(now, uid, op, &payload);
            if self.store.is_none() {
                self.synthesis_seq = self.synthesis_seq.wrapping_add(1);
            }
            let player = self.players.get_mut(uid).expect("player was prepared");
            player.player = staged.player;
            player.cache = None;
            player.building_cache = None;
        }
        Ok(ShardReply { bytes: Bytes::from(bytes), gzip: false })
    }

    fn depot_voucher_gacha(
        &mut self, uid: &str, now: i64, item_id: &str,
        inst_id: Option<&str>, char_id: &str,
    ) -> ShardResult {
        let voucher = self.voucher.clone();
        self.commit_depot_request(uid, now, OP_DEPOT_VOUCHER_GACHA, |state, package| {
            let outcome = dtnext_rules::depot::voucher_gacha_with_items(
                state, package, voucher.as_deref(), now, item_id, inst_id, char_id,
            ).map_err(ShardError::from)?.unwrap_or_default();
            Ok((serde_json::json!({ "items": outcome.reward_items }),
                serde_json::json!({ "itemId": item_id, "instId": inst_id, "charId": char_id })))
        })
    }

    fn depot_use_char_voucher(
        &mut self, uid: &str, now: i64, item_id: &str, inst_id: Option<&str>,
    ) -> ShardResult {
        let voucher = self.voucher.clone();
        let seq = self.store.as_ref().map(|store| store.next_seq).unwrap_or(self.synthesis_seq.wrapping_add(1));
        self.commit_depot_request(uid, now, OP_DEPOT_USE_CHAR_VOUCHER, |state, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包缺失"))?;
            let mut rng = dtnext_rules::VoucherRng::new(
                dtnext_rules::voucher_seed(uid, seq, now, item_id, 1));
            let picked = dtnext_rules::plan_char_voucher(Some(package), voucher.as_deref(), item_id, &mut rng)
                .map_err(ShardError::from)?;
            let mut char_get = Vec::<serde_json::Value>::new();
            if let Some(picked) = &picked {
                if let Some(outcome) = dtnext_rules::depot::apply_char_voucher_with_table(
                    state, package, voucher.as_deref(), now, item_id, inst_id, picked,
                ).map_err(ShardError::from)? {
                    char_get.push(serde_json::from_slice(&Self::char_get_json(&outcome)?)
                        .map_err(|error| ShardError::internal(error.to_string()))?);
                }
            }
            Ok((serde_json::json!({ "charGet": char_get }), serde_json::json!({
                "itemId": item_id, "instId": inst_id, "charId": picked.map(|item| item.id),
            })))
        })
    }

    fn depot_use_material_voucher(
        &mut self, uid: &str, now: i64, item_id: &str,
        inst_id: Option<&str>, count: Option<i64>,
    ) -> ShardResult {
        let voucher = self.voucher.clone();
        let seq = self.store.as_ref().map(|store| store.next_seq).unwrap_or(self.synthesis_seq.wrapping_add(1));
        self.commit_depot_request(uid, now, OP_DEPOT_USE_MATERIAL_VOUCHER, |state, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包缺失"))?;
            let use_count = count.unwrap_or(1);
            let mut rng = dtnext_rules::VoucherRng::new(
                dtnext_rules::voucher_seed(uid, seq, now, item_id, use_count));
            let picks = dtnext_rules::depot::prepare_material_voucher_with_table(
                state, Some(package), voucher.as_deref(), now, item_id, inst_id, use_count, &mut rng,
            ).map_err(ShardError::from)?.unwrap_or_default();
            let outcome = dtnext_rules::depot::apply_material_voucher_with_table(
                state, package, voucher.as_deref(), now, item_id, inst_id, &picks,
            ).map_err(ShardError::from)?.unwrap_or_default();
            Ok((serde_json::json!({ "itemGet": outcome.reward_items }), serde_json::json!({
                "itemId": item_id, "instId": inst_id, "count": use_count,
                "picks": picks.iter().map(|item| serde_json::json!({
                    "id": item.id, "count": item.count, "type": item.ty,
                })).collect::<Vec<_>>(),
            })))
        })
    }

    fn depot_use_full_potential(
        &mut self, uid: &str, now: i64, item_id: &str, char_inst_id: Option<i64>,
    ) -> ShardResult {
        self.commit_depot_request(uid, now, OP_DEPOT_USE_FULL_POTENTIAL, |state, package| {
            dtnext_rules::use_full_potential(state, package, item_id, char_inst_id)
                .map_err(ShardError::from)?;
            Ok((serde_json::json!({}), serde_json::json!({
                "itemId": item_id, "charInstId": char_inst_id,
            })))
        })
    }

    fn depot_use_option_voucher(
        &mut self, uid: &str, now: i64, item_id: &str,
        inst_id: Option<&str>, voucher_count: Option<i64>, choices: &serde_json::Value,
    ) -> ShardResult {
        let voucher = self.voucher.clone();
        self.commit_depot_request(uid, now, OP_DEPOT_USE_OPTION_VOUCHER, |state, package| {
            let outcome = dtnext_rules::depot::use_option_voucher_with_items(
                state, package, voucher.as_deref(), now, item_id, inst_id, voucher_count, choices,
            ).map_err(ShardError::from)?.unwrap_or_default();
            Ok((serde_json::json!({ "itemGet": outcome.reward_items }), serde_json::json!({
                "itemId": item_id, "instId": inst_id, "voucherCount": voucher_count, "choices": choices,
            })))
        })
    }

    /// /mailCollection/getList：按玩家的独立历史读取；旧已读邮件仅作保守回填来源。
    fn mail_collection_snapshot(&mut self, uid: &str) -> ShardResult {
        let inbox = self.mail_row(uid)?.unwrap_or_default();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let history = Self::mail_collection_history(&mut player.player, &inbox);
        // 客户端可能比服务端内容包新；已拥有的记录不能再被旧展示目录过滤掉。
        let collections: Vec<_> = history.into_iter().collect();
        tracing::info!(count = collections.len(), "getMailCollectionList");
        let body = serde_json::to_vec(&serde_json::json!({
            "collections": collections,
            "extra": Vec::<serde_json::Value>::new(),
        }))
        .map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(body),
            gzip: false,
        })
    }

    /// 奖励列表序列化（响应里的 items 字段）。
    fn granted_items_json(items: &[dtnext_rules::GrantedItem]) -> Result<Vec<u8>, ShardError> {
        let values: Vec<serde_json::Value> = items.iter().map(|item| item.to_json()).collect();
        serde_json::to_vec(&values).map_err(|err| ShardError::internal(err.to_string()))
    }
    /// 结算奖励列表 → JSON 值（battleFinish 的 WAL payload 用）。
    fn finish_reward_json(items: &[dtnext_rules::GrantedItem]) -> Vec<serde_json::Value> {
        items.iter().map(|item| item.to_json()).collect()
    }
    fn retro_pass_reward(&mut self, uid: &str, now: i64, retro_id: &str, activity_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, persist::OP_RETRO_PASS_REWARD,
            serde_json::json!({"retroId": retro_id, "activityId": activity_id}), |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯补领"))?;
            let items = dtnext_rules::retro_pass_reward(&mut player.player, package, now, retro_id, activity_id)
                .map_err(ShardError::from)?;
            let items = PlayerWorker::granted_items_json(&items)?;
            let part = player.take_delta_part();
            Ok(ShardReply { bytes: Bytes::from(response::retro_pass_reward_body(&items, part.as_bytes())), gzip: false })
        })
    }

    fn retro_unlock_block(&mut self, uid: &str, now: i64, retro_id: &str) -> ShardResult {
        self.commit_prepared_request(uid, now, OP_RETRO_UNLOCK_BLOCK,
            serde_json::json!({ "retroId": retro_id, "retroVersion": 2 }), |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
            let outcome = dtnext_rules::unlock_retro_block(&mut player.player, package, now, retro_id)
                .map_err(ShardError::from)?;
            tracing::info!(retro_id, unlocked = outcome.unlocked, coin = outcome.coin, "unlockRetroBlock");
            let result = if outcome.unlocked { 0 } else { 1 };
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::retro_unlock_block_body(result, part.as_bytes())),
                gzip: false,
            })
        })
    }

    /// 模块 #13：/retro/getRetroTrailReward（准备态校验、版本化 WAL 与原子发奖；WAL op=118）。
    fn retro_trail_reward(
        &mut self,
        uid: &str,
        now: i64,
        retro_id: &str,
        reward_id: &str,
    ) -> ShardResult {
        self.commit_prepared_request(uid, now, OP_RETRO_TRAIL_REWARD,
            serde_json::json!({ "retroId": retro_id, "rewardId": reward_id, "retroVersion": 2 }), |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
            let items = dtnext_rules::retro_trail_reward(&mut player.player, package, now, retro_id, reward_id)
                .map_err(ShardError::from)?;
            tracing::info!(retro_id, reward_id, items = items.len(), "getRetroTrailReward");
            let js = Self::granted_items_json(&items)?;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::retro_trail_reward_body(&js, part.as_bytes())),
                gzip: false,
            })
        })
    }
    /// 模块 #14：/campaignV2/getBreakReward（先写 WAL，再按档位发放突破奖励；WAL op=119）。
    fn campaign_break_reward(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        index_list: &[i64],
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理剿灭奖励请求"))?;
        let outcome = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::break_reward(&mut player.player, &package, now, stage_id, index_list)
                .map_err(ShardError::from)?
        };
        let payload = serde_json::to_vec(&serde_json::json!({
            "stageId": stage_id,
            "indexList": index_list,
            "campaignVersion": 2,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_CAMPAIGN_BREAK_REWARD, &payload);
        tracing::info!(
            stage_id,
            fee_add = outcome.fee_add,
            items = outcome.items.len(),
            all_claimed = outcome.all_claimed,
            "getBreakReward"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::get_break_reward_body(
                outcome.fee_add,
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #14：/campaignV2/getExMissionReward（先写 WAL，再领委托任务奖励；WAL op=120）。
    fn campaign_ex_mission_reward(&mut self, uid: &str, now: i64, mission_id: &str) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理剿灭委托请求"))?;
        let fee_add = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::ex_mission_reward(&mut player.player, &package, now, mission_id)
                .map_err(ShardError::from)?
        };
        let payload =
            serde_json::to_vec(&serde_json::json!({ "missionId": mission_id, "campaignVersion": 2 })).unwrap_or_default();
        self.log_record(now, uid, OP_CAMPAIGN_EX_MISSION_REWARD, &payload);
        tracing::info!(mission_id, fee_add, "getExMissionReward");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::get_ex_mission_reward_body(
                fee_add,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #14：/campaignV2/battleSweep（先写 WAL，再消耗代理指挥卡与理智结算合成玉；WAL op=121）。
    fn campaign_battle_sweep(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        item_id: &str,
        inst_id: Option<i64>,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理剿灭扫荡请求"))?;
        let outcome = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::battle_sweep(
                &mut player.player,
                &package,
                now,
                stage_id,
                item_id,
                inst_id,
            )
            .map_err(ShardError::from)?
        };
        let payload = serde_json::to_vec(&serde_json::json!({
            "stageId": stage_id,
            "itemId": item_id,
            "instId": inst_id,
            "campaignVersion": 2,
        }))
        .unwrap_or_default();
        if outcome.result == 0 { self.log_record(now, uid, OP_CAMPAIGN_BATTLE_SWEEP, &payload); }
        tracing::info!(
            stage_id,
            item_id,
            result = outcome.result,
            before = outcome.current_fee_before,
            after = outcome.current_fee_after,
            "battleSweep"
        );
        let diamonds = Self::granted_items_json(&outcome.diamond_rewards)?;
        let rewards = Self::granted_items_json(&outcome.rewards)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::battle_sweep_body(
                outcome.result,
                outcome.ap_return,
                &rewards,
                b"[]",
                b"[]",
                b"[]",
                b"[]",
                &diamonds,
                outcome.current_fee_before,
                outcome.current_fee_after,
                b"[]",
                b"[]",
                b"[]",
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #11：/charBuild/getSpCharMissionReward（先写 WAL，再发异格任务奖励；WAL op=108）。
    fn sp_char_mission_reward(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        mission_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "charId": char_id, "missionId": mission_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SP_CHAR_MISSION_REWARD, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.sp_char_mission_reward_response(now, char_id, mission_id, package.as_deref())
    }

    /// 模块 #11：/charBuild/addonStory/unlock（先写 WAL，再解锁密录；WAL op=109）。
    fn addon_story_unlock(
        &mut self,
        uid: &str,
        now: i64,
        char_id: &str,
        story_id: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "charId": char_id, "storyId": story_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_ADDON_STORY_UNLOCK, &payload);
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.addon_story_unlock_response(now, char_id, story_id, package.as_deref())
    }

    /// 模块 #8：/quest/getMainlineCache（准备成功并写 WAL 后清空主线奖励缓存；WAL op=93）。
    fn get_mainline_cache(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_quest_request(uid, now, OP_GET_MAINLINE_CACHE, |player, package| {
            player.get_mainline_cache_response(now, package)
        })
    }

    /// 模块 #8：/quest/getCowLevelReward（准备成功并写 WAL 后发牛关奖励；WAL op=94）。
    fn get_cow_level_reward(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        self.commit_quest_request(uid, now, OP_GET_COW_LEVEL_REWARD, |player, package| { player.get_cow_level_reward_response(now, stage_id, package) })
    }

    /// 模块 #8：/quest/getMainlineRecordRewards（准备成功并写 WAL 后发节点奖励；WAL op=95）。
    fn get_mainline_record_rewards(&mut self, uid: &str, now: i64, stage_ids: &[String]) -> ShardResult {
        self.commit_quest_request(uid, now, OP_GET_MAINLINE_RECORD_REWARDS, |player, package| {
            player.get_mainline_record_rewards_response(now, stage_ids, package)
        })
    }

    /// 模块 #8：/quest/getAssistList 的职业查询（只读；缺内容包时逐项 null）。
    fn quest_char_professions(&mut self, char_ids: &[String]) -> ShardResult {
        let professions: Vec<Option<String>> = match self.package.as_deref() {
            Some(package) => char_ids
                .iter()
                .map(|char_id| dtnext_rules::char_profession(package, char_id))
                .collect(),
            None => vec![None; char_ids.len()],
        };
        let display_limit = self.package.as_deref()
            .and_then(|package| package.root_record("gamedata_const", "clz_Torappu_GameDataConsts"))
            .and_then(|root| root.i64("MaxSquadAssistDisplayNum"))
            .and_then(|limit| usize::try_from(limit).ok()).unwrap_or(0);
        let bytes = serde_json::to_vec(&(professions, display_limit))
            .map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }
    /// 模块 #5：/charBuild/lockChar（校验空操作，不写 WAL）。
    fn lock_char(&mut self, uid: &str, char_inst_ids: &[i64]) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.lock_char_response(char_inst_ids)
    }

    /// 模块 #5：/charBuild/sellChar（校验空操作，不写 WAL）。
    fn sell_char(&mut self, uid: &str, char_inst_ids: &[i64]) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.sell_char_response(char_inst_ids)
    }

    /// 社交：/social/setAssistCharList（校验成功才记录 v2 WAL）。
    fn set_assist_char_list(
        &mut self,
        uid: &str,
        now: i64,
        assist_char_list: &[serde_json::Value],
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "assistCharList": assist_char_list });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let response = player.set_assist_char_list_response(assist_char_list)?;
        self.log_record(now, uid, persist::OP_SET_ASSIST_CHAR_LIST_V2, &payload);
        Ok(response)
    }

    /// 社交：/social/setCardShowMedal（校验成功才记录 v2 WAL）。
    fn set_card_show_medal(
        &mut self,
        uid: &str,
        now: i64,
        board_type: &str,
        custom_index: &str,
        template_group: &str,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({
            "type": board_type,
            "customIndex": custom_index,
            "templateGroup": template_group,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        let package = self.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let response = player.set_card_show_medal_response(
            board_type,
            custom_index,
            template_group,
            package.as_deref(),
        )?;
        self.log_record(now, uid, persist::OP_SET_CARD_SHOW_MEDAL_V2, &payload);
        Ok(response)
    }

    /// 社交：/social/receiveSocialPoint（成功领取后记录 v2 WAL）。
    fn receive_social_point(&mut self, uid: &str, now: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let response = player.receive_social_point_response()?;
        self.log_record(now, uid, persist::OP_RECEIVE_SOCIAL_POINT_V2, b"");
        Ok(response)
    }

    /// /user 写操作先完成规则和编码，再写 WAL 并整体提交。
    fn change_secretary(&mut self, uid: &str, now: i64, char_inst_id: i64, skin_id: Option<&str>) -> ShardResult {
        self.commit_user_request(uid, now, OP_CHANGE_SECRETARY,
            serde_json::json!({"charInstId": char_inst_id, "skinId": skin_id}),
            |player, _| player.change_secretary_response(char_inst_id, skin_id))
    }

    fn change_avatar(&mut self, uid: &str, now: i64, avatar_type: &str, avatar_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_CHANGE_AVATAR,
            serde_json::json!({"type": avatar_type, "id": avatar_id}),
            |player, package| player.change_avatar_response(avatar_type, avatar_id, package))
    }

    fn change_resume(&mut self, uid: &str, now: i64, resume: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_CHANGE_RESUME, serde_json::json!({"resume": resume}),
            |player, _| player.change_resume_response(resume))
    }

    fn bind_nick_name(&mut self, uid: &str, now: i64, nick_name: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_BIND_NICK_NAME, serde_json::json!({"nickName": nick_name}),
            |player, _| player.bind_nick_name_response(nick_name))
    }

    fn use_rename_card(&mut self, uid: &str, now: i64, item_id: &str, inst_id: Option<i64>, nick_name: &str) -> ShardResult {
        let inst = inst_id.map(|value| value.to_string());
        self.commit_user_request(uid, now, OP_USE_RENAME_CARD,
            serde_json::json!({"itemId": item_id, "instId": inst, "nickName": nick_name}),
            |player, package| player.use_rename_card_response(now, item_id, inst.as_deref(), nick_name, package))
    }

    fn buy_ap(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request(uid, now, OP_BUY_AP, serde_json::json!({}),
            |player, package| player.buy_ap_response(now, package))
    }

    fn exchange_diamond_shard(&mut self, uid: &str, now: i64, count: i64) -> ShardResult {
        self.commit_user_request(uid, now, OP_EXCHANGE_DIAMOND_SHARD, serde_json::json!({"count": count}),
            |player, package| player.exchange_diamond_shard_response(count, package))
    }

    fn use_items(&mut self, uid: &str, now: i64, items: &serde_json::Value) -> ShardResult {
        self.commit_user_request(uid, now, OP_USE_ITEMS, serde_json::json!({"items": items}),
            |player, package| player.use_items_response(items, now, package))
    }

    fn use_item(&mut self, uid: &str, now: i64, item_id: &str, inst_id: Option<&str>, count: i64) -> ShardResult {
        self.commit_user_request(uid, now, OP_USE_ITEM,
            serde_json::json!({"itemId": item_id, "instId": inst_id, "count": count}),
            |player, _| player.use_item_response(now, item_id, inst_id, count))
    }

    /// 模块 #2：/building/workshopSynthesis（先算计划 → 写 WAL → 执行，响应带 results + delta）。
    ///
    /// 计划阶段只读状态（校验/钳制成本、随机判定副产物与蓄力），随机种子绑在 WAL 记录的
    /// (seq, ts) 上，重放时同一条记录得到同样的计划；执行阶段才写状态。
    fn workshop_synthesis(
        &mut self,
        uid: &str,
        now: i64,
        formula_id: &str,
        times: i64,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let Some(package) = self.package.clone() else {
            // 没有内容包就没有配方表，按 no-op 返回（保持客户端交互不报错）。
            let player = self
                .players
                .get_mut(uid)
                .expect("player entry was just ensured");
            return Ok(player.workshop_synthesis_reply(None));
        };
        let seq = match self.store.as_ref() {
            Some(store) => store.next_seq,
            None => {
                self.synthesis_seq += 1;
                self.synthesis_seq
            }
        };
        let plan = {
            let formulas = &self.workshop_formulas;
            let bonus = &self.workshop_bonus;
            let items = &self.item_catalog;
            let names = &self.char_names;
            let player = self
                .players
                .get_mut(uid)
                .expect("player entry was just ensured");
            let seed = dtnext_rules::synthesis_seed(uid, seq, now, formula_id, times);
            let mut rng = dtnext_rules::SeededRng::new(seed);
            dtnext_rules::plan_workshop_synthesis(
                &mut player.player,
                formulas,
                bonus,
                items,
                names,
                package.as_ref(),
                formula_id,
                times,
                &mut rng,
            )
            .map_err(ShardError::from)?
        };
        let payload = serde_json::json!({
            "formulaId": formula_id,
            "times": times,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_WORKSHOP_SYNTHESIS, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let outcome = match &plan {
            Some(plan) => dtnext_rules::apply_workshop_synthesis(&mut player.player, plan)
                .map_err(ShardError::from)?,
            None => dtnext_rules::SynthesisOutcome::default(),
        };
        // 任务事件：合成产物（按产物总数）与副产物（每次触发 +1）。
        // 实时路径直接走 plan/apply，绕过了 rules 的 workshop_synthesis 包装，必须在此派发。
        if let Some(plan) = &plan {
            let produced = plan.item_count.saturating_mul(plan.applied);
            if produced > 0 {
                let _ = dtnext_rules::mission_on_workshop_synthesis(
                    &mut player.player,
                    &package,
                    &plan.item_id,
                    produced,
                );
            }
            if !plan.bonus.is_empty() {
                let _ = dtnext_rules::mission_on_workshop_ex_bonus(&mut player.player, &package);
            }
            if plan.applied > 0 {
                // 当前配方勋章均无奖励组；同响应更新进度/达成及集齐章，无额外完成推送。
                dtnext_rules::medal_progress::settle_event_counter_medals(
                    &mut player.player,
                    &package,
                    now,
                    "BuildingWorkshopSynthesisGroupByID",
                )
                .map_err(ShardError::from)?;
            }
        }
        Ok(player.workshop_synthesis_reply(
            outcome
                .item_id
                .as_deref()
                .map(|item_id| (item_id, outcome.applied)),
        ))
    }

    /// 执行一条管理面控制命令（只读；失败只回错误，不改变分片状态）。
    fn handle_control(&mut self, req: ControlRequest) {
        match req {
            ControlRequest::Ping { reply } => {
                let _ = reply.send(Ok(ControlReply::Pong));
            }
            ControlRequest::Stats { reply } => {
                let _ = reply.send(Ok(ControlReply::Stats(self.control_stats())));
            }
            ControlRequest::ListPlayers { limit, reply } => {
                let _ = reply.send(Ok(ControlReply::Players(self.control_list_players(limit))));
            }
            ControlRequest::PlayerMeta { uid, reply } => {
                let _ = reply.send(self.control_player_meta(&uid));
            }
            ControlRequest::ReadPartition { uid, key, reply } => {
                let _ = reply.send(self.control_read_partition(&uid, &key));
            }
        }
    }

    /// 分片概要：只做计数/元数据读取，不动玩家状态。
    fn control_stats(&self) -> ControlStats {
        let (store_ok, wal_bytes, log_dir) = match self.store.as_ref() {
            // 读目录失败时 wal_bytes 记 0；store_ok 与 log_dir 仍如实给出，降级可见。
            Some(store) => (
                !store.wal_failed,
                store_log_bytes(&store.dir),
                Some(store.dir.to_string_lossy().into_owned()),
            ),
            None => (false, 0, None),
        };
        ControlStats {
            players: self.players.len(),
            max_players: self.max_players,
            store_ok,
            wal_bytes,
            log_dir,
        }
    }

    /// 列出当前驻留内存的玩家 uid；limit 夹到 1..=10000，不物化新玩家。
    fn control_list_players(&self, limit: usize) -> Vec<ControlPlayer> {
        let limit = limit.clamp(1, 10_000);
        self.players
            .keys()
            .take(limit)
            .map(|uid| ControlPlayer { uid: uid.clone() })
            .collect()
    }

    /// 玩家元信息：Phase 1 允许按需物化（管理面查单个玩家详情时容忍一次
    /// 快照/WAL 加载与重放）；Phase 2 若要做全量巡检，应换成不改 LRU 的只读枚举。
    fn control_player_meta(&mut self, uid: &str) -> ControlResult {
        validate_control_token(uid, "uid")?;
        let player = self
            .player_mut(uid)
            .map_err(|err| ControlError::new(format!("load player {uid}: {err:#}")))?;
        let version = player.player.version();
        let partitions = player.player.partition_keys().map(str::to_owned).collect();
        Ok(ControlReply::PlayerMeta(Some(ControlPlayerMeta {
            uid: uid.to_owned(),
            version,
            partitions,
        })))
    }

    /// 读单个分区的完整 JSON 字节；分区不存在回 None，超过 1 MiB 回错误。
    fn control_read_partition(&mut self, uid: &str, key: &str) -> ControlResult {
        validate_control_token(uid, "uid")?;
        validate_control_token(key, "partition key")?;
        let player = self
            .player_mut(uid)
            .map_err(|err| ControlError::new(format!("load player {uid}: {err:#}")))?;
        let mut out = Vec::new();
        if !player.player.append_partition_json(key, &mut out) {
            return Ok(ControlReply::Partition(None));
        }
        // 单分区上限 1 MiB：正常分区（如 dungeon 约 263KB）不会触发，超限视为存档异常。
        if out.len() > 1024 * 1024 {
            return Err(ControlError::new("partition too large"));
        }
        Ok(ControlReply::Partition(Some(out)))
    }

    /// 取玩家；不存在则先从持久化状态物化（快照/cold/种子 + 尾部 WAL 重放）。
    fn player_mut(&mut self, uid: &str) -> Result<&mut PlayerWorker> {
        self.access_seq += 1;
        let seq = self.access_seq;
        if !self.players.contains_key(uid) {
            if self.players.len() >= self.max_players {
                self.evict_lru();
            }
            let mut state = match self.store.as_mut() {
                Some(store) => store
                    .materialize(
                        &self.seed,
                        self.package.as_ref(),
                        &self.manufact_formulas,
                        &self.workshop_formulas,
                        &self.workshop_bonus,
                        &self.item_catalog,
                        &self.char_names,
                        &self.building_constants,
                        &self.trading,
                        &self.clue,
                        self.furniture.as_ref(),
                        self.voucher.as_deref(),
                        self.shop.as_deref(),
                        self.crisis.as_deref(),
                        self.gacha.as_deref(),
                        uid,
                    )
                    .with_context(|| format!("load player state for uid {uid}"))?,
                None => {
                    let mut state = self.seed.load()
                        .with_context(|| format!("load player state for uid {uid}"))?;
                    if matches!(self.seed, PlayerSeed::Minimal) {
                        dtnext_rules::gacha::initialize_fresh_gacha_pity(&mut state)?;
                    }
                    state
                },
            };
            if self.store.is_none() {
                let repair = dtnext_rules::save_repair::prepare(&mut state, self.package.as_deref(), uid)?;
                repair.apply(&mut state)?;
                state.clear_dirty();
            }
            self.players.insert(
                uid.to_owned(),
                PlayerWorker::new(state, self.package.clone()),
            );
        }
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.last_used = seq;
        Ok(player)
    }

    /// LRU 淘汰：状态先落 cold.log（含 base_seq），再次访问时可恢复。
    fn evict_lru(&mut self) {
        let victim = self
            .players
            .iter()
            .min_by_key(|(_, player)| player.last_used)
            .map(|(uid, _)| uid.clone());
        let Some(uid) = victim else { return };
        let Some(mut player) = self.players.remove(&uid) else {
            return;
        };
        let mut persisted = false;
        if let Some(store) = self.store.as_mut() {
            // 只把改过的分区写进状态库（dungeon 263KB，而不是整玩家 1.3MB）。
            let seq = store.next_seq;
            // 淘汰后玩家不再有 WAL 之外的副本，落库必须 fsync（否则回收 WAL 后会丢状态）。
            let parts = player.player.take_persist_partitions();
            if !parts.is_empty() {
                if let Err(err) = store.db.save_player_durable(&uid, seq, &parts, &[]) {
                    tracing::warn!(uid = %uid, error = %err, "save evicted player partitions failed");
                }
            }
            persisted = true;
        }
        tracing::warn!(
            uid = %uid,
            players = self.players.len(),
            persisted,
            "evict player state"
        );
    }

    fn maybe_snapshot(&mut self) {
        let (Some(store), Some(interval)) = (self.store.as_ref(), self.snapshot_interval) else {
            return;
        };
        if store.next_seq == store.snapshot_seq {
            return;
        }
        if store.last_snapshot_at.elapsed() < interval {
            return;
        }
        if let Err(err) = self.snapshot() {
            tracing::warn!(error = %err, "shard snapshot failed");
        }
    }

    /// 写状态库 → 清 pending/dirty → 轮换 WAL。
    ///
    /// 只落「自上次快照以来写过 WAL 的玩家」的脏分区；只有 WAL 尾部、从未物化的玩家
    /// （崩溃恢复后的待重放记录）临时物化后一并落库，之后才能安全删除旧 WAL 文件。
    fn snapshot(&mut self) -> Result<()> {
        let ShardWorker {
            seed,
            package,
            voucher,
            shop,
            crisis,
            gacha,
            manufact_formulas,
            workshop_formulas,
            workshop_bonus,
            item_catalog,
            char_names,
            building_constants,
            trading,
            clue,
            furniture,
            players,
            store,
            ..
        } = self;
        let Some(store) = store.as_mut() else {
            return Ok(());
        };
        let seq = store.next_seq;
        if seq == store.snapshot_seq {
            return Ok(());
        }
        let started = Instant::now();
        let mut players_written = 0usize;
        let mut partitions_written = 0usize;
        let mut bytes_written = 0usize;
        let dirty: Vec<String> = store.dirty.iter().cloned().collect();
        for uid in dirty {
            let Some(player) = players.get_mut(&uid) else {
                continue;
            };
            let parts = if store.full_save.remove(&uid) {
                player.player.take_full_partitions()
            } else {
                player.player.take_persist_partitions()
            };
            if parts.is_empty() {
                continue;
            }
            partitions_written += parts.len();
            bytes_written += parts.iter().map(|(_, bytes)| bytes.len()).sum::<usize>();
            store
                .db
                .save_player(&uid, seq, &parts, &[])
                .with_context(|| format!("save player {uid} partitions"))?;
            players_written += 1;
        }
        let pending_uids: Vec<String> = store.pending.keys().cloned().collect();
        for uid in pending_uids {
            if players.contains_key(&uid) {
                continue;
            }
            let mut state = store.materialize(
                seed,
                package.as_ref(),
                manufact_formulas,
                workshop_formulas,
                workshop_bonus,
                item_catalog,
                char_names,
                building_constants,
                trading,
                clue,
                furniture.as_ref(),
                voucher.as_deref(),
                shop.as_deref(),
                crisis.as_deref(),
                gacha.as_deref(),
                &uid,
            )?;
            let parts = if store.full_save.remove(&uid) {
                state.take_full_partitions()
            } else {
                state.take_persist_partitions()
            };
            if parts.is_empty() {
                continue;
            }
            partitions_written += parts.len();
            bytes_written += parts.iter().map(|(_, bytes)| bytes.len()).sum::<usize>();
            store
                .db
                .save_player(&uid, seq, &parts, &[])
                .with_context(|| format!("save pending player {uid} partitions"))?;
            players_written += 1;
        }
        // 先把 `Durability::None` 提交的分区行落盘，再回收旧 WAL：否则 kill -9
        // 会丢掉未 fsync 的提交，而对应 WAL 已经删掉，状态无法重放。
        store.db.flush_durable(seq)?;
        store.pending.clear();
        store.wal.close();
        persist::delete_wal_files_before(&store.dir, seq);
        store.wal = WalWriter::create(&store.dir, store.shard_id, seq)?;
        store.snapshot_seq = seq;
        store.last_snapshot_at = Instant::now();
        store.dirty.clear();
        tracing::info!(
            shard = store.shard_id,
            seq,
            players = players_written,
            partitions = partitions_written,
            bytes = bytes_written,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "shard state store snapshot written"
        );
        Ok(())
    }

    /// 关停：写最终快照、压缩库文件并关闭 WAL。
    fn shutdown(&mut self) {
        if let Err(err) = self.snapshot() {
            tracing::warn!(error = %err, "final shard snapshot failed");
        }
        if let Some(store) = self.store.as_mut() {
            match store.db.compact() {
                Ok(compacted) => {
                    tracing::info!(shard = store.shard_id, compacted, "state store compacted")
                }
                Err(err) => tracing::warn!(error = %err, "state store compaction failed"),
            }
        }
        self.close();
    }

    /// 只关闭 WAL（不写快照，等同崩溃现场）。
    fn close(&mut self) {
        if let Some(mut store) = self.store.take() {
            store.wal.close();
        }
    }
    /// 模块 #172：/rlv2/createGame（建局；current 全量 + 主题 outer 补齐）。
    fn rlv2_create_game(
        &mut self,
        uid: &str,
        now: i64,
        theme: &str,
        mode: &str,
        mode_grade: i64,
        predefined_id: Option<&str>,
        activity_id: Option<&str>,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let args = dtnext_rules::rlv2::CreateGameArgs {
            theme: theme.to_string(),
            mode: mode.to_string(),
            mode_grade,
            predefined_id: predefined_id.map(str::to_string),
            activity_id: activity_id.map(str::to_string),
        };
        let pushes = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::create_game(&mut player.player, &package, now, &args)
                .map_err(ShardError::from)?
        };
        let payload = serde_json::to_vec(&serde_json::json!({
            "theme": theme,
            "mode": mode,
            "modeGrade": mode_grade,
            "predefinedId": predefined_id,
            "activityId": activity_id,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_RLV2_CREATE_GAME, &payload);
        tracing::info!(theme, mode, mode_grade, "rlv2 createGame");
        let push_bytes =
            serde_json::to_vec(&pushes).map_err(|err| ShardError::internal(err.to_string()))?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_create_game_body(
                &push_bytes,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #172：/rlv2/chooseInitialRelic（选开局分队藏品）。
    fn rlv2_choose_initial_relic(&mut self, uid: &str, now: i64, select: &str) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::choose_initial_relic(&mut player.player, &package, now, select)
                .map_err(ShardError::from)?;
        }
        let payload =
            serde_json::to_vec(&serde_json::json!({ "select": select })).unwrap_or_default();
        self.log_record(now, uid, OP_RLV2_CHOOSE_INITIAL_RELIC, &payload);
        tracing::info!(select, "rlv2 chooseInitialRelic");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_choose_initial_relic_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #172：/rlv2/chooseInitialRecruitSet（选开局招募组并发券）。
    fn rlv2_choose_initial_recruit_set(
        &mut self,
        uid: &str,
        now: i64,
        select: &str,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::choose_initial_recruit_set(
                &mut player.player,
                &package,
                now,
                select,
            )
            .map_err(ShardError::from)?;
        }
        let payload =
            serde_json::to_vec(&serde_json::json!({ "select": select })).unwrap_or_default();
        self.log_record(now, uid, OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET, &payload);
        tracing::info!(select, "rlv2 chooseInitialRecruitSet");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_choose_initial_recruit_set_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #172 / 切片 186：/rlv2/giveUpGame（阶段 2 写 current.record.brief + GAME_SETTLE pending；
    /// 无对局回 result="ok" 且不写 WAL/不写状态）。
    fn rlv2_give_up_game(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let outcome = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::give_up_game(&mut player.player, &package, now)
                .map_err(ShardError::from)?
        };
        let result = match outcome {
            dtnext_rules::rlv2::GiveUpOutcome::Cleared => {
                self.log_record(now, uid, OP_RLV2_GIVE_UP_GAME, &[]);
                tracing::info!("rlv2 giveUpGame");
                serde_json::Value::String(String::from("ok"))
            }
            // 官方 wire 的 result 恒为字符串 "ok"（抓包 rlv2_giveUpGame_response90.json）；
            // 无对局时客户端本来不会调用，这里也回 ok 保持形状一致，且不写 WAL/不写状态。
            dtnext_rules::rlv2::GiveUpOutcome::NoRun => {
                serde_json::Value::String(String::from("ok"))
            }
        };
        let result_bytes = serde_json::to_vec(&result).unwrap_or_default();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_give_up_game_body(
                &result_bytes,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #175：/rlv2/finishEvent（进入第 1 层；官方响应顶层只有 playerDataDelta）。
    fn rlv2_finish_event(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::finish_event(&mut player.player, &package, now)
                .map_err(ShardError::from)?;
        }
        self.log_record(now, uid, OP_RLV2_FINISH_EVENT, &[]);
        tracing::info!("rlv2 finishEvent");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_finish_event_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #177：/rlv2/moveAndBattleStart（移动开战；官方响应顶层 battleId + playerDataDelta）。
    fn rlv2_move_and_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        to: &serde_json::Value,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let battle_id = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::move_and_battle_start(&mut player.player, &package, now, to)
                .map_err(ShardError::from)?
        };
        let payload = serde_json::to_vec(&serde_json::json!({
            "to": to,
            "battleId": battle_id,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_RLV2_MOVE_AND_BATTLE_START, &payload);
        tracing::info!(battle_id = %battle_id, "rlv2 moveAndBattleStart");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        let battle_id_bytes = serde_json::to_vec(&battle_id).unwrap_or_default();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_move_and_battle_start_body(
                &battle_id_bytes,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #177：/rlv2/battleFinish（解密战报、结算经验与 pending；官方响应只有 playerDataDelta）。
    fn rlv2_battle_finish(&mut self, uid: &str, now: i64, data: &str) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let outcome = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::battle_finish_with_data(&mut player.player, &package, now, data)
                .map_err(ShardError::from)?
        };
        let (report, finish) = outcome;
        let payload = serde_json::to_vec(&serde_json::json!({
            "completeState": report.complete_state,
            "killCnt": report.kill_cnt,
            "interrupt": report.interrupt,
            "giveUp": report.give_up,
        }))
        .unwrap_or_default();
        self.log_record(now, uid, OP_RLV2_BATTLE_FINISH, &payload);
        tracing::info!(
            complete_state = report.complete_state,
            victory = finish.victory,
            final_battle = finish.final_battle,
            "rlv2 battleFinish"
        );
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_battle_finish_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #178：/rlv2/chooseBattleReward（领取一组战斗奖励；官方响应只有 playerDataDelta）。
    fn rlv2_choose_battle_reward(
        &mut self,
        uid: &str,
        now: i64,
        index: i64,
        sub: i64,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::choose_battle_reward(&mut player.player, &package, now, index, sub)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({ "index": index, "sub": sub }))
                .unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_CHOOSE_BATTLE_REWARD, &payload);
        }
        tracing::info!(index, sub, "rlv2 chooseBattleReward");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_choose_battle_reward_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #178：/rlv2/finishBattleReward（清 BATTLE_REWARD 回到 WAIT_MOVE）。
    fn rlv2_finish_battle_reward(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::finish_battle_reward(&mut player.player, &package, now)
                .map_err(ShardError::from)?;
        }
        self.log_record(now, uid, OP_RLV2_FINISH_BATTLE_REWARD, &[]);
        tracing::info!("rlv2 finishBattleReward");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_finish_battle_reward_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #181：/rlv2/moveTo（普通移动；官方响应只有 playerDataDelta）。
    fn rlv2_move_to(&mut self, uid: &str, now: i64, to: &serde_json::Value) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::move_to(&mut player.player, &package, now, to)
                .map_err(ShardError::from)?;
        }
        let payload = serde_json::to_vec(&serde_json::json!({ "to": to })).unwrap_or_default();
        self.log_record(now, uid, OP_RLV2_MOVE_TO, &payload);
        tracing::info!(?to, "rlv2 moveTo");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_move_to_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #182：/rlv2/selectChoice（场景选项结算；官方响应顶层 items + playerDataDelta）。
    fn rlv2_select_choice(&mut self, uid: &str, now: i64, choice: &str) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let outcome = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::select_choice(&mut player.player, &package, now, choice)
                .map_err(ShardError::from)?
        };
        let payload =
            serde_json::to_vec(&serde_json::json!({ "choice": choice })).unwrap_or_default();
        self.log_record(now, uid, OP_RLV2_SELECT_CHOICE, &payload);
        tracing::info!(choice, items = outcome.items.len(), "rlv2 selectChoice");
        let items = serde_json::to_vec(&outcome.items).unwrap_or_else(|_| b"[]".to_vec());
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_select_choice_body(&items, part.as_bytes())),
            gzip: false,
        })
    }
    /// 模块 #176：/rlv2/confirmPredict（确认预测；官方响应顶层只有 playerDataDelta）。
    fn rlv2_confirm_predict(&mut self, uid: &str, now: i64) -> ShardResult {
        {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::confirm_predict(&mut player.player).map_err(ShardError::from)?;
        }
        self.log_record(now, uid, OP_RLV2_CONFIRM_PREDICT, &[]);
        tracing::info!("rlv2 confirmPredict");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_confirm_predict_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 切片 184：/rlv2/activeRecruitTicket（state0→1，生成候选并前插 RECRUIT）。
    fn rlv2_active_recruit_ticket(&mut self, uid: &str, now: i64, id: &str) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::active_recruit_ticket(&mut player.player, &package, now, id)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({ "id": id })).unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_ACTIVE_RECRUIT_TICKET, &payload);
        }
        tracing::info!(id, changed, "rlv2 activeRecruitTicket");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_active_recruit_ticket_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 切片 184：/rlv2/recruitChar（chars + delta；成功时扣希望并写 troop）。
    fn rlv2_recruit_char(
        &mut self,
        uid: &str,
        now: i64,
        ticket_index: &str,
        option_id: &str,
    ) -> ShardResult {
        let outcome = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::recruit_char(&mut player.player, ticket_index, option_id)
                .map_err(ShardError::from)?
        };
        if outcome.changed {
            let payload = serde_json::to_vec(&serde_json::json!({
                "ticketIndex": ticket_index,
                "optionId": option_id,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_RECRUIT_CHAR, &payload);
        }
        tracing::info!(
            ticket_index,
            option_id,
            changed = outcome.changed,
            "rlv2 recruitChar"
        );
        let chars = serde_json::to_vec(&outcome.chars).unwrap_or_else(|_| b"[]".to_vec());
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_recruit_char_body(&chars, part.as_bytes())),
            gzip: false,
        })
    }

    /// 切片 184：/rlv2/closeRecruitTicket（state→3、list=[]，票保留）。
    fn rlv2_close_recruit_ticket(&mut self, uid: &str, now: i64, id: &str) -> ShardResult {
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::close_recruit_ticket(&mut player.player, id)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({ "id": id })).unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_CLOSE_RECRUIT_TICKET, &payload);
        }
        tracing::info!(id, changed, "rlv2 closeRecruitTicket");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_close_recruit_ticket_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 切片 186：/rlv2/diceChoice（LEAVE/REROLL；响应只有 playerDataDelta）。
    fn rlv2_dice_choice(&mut self, uid: &str, now: i64, choice: &str) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::dice_choice(&mut player.player, &package, now, choice)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload =
                serde_json::to_vec(&serde_json::json!({ "choice": choice })).unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_DICE_CHOICE, &payload);
        }
        tracing::info!(choice, changed, "rlv2 diceChoice");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_dice_choice_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 阶段 2：/rlv2/gameSettle（消费 pending 里的 GAME_SETTLE；响应 game/outer/playerDataDelta）。
    fn rlv2_game_settle(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let (outcome, outer_before) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let theme = player
                .player
                .get(&["rlv2", "current", "game", "theme"])
                .and_then(|value| value.as_str().map(str::to_string));
            let outer_before = theme
                .as_ref()
                .and_then(|theme| player.player.get(&["rlv2", "outer", theme.as_str()]))
                .unwrap_or_else(|| serde_json::json!({}));
            let outcome = dtnext_rules::rlv2_settle::game_settle(&mut player.player, &package, now)
                .map_err(ShardError::from)?;
            (outcome, outer_before)
        };
        let outer = dtnext_rules::rlv2_settle::build_settle_outer(&outer_before, &outcome.outer);
        self.log_record(now, uid, OP_RLV2_GAME_SETTLE, &[]);
        tracing::info!(theme = %outcome.theme, "rlv2 gameSettle");
        let game_bytes = serde_json::to_vec(&outcome.game).unwrap_or_default();
        let outer_bytes = serde_json::to_vec(&outer).unwrap_or_default();
        // 官方结算 delta 恒带 current 全量（八节 null）与 outer.<theme> 五节全量。
        let forced: [&[&str]; 2] = [
            &["rlv2", "current"],
            &["rlv2", "outer", outcome.theme.as_str()],
        ];
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part_with_forced(&forced);
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_game_settle_body(
                &game_bytes,
                &outer_bytes,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 商店统一动作：2.7.71 shopAction 与 2.7.91 buyGoods/leaveShop 共用。
    fn rlv2_shop_action(
        &mut self,
        uid: &str,
        now: i64,
        buy: &[String],
        recycle: &[String],
        leave: bool,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::shop_action(&mut player.player, &package, now, buy, recycle, leave)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({
                "buy": buy,
                "recycle": recycle,
                "leave": leave,
            }))
            .unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_SHOP_ACTION, &payload);
        }
        tracing::info!(
            buy = buy.len(),
            recycle = recycle.len(),
            leave,
            changed,
            "rlv2 shopAction"
        );
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_shop_action_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 商店刷新：direct 立即换货；r2 dice 模式先生成 DICE，待 LEAVE 换货。
    fn rlv2_refresh_shop(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::refresh_shop(&mut player.player, &package, now)
                .map_err(ShardError::from)?
        };
        if changed {
            self.log_record(now, uid, OP_RLV2_REFRESH_SHOP, &[]);
        }
        tracing::info!(changed, "rlv2 refreshShop");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_refresh_shop_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/bankPut：投入 1 源石锭并结算 BankRewards。
    fn rlv2_bank_put(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::bank_put(&mut player.player, &package, now)
                .map_err(ShardError::from)?
        };
        if changed {
            self.log_record(now, uid, OP_RLV2_BANK_PUT, &[]);
        }
        tracing::info!(changed, "rlv2 bankPut");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_bank_put_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/bankWithdraw：fee_add/exchange 两套取款语义。
    fn rlv2_bank_withdraw(&mut self, uid: &str, now: i64, count: Option<i64>) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::bank_withdraw(&mut player.player, &package, count)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload =
                serde_json::to_vec(&serde_json::json!({ "count": count })).unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_BANK_WITHDRAW, &payload);
        }
        tracing::info!(changed, count, "rlv2 bankWithdraw");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_bank_withdraw_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/confirmTraderReturn：发放商人返回礼物并清 status。
    fn rlv2_confirm_trader_return(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::confirm_trader_return(&mut player.player, &package, now)
                .map_err(ShardError::from)?
        };
        if changed {
            self.log_record(now, uid, OP_RLV2_CONFIRM_TRADER_RETURN, &[]);
        }
        tracing::info!(changed, "rlv2 confirmTraderReturn");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_confirm_trader_return_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/confirmZoneReward：消费区域奖励展示 key，响应恒带完整 current.player。
    fn rlv2_confirm_zone_reward(&mut self, uid: &str, now: i64, item_type: &str) -> ShardResult {
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::confirm_zone_reward(&mut player.player, item_type)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({ "itemType": item_type }))
                .unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_CONFIRM_ZONE_REWARD, &payload);
        }
        tracing::info!(changed, item_type, "rlv2 confirmZoneReward");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = if changed {
            player.take_delta_part_with_forced(&[&["rlv2", "current", "player"]])
        } else {
            player.take_delta_part()
        };
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_confirm_zone_reward_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/rerollNode：rogue_4 节点变化，成功时下发改动节点/构想。
    fn rlv2_reroll_node(&mut self, uid: &str, now: i64, node_index: &str) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::reroll_node(&mut player.player, &package, now, node_index)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({ "nodeIndex": node_index }))
                .unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_REROLL_NODE, &payload);
        }
        tracing::info!(changed, node_index, "rlv2 rerollNode");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_reroll_node_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/shopBattleStart：排队 BATTLE 并把商店转为战后零价拾取状态。
    fn rlv2_shop_battle_start(&mut self, uid: &str, now: i64) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::shop_battle_start(&mut player.player, &package, now)
                .map_err(ShardError::from)?
        };
        if changed {
            self.log_record(now, uid, OP_RLV2_SHOP_BATTLE_START, &[]);
        }
        tracing::info!(changed, "rlv2 shopBattleStart");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_shop_battle_start_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/readEndingChange：确认结局变化提示。
    fn rlv2_read_ending_change(&mut self, uid: &str, now: i64) -> ShardResult {
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::read_ending_change(&mut player.player).map_err(ShardError::from)?
        };
        if changed {
            self.log_record(now, uid, OP_RLV2_READ_ENDING_CHANGE, &[]);
        }
        tracing::info!(changed, "rlv2 readEndingChange");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_read_ending_change_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/setPinned：设置/取消全局置顶主题。
    fn rlv2_set_pinned(&mut self, uid: &str, now: i64, id: Option<&str>) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理集成战略请求"))?;
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::set_pinned(&mut player.player, &package, id)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({ "id": id })).unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_SET_PINNED, &payload);
        }
        tracing::info!(changed, id = ?id, "rlv2 setPinned");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_set_pinned_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// /rlv2/chooseInitialExploreTool：消费开局探索工具 pending。
    fn rlv2_choose_initial_explore_tool(
        &mut self,
        uid: &str,
        now: i64,
        select: &str,
    ) -> ShardResult {
        let changed = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::rlv2::choose_initial_explore_tool(&mut player.player, now, select)
                .map_err(ShardError::from)?
        };
        if changed {
            let payload =
                serde_json::to_vec(&serde_json::json!({ "select": select })).unwrap_or_default();
            self.log_record(now, uid, OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL, &payload);
        }
        tracing::info!(changed, select, "rlv2 chooseInitialExploreTool");
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        let part = player.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::rlv2_choose_initial_explore_tool_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }
}

/// 分片持久化状态：状态库（redb）+ WAL 尾部 + WAL 写入器。
struct ShardStore {
    dir: PathBuf,
    shard_id: u32,
    /// 玩家状态库（按分区分行；只写被改过的分区）。
    db: PlayerDb,
    /// 快照之后、尚未物化进 players 的 WAL 记录（按 uid 分组）。
    pending: HashMap<String, Vec<Record>>,
    wal: WalWriter,
    /// 追加失败后可能存在半条记录；在恢复扫描前禁止继续向该尾部写入。
    wal_failed: bool,
    /// 下一条 WAL 记录的序号。
    next_seq: u64,
    /// 最近一次快照覆盖到的序号（< seq 的记录都已落库）。
    snapshot_seq: u64,
    last_snapshot_at: Instant,
    /// 自上次快照以来写过 WAL 的玩家（快照只落这些玩家的脏分区）。
    dirty: HashSet<String>,
    /// 还没有状态库基线的玩家（首次落库要写全量分区，不能只写脏分区）。
    full_save: HashSet<String>,
}

impl ShardStore {
    fn open(log_dir: &std::path::Path, shard_id: usize) -> Result<Self> {
        let dir = log_dir.join(format!("shard-{shard_id}"));
        let mut recovery = persist::recover(&dir, shard_id as u32)?;
        let db_path = dir.join(dtnext_store::PLAYER_DB_FILE);
        let db = PlayerDb::open(&db_path, 32 * 1024 * 1024)
            .with_context(|| format!("open state store {}", db_path.display()))?;
        let imported = import_legacy_state(&db, &dir, &mut recovery)
            .with_context(|| format!("import legacy state in {}", dir.display()))?;
        // 真正的快照边界在状态库的 shard_meta 里：旧 recover() 只看 snapshot.bin（已迁走/删除），
        // 否则会把早已落库的 WAL 记录当待重放，且新 WAL 从 0 开始编号，
        // 导致 seq < base_seq 的新记录在下次启动被当作已覆盖而永久丢失。
        let db_seq = db
            .meta_get("snapshot_seq")?
            .as_deref()
            .and_then(dtnext_store::decode_seq)
            .unwrap_or(0);
        let base = recovery.snapshot_seq.max(db_seq);
        for records in recovery.pending.values_mut() {
            records.retain(|record| record.seq >= base);
        }
        recovery.pending.retain(|_, records| !records.is_empty());
        let next_seq = base.max(recovery.next_seq);
        if next_seq != recovery.next_seq {
            recovery.wal.close();
            recovery.wal = WalWriter::create(&dir, shard_id as u32, next_seq)?;
        }
        recovery.next_seq = next_seq;
        recovery.snapshot_seq = base;
        if imported > 0 {
            tracing::info!(
                shard = shard_id,
                players = imported,
                "imported legacy snapshot/cold into state store"
            );
        }
        Ok(Self {
            dir,
            shard_id: shard_id as u32,
            db,
            pending: recovery.pending,
            wal: recovery.wal,
            wal_failed: false,
            next_seq: recovery.next_seq,
            snapshot_seq: recovery.snapshot_seq,
            last_snapshot_at: Instant::now(),
            dirty: HashSet::new(),
            full_save: HashSet::new(),
        })
    }

    /// 非玩家数据读取（邮件行等）。
    fn aux_get(&self, key: &str) -> Result<Option<Vec<u8>>> {
        self.db.aux_get(key)
    }

    /// 非玩家数据写入（立即 fsync；邮件行没有 WAL 重放兜底）。
    fn aux_set(&self, key: &str, value: &[u8]) -> Result<()> {
        self.db.aux_set_durable(key, value)
    }

    fn append(&mut self, ts: i64, uid: &str, op: u16, payload: &[u8]) {
        if let Err(err) = self.append_checked(ts, uid, op, payload) {
            tracing::warn!(
                shard = self.shard_id,
                error = %err,
                "append wal failed"
            );
        }
    }

    /// 候选态提交不能吞掉追加错误：只有写入成功才能发布状态或确认待投递事件。
    fn append_checked(&mut self, ts: i64, uid: &str, op: u16, payload: &[u8]) -> Result<()> {
        if self.wal_failed {
            anyhow::bail!("WAL append disabled after an earlier failure; recovery required");
        }
        if let Err(err) = self.wal.append(ts, uid, op, payload) {
            self.wal_failed = true;
            return Err(err);
        }
        self.next_seq = self.wal.seq();
        self.dirty.insert(uid.to_string());
        Ok(())
    }

    /// 物化一个玩家：状态库分区行 > 种子，然后按序重放 seq >= base_seq 的尾部记录。
    fn materialize(
        &mut self,
        seed: &PlayerSeed,
        package: Option<&Arc<Package>>,
        formulas: &HashMap<String, ManufactFormula>,
        workshop_formulas: &HashMap<String, WorkshopFormula>,
        workshop_bonus: &HashMap<String, Vec<String>>,
        item_catalog: &dtnext_rules::ItemCatalog,
        char_names: &dtnext_rules::CharNameIndex,
        constants: &BuildingConstants,
        trading: &TradingConstants,
        clue: &ClueConstants,
        furniture: &FurnitureIndex,
        voucher: Option<&dtnext_rules::VoucherTable>,
        shop: Option<&dtnext_rules::ShopTables>,
        crisis: Option<&dtnext_rules::CrisisTables>,
        gacha: Option<&dtnext_rules::GachaTables>,
        uid: &str,
    ) -> Result<PlayerState> {
        let loaded = self
            .db
            .load_player(uid)
            .with_context(|| format!("load state rows for uid {uid}"))?;
        let (base_seq, mut state) = match loaded {
            Some((base_seq, parts)) => (
                base_seq,
                PlayerState::from_parts(parts)
                    .with_context(|| format!("rebuild state for uid {uid}"))?,
            ),
            None => {
                // 种子里没有基线：标记首次落库写全量，否则只写脏分区会丢其余分区。
                self.full_save.insert(uid.to_string());
                let mut state = seed.load()
                    .with_context(|| format!("load seed state for uid {uid}"))?;
                if matches!(seed, PlayerSeed::Minimal)
                    && self.pending.get(uid).is_none_or(|records| records.is_empty())
                {
                    dtnext_rules::gacha::initialize_fresh_gacha_pity(&mut state)?;
                    // 独立来源日志先于其它玩家操作；即使首次寻访前崩溃，也不会丢失新建证明。
                    self.append_checked(0, uid, persist::OP_GACHA_FRESH_ORIGIN,
                        b"{\"version\":3,\"source\":\"minimal\"}")?;
                }
                (0u64, state)
            }
        };
        // 旧存档把服务端扩展键（战斗凭证/回放/抽卡保底/每日刷新标记）塞在业务分区里：
        // 物化时一次性搬进服务端专用分区 `dnExt`（幂等），再重放 WAL。
        let migrated = dtnext_rules::migrate_extensions(&mut state);
        if migrated > 0 {
            tracing::info!(
                shard = self.shard_id,
                uid,
                keys = migrated,
                "migrated legacy extension keys into dnExt"
            );
        }
        if let Some(records) = self.pending.get(uid) {
            for record in records {
                if record.seq >= base_seq {
                    if record.op == persist::OP_SAVE_REPAIR {
                        dtnext_rules::save_repair::replay(&mut state, &record.payload)
                            .with_context(|| format!("replay save repair seq {} for uid {uid}", record.seq))?;
                        continue;
                    }
                    apply_record(
                        package,
                        voucher,
                        formulas,
                        workshop_formulas,
                        workshop_bonus,
                        item_catalog,
                        char_names,
                        constants,
                        trading,
                        clue,
                        furniture,
                        shop,
                        crisis,
                        gacha,
                        &self.db,
                        &mut state,
                        record,
                    );
                }
            }
        }
        let repair = dtnext_rules::save_repair::prepare(&mut state, package.map(Arc::as_ref), uid)?;
        if !repair.is_empty() {
            // WAL 必须成功才发布候选态；失败保留 pending，下一次物化仍能完整恢复。
            self.wal.append(0, uid, persist::OP_SAVE_REPAIR, &repair.payload()?)?;
            self.next_seq = self.wal.seq();
            self.dirty.insert(uid.to_string());
            repair.apply(&mut state)?;
            tracing::warn!(shard = self.shard_id, uid, paths = ?repair.paths,
                "repaired player save fields; originals retained in dnExt.saveRepair");
        }
        self.pending.remove(uid);
        // 重放/加载产生的 delta 脏位不应跨进程（syncData 总是给全量）；
        // 持久化脏位保留：重放出来的分区仍需要落库。
        state.clear_dirty();
        // 只读请求也可能首次物化并重放日志。快照按分片 dirty 集合枚举玩家，
        // 仅保留分区脏位不足以保存重放结果，随后回收 WAL 会丢失这些修改。
        if self.full_save.contains(uid) || !state.persist_dirty_partitions().is_empty() {
            self.dirty.insert(uid.to_string());
        }
        Ok(state)
    }
}

/// 把旧版 snapshot.bin / cold.log 一次性导入状态库，然后删除旧文件。
///
/// 旧快照的每个玩家 blob 拆成顶层分区行（base_seq = 快照 seq）；cold 行保留自己的
/// base_seq（= 淘汰时的 WAL 序号）。返回导入的玩家数。
fn import_legacy_state(
    db: &PlayerDb,
    dir: &std::path::Path,
    recovery: &mut persist::Recovery,
) -> Result<usize> {
    let mut imported = 0usize;
    let mut max_seq = 0u64;
    if let Some(mut snapshot) = recovery.snapshot.take() {
        let seq = snapshot.seq;
        max_seq = max_seq.max(seq);
        let uids: Vec<String> = snapshot.players.keys().cloned().collect();
        for uid in uids {
            let Some(blob) = snapshot.read_blob(&uid)? else {
                continue;
            };
            let parts = dtnext_state::split_save_parts(&blob)
                .with_context(|| format!("split legacy snapshot blob for uid {uid}"))?;
            db.save_player(&uid, seq, &parts, &[])?;
            imported += 1;
        }
        drop(snapshot);
        let path = dir.join(persist::SNAPSHOT_FILE);
        if path.exists() {
            std::fs::remove_file(&path)
                .with_context(|| format!("remove imported snapshot {}", path.display()))?;
        }
    }
    if recovery.cold.len() > 0 {
        let uids: Vec<String> = recovery.cold.uids().cloned().collect();
        for uid in &uids {
            if let Some((base_seq, _)) = recovery.cold.read(uid)? {
                max_seq = max_seq.max(base_seq);
            }
        }
        for uid in uids {
            let Some((base_seq, blob)) = recovery.cold.read(&uid)? else {
                continue;
            };
            let parts = dtnext_state::split_save_parts(&blob)
                .with_context(|| format!("split legacy cold blob for uid {uid}"))?;
            db.save_player(&uid, base_seq, &parts, &[])?;
            imported += 1;
        }
        recovery.cold.clear()?;
        let path = dir.join(persist::COLD_FILE);
        if path.exists() {
            std::fs::remove_file(&path)
                .with_context(|| format!("remove imported cold store {}", path.display()))?;
        }
    }
    if imported > 0 {
        // 导入结果必须在删除旧 snapshot/cold 文件之前落盘：否则 kill -9 会同时失去
        // DB 里的未持久化提交和已删除的旧文件。
        db.flush_durable(max_seq)?;
    }
    // 旧文件即使为空（冷库没内容）也清掉，避免下次启动误判还有待导入数据。
    for name in [persist::SNAPSHOT_FILE, persist::COLD_FILE] {
        let path = dir.join(name);
        if path.exists() {
            std::fs::remove_file(&path)
                .with_context(|| format!("remove imported legacy file {}", path.display()))?;
        }
    }
    Ok(imported)
}

/// 重放一条模组操作（op 77/78/79）：payload {charInstId, templateId?, equipId, targetLevel?}。
fn replay_equipment(
    record: &Record,
    state: &mut PlayerState,
    package: Option<&Arc<Package>>,
    unlock: bool,
    upgrade: bool,
) {
    let Some(payload) = record_payload(record) else {
        return;
    };
    let char_inst_id = payload
        .get("charInstId")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(-1);
    let template_id = payload
        .get("templateId")
        .and_then(serde_json::Value::as_str);
    let Some(equip_id) = payload.get("equipId").and_then(serde_json::Value::as_str) else {
        return;
    };
    let Some(package) = package else {
        return;
    };
    let result = if unlock {
        dtnext_rules::unlock_equipment(state, Some(&**package), char_inst_id, template_id, equip_id)
    } else if upgrade {
        let target_level = payload
            .get("targetLevel")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        dtnext_rules::upgrade_equipment(
            state,
            Some(&**package),
            char_inst_id,
            template_id,
            equip_id,
            target_level,
        )
    } else {
        dtnext_rules::set_equipment(state, Some(&**package), char_inst_id, template_id, equip_id)
    };
    if let Err(err) = result {
        tracing::warn!(
            seq = record.seq,
            uid = %record.uid,
            error = %err,
            "replay equipment op failed; skipping"
        );
    }
}
/// 十连道具消耗：接受 [{id,count}] 数组或 {id:count} 字典。
fn gacha_item_pairs(value: &serde_json::Value) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    match value {
        serde_json::Value::Array(list) => {
            for entry in list {
                let count = entry
                    .get("count")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                if let Some(id) = entry.get("id").and_then(serde_json::Value::as_str) {
                    out.push((id.to_string(), count));
                }
            }
        }
        serde_json::Value::Object(map) => {
            for (id, count) in map {
                out.push((id.clone(), count.as_i64().unwrap_or(0)));
            }
        }
        serde_json::Value::String(id) => out.push((id.clone(), 1)),
        _ => {}
    }
    out
}
/// 随机干员与刷新标签从 WAL 读取；新旧业务语义分别重放，失败不提交半个操作。
fn replay_gacha_record(
    package: Option<&Arc<Package>>,
    gacha: Option<&dtnext_rules::GachaTables>,
    state: &mut PlayerState,
    record: &Record,
) {
    let Some(payload) = record_payload(record) else {
        return;
    };
    let Some(package) = package else {
        return;
    };
    let version = payload.get("gachaVersion").and_then(serde_json::Value::as_i64).unwrap_or(1);
    if !matches!(version, 1..=3) {
        tracing::warn!(seq = record.seq, version, "unsupported gacha WAL version; state unchanged");
        return;
    }
    let v2 = version >= 2;
    let slot = payload
        .get("slotId")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or_default();
    let pool = payload
        .get("poolId")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let integers = |key: &str| -> Vec<i64> {
        payload
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|items| items.iter().filter_map(serde_json::Value::as_i64).collect())
            .unwrap_or_default()
    };
    let strings = |key: &str| -> Vec<String> {
        payload
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let tags = integers("tags");
    let mut prepared = state.fork();
    let result = match record.op {
        OP_RECRUIT_SYNC => dtnext_rules::sync_normal_gacha(&mut prepared, record.ts).map(|_| ()),
        OP_RECRUIT_CANCEL => if v2 {
            dtnext_rules::cancel_normal_gacha(&mut prepared, package, record.ts, slot, Some(&tags))
        } else {
            dtnext_rules::recruit::cancel_normal_gacha_legacy(
                &mut prepared,
                package,
                slot,
                Some(&tags),
            )
        }
        .map(|_| ()),
        OP_RECRUIT_BUY_SLOT => {
            let apply = if v2 {
                dtnext_rules::buy_recruit_slot
            } else {
                dtnext_rules::recruit::buy_recruit_slot_legacy
            };
            apply(&mut prepared, package, slot, Some(&tags)).map(|_| ())
        }
        OP_RECRUIT_NORMAL => {
            let apply = if v2 {
                dtnext_rules::normal_gacha
            } else {
                dtnext_rules::recruit::normal_gacha_legacy
            };
            apply(
                &mut prepared,
                package,
                record.ts,
                slot,
                &integers("tagList"),
                payload
                    .get("duration")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_default(),
                Some(&tags),
            )
            .map(|_| ())
        }
        OP_RECRUIT_BOOST => {
            let apply = if v2 {
                dtnext_rules::boost_normal_gacha
            } else {
                dtnext_rules::recruit::boost_normal_gacha_legacy
            };
            apply(&mut prepared, package, record.ts, slot).map(|_| ())
        }
        OP_RECRUIT_FINISH => {
            let apply = if v2 {
                dtnext_rules::finish_normal_gacha
            } else {
                dtnext_rules::recruit::finish_normal_gacha_legacy
            };
            let outcome = dtnext_rules::FinishRecord {
                char_id: payload
                    .get("charId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                filter_tags: integers("filterTags"),
                tags,
            };
            apply(&mut prepared, package, record.ts, slot, Some(&outcome)).map(|_| ())
        }
        OP_RECRUIT_REFRESH_TAGS => {
            let apply = if v2 {
                dtnext_rules::refresh_normal_tags
            } else {
                dtnext_rules::recruit::refresh_normal_tags_legacy
            };
            apply(
                &mut prepared,
                package,
                slot,
                Some(&tags),
                Some(payload.get("stock").and_then(serde_json::Value::as_i64)),
            )
            .map(|_| ())
        }
        OP_GACHA_ADVANCED => {
            if version == 3 {
                let pity = payload.get("pity").cloned()
                    .and_then(|value| serde_json::from_value::<dtnext_rules::gacha::GachaPityRecord>(value).ok());
                match pity {
                    Some(pity) => dtnext_rules::gacha::advanced_gacha_v3(
                        &mut prepared, package, gacha, record.ts, pool,
                        payload.get("useTkt").and_then(serde_json::Value::as_i64).unwrap_or_default(),
                        payload.get("itemId").and_then(serde_json::Value::as_str), Some(&strings("charIds")), Some(&pity), 0,
                    ).map(|_| ()),
                    None => Err(dtnext_rules::RuleError::bad_request("v3 寻访日志缺少保底来源记录")),
                }
            } else {
            let apply = if v2 {
                dtnext_rules::advanced_gacha
            } else {
                dtnext_rules::gacha::advanced_gacha_legacy
            };
            apply(
                &mut prepared,
                package,
                gacha,
                record.ts,
                pool,
                payload
                    .get("useTkt")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_default(),
                payload.get("itemId").and_then(serde_json::Value::as_str),
                Some(&strings("charIds")),
            )
            .map(|_| ())
            }
        }
        OP_GACHA_TEN_ADVANCED => {
            if version == 3 {
                let pity = payload.get("pity").cloned()
                    .and_then(|value| serde_json::from_value::<dtnext_rules::gacha::GachaPityRecord>(value).ok());
                match pity {
                    Some(pity) => dtnext_rules::gacha::ten_advanced_gacha_v3(
                        &mut prepared, package, gacha, record.ts, pool,
                        payload.get("useTkt").and_then(serde_json::Value::as_i64).unwrap_or_default(),
                        &gacha_item_pairs(payload.get("itemList").unwrap_or(&serde_json::Value::Null)), Some(&strings("charIds")), Some(&pity), 0,
                    ).map(|_| ()),
                    None => Err(dtnext_rules::RuleError::bad_request("v3 寻访日志缺少保底来源记录")),
                }
            } else {
            let apply = if v2 {
                dtnext_rules::ten_advanced_gacha
            } else {
                dtnext_rules::gacha::ten_advanced_gacha_legacy
            };
            apply(
                &mut prepared,
                package,
                gacha,
                record.ts,
                pool,
                payload
                    .get("useTkt")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_default(),
                &gacha_item_pairs(payload.get("itemList").unwrap_or(&serde_json::Value::Null)),
                Some(&strings("charIds")),
            )
            .map(|_| ())
            }
        }
        OP_GACHA_CHOOSE_POOL_UP => {
            let apply = if v2 {
                dtnext_rules::choose_pool_up
            } else {
                dtnext_rules::gacha::choose_pool_up_legacy
            };
            apply(
                gacha,
                package,
                &mut prepared,
                pool,
                payload
                    .get("chooseChar")
                    .unwrap_or(&serde_json::Value::Null),
            )
            .map(|_| ())
        }
        OP_GACHA_FREE_CHAR => {
            let apply = if version == 3 {
                dtnext_rules::gacha::claim_free_char_v3
            } else if v2 {
                dtnext_rules::claim_free_char
            } else {
                dtnext_rules::gacha::claim_free_char_legacy
            };
            apply(&mut prepared, package, gacha, record.ts, pool).map(|_| ())
        }
        _ => unreachable!(),
    };
    match result {
        Ok(()) => *state = prepared,
        Err(error) => {
            tracing::warn!(seq = record.seq, uid = %record.uid, op = record.op, v2, %error, "replay gacha failed; state unchanged")
        }
    }
}

/// 重放一条 WAL 记录到玩家状态。
///
/// 注意：WAL 是 write-ahead（先记录后执行），极端情况下会记录一条执行失败的操作；
/// 重放时规则错误按"原请求未生效"处理（规则均为先校验后扣减，失败不落状态）。
fn apply_record(
    package: Option<&Arc<Package>>,
    voucher: Option<&dtnext_rules::VoucherTable>,
    formulas: &HashMap<String, ManufactFormula>,
    workshop_formulas: &HashMap<String, WorkshopFormula>,
    workshop_bonus: &HashMap<String, Vec<String>>,
    item_catalog: &dtnext_rules::ItemCatalog,
    char_names: &dtnext_rules::CharNameIndex,
    constants: &BuildingConstants,
    trading: &TradingConstants,
    clue: &ClueConstants,
    furniture: &FurnitureIndex,
    shop: Option<&dtnext_rules::ShopTables>,
    crisis: Option<&dtnext_rules::CrisisTables>,
    gacha: Option<&dtnext_rules::GachaTables>,
    db: &PlayerDb,
    state: &mut PlayerState,
    record: &Record,
) {
    if record.op == persist::OP_APRIL_FOOL_COMMIT {
        if let Some(payload) = record_payload(record) {
            if let Err(error) = april_fool::replay(state, &payload) {
                tracing::error!(seq = record.seq, %error, "replay april receipt failed");
            }
        }
        return;
    }
    if (OP_CRISIS_GET_INFO..=OP_CRISIS_V2_CONFIRM_MISSIONS).contains(&record.op) {
        if let Some(payload) = record_payload(record).filter(|p| p.get("crisisVersion").is_some()) {
            let result = if payload.get("crisisVersion").and_then(serde_json::Value::as_i64) == Some(1) {
                payload.get("receipt").ok_or_else(|| anyhow::anyhow!("missing crisis receipt"))
                    .and_then(|receipt| shop_wal::replay(state, receipt))
            } else { Err(anyhow::anyhow!("unsupported crisis receipt version")) };
            if let Err(error) = result {
                tracing::error!(seq=record.seq, %error, "replay crisis receipt failed; state unchanged");
            }
            return;
        }
    }
    if record.op == persist::OP_GALLERY_COMMIT {
        if let Some(payload) = record_payload(record) {
            if let Err(error) = gallery::replay(state, &payload) {
                tracing::error!(seq = record.seq, %error, "replay gallery receipt failed");
            }
        }
        return;
    }
    if matches!(record.op, OP_SQUAD_FORMATION | OP_CHANGE_SQUAD_NAME | OP_UNLOCK_HIDE_STAGE
        | OP_FINISH_STORY_STAGE | OP_GET_MAINLINE_CACHE | OP_GET_COW_LEVEL_REWARD
        | OP_GET_MAINLINE_RECORD_REWARDS | OP_QUEST_SAVE_REPLAY)
    {
        if let Some(payload) = record_payload(record).filter(|p|
            p.get("questVersion").and_then(serde_json::Value::as_i64) == Some(2))
        {
            let Some(parts) = payload.get("partitions").and_then(serde_json::Value::as_object) else { return; };
            let mut prepared = state.fork();
            for (key, value) in parts {
                if let Err(error) = prepared.set_value(&[key], value.clone()) {
                    tracing::error!(seq = record.seq, op = record.op, %error, "replay quest result failed");
                    return;
                }
            }
            *state = prepared;
            return;
        }
    }
    if record.op == persist::OP_RUNE_ARCHIVE_COMMIT {
        if let Some(payload) = record_payload(record) {
            if let Err(error) = rune::replay(state, &payload) {
                tracing::error!(seq=record.seq, %error, "rune archive replay failed; state unchanged");
            }
        }
        return;
    }
    if (OP_SHOP_BUY_LOW_GOOD..=OP_SHOP_USE_VOUCHER_SKIN).contains(&record.op)
        || matches!(record.op, OP_SHOP_REFRESH_MONTHLY | OP_SHOP_REFRESH_GP | OP_TEMPLATE_SHOP_BUY) {
        if let Some(payload) = record_payload(record).filter(|payload| payload.get("shopVersion").is_some()) {
            if let Err(error) = shop_wal::replay(state, &payload) {
                tracing::error!(seq=record.seq, %error, "shop receipt replay failed; state unchanged");
            }
            return;
        }
    }
    if matches!(record.op,
        OP_CONFIRM_MISSION | OP_CONFIRM_MISSION_LIST | OP_AUTO_CONFIRM_MISSIONS |
        OP_CONFIRM_MISSION_GROUP | OP_CONFIRM_MULTI_GROUP_MISSION_LIST |
        OP_EXCHANGE_MISSION_REWARDS | OP_MEDAL_REWARD | OP_MEDAL_SET_CUSTOM)
    {
        if let Some(payload) = record_payload(record).filter(|payload|
            payload.get("missionMedalVersion").and_then(serde_json::Value::as_i64) == Some(2))
        {
            let mut staged = PlayerWorker::new(state.fork(), package.cloned());
            let package = package.map(Arc::as_ref);
            let text = |key: &str| payload.get(key).and_then(serde_json::Value::as_str).unwrap_or_default();
            let ids = |key: &str| payload.get(key).and_then(serde_json::Value::as_array)
                .map(|values| values.iter().filter_map(serde_json::Value::as_str).map(str::to_string).collect::<Vec<_>>())
                .unwrap_or_default();
            let result = match record.op {
                OP_CONFIRM_MISSION => staged.confirm_mission_response(record.ts, text("missionId"), package),
                OP_CONFIRM_MISSION_LIST => staged.confirm_mission_list_response(record.ts, &ids("missionIds"), package),
                OP_AUTO_CONFIRM_MISSIONS => staged.auto_confirm_missions_response(record.ts, text("type"), package),
                OP_CONFIRM_MISSION_GROUP => staged.confirm_mission_group_response(record.ts, text("missionGroupId"), package),
                OP_CONFIRM_MULTI_GROUP_MISSION_LIST => staged.confirm_multi_group_mission_list_response(
                    record.ts, &ids("missionIds"), &ids("missionGroupIds"), package),
                OP_EXCHANGE_MISSION_REWARDS => staged.exchange_mission_rewards_response(record.ts, text("targetRewardsId"), package),
                OP_MEDAL_REWARD => staged.medal_reward_response(record.ts, text("medalId"), text("group"), package),
                OP_MEDAL_SET_CUSTOM => staged.medal_set_custom_data_response(
                    payload.get("index").and_then(serde_json::Value::as_str),
                    payload.get("data").unwrap_or(&serde_json::Value::Null)),
                _ => unreachable!(),
            };
            match result {
                Ok(_) => *state = staged.player,
                Err(error) => tracing::warn!(seq = record.seq, uid = %record.uid, ?error,
                    "replay mission/medal v2 failed; state unchanged"),
            }
            return;
        }
    }
    if record.op == persist::OP_GACHA_FRESH_ORIGIN {
        let mut prepared = state.fork();
        let valid = record_payload(record).is_some_and(|payload|
            payload.get("version").and_then(serde_json::Value::as_i64) == Some(3)
                && payload.get("source").and_then(serde_json::Value::as_str) == Some("minimal"));
        if valid {
            match dtnext_rules::gacha::initialize_fresh_gacha_pity(&mut prepared) {
                Ok(()) => *state = prepared,
                Err(error) => tracing::warn!(seq = record.seq, %error, "replay fresh gacha origin failed; state unchanged"),
            }
        } else {
            tracing::warn!(seq = record.seq, "invalid fresh gacha origin record; state unchanged");
        }
        return;
    }
    if matches!(record.op,
        OP_RECRUIT_SYNC | OP_RECRUIT_CANCEL | OP_RECRUIT_BUY_SLOT | OP_RECRUIT_NORMAL |
        OP_RECRUIT_BOOST | OP_RECRUIT_FINISH | OP_RECRUIT_REFRESH_TAGS |
        OP_GACHA_ADVANCED | OP_GACHA_TEN_ADVANCED | OP_GACHA_CHOOSE_POOL_UP | OP_GACHA_FREE_CHAR)
    {
        replay_gacha_record(package, gacha, state, record);
        return;
    }
    if matches!(record.op,
        OP_STORY_REVIEW_MARK_ACCE_KNOWN | OP_STORY_REVIEW_READ |
        OP_STORY_REVIEW_UNLOCK_BY_COIN | OP_STORY_REVIEW_REWARD_GROUP |
        OP_STORY_REVIEW_TRAIL_REWARD | OP_FINISH_STORY)
    {
        if let Some(payload) = record_payload(record).filter(|payload|
            payload.get("storyReviewVersion").and_then(serde_json::Value::as_i64) == Some(2))
        {
            let mut prepared = state.fork();
            let package = package.map(|package| package.as_ref());
            let story_id = payload.get("storyId").and_then(serde_json::Value::as_str).unwrap_or_default();
            let group_id = payload.get("groupId").and_then(serde_json::Value::as_str).unwrap_or_default();
            let result = match record.op {
                OP_STORY_REVIEW_MARK_ACCE_KNOWN => dtnext_rules::mark_story_acce_known(&mut prepared).map(|_| ()),
                OP_STORY_REVIEW_READ => dtnext_rules::read_story(&mut prepared, package, record.ts, story_id).map(|_| ()),
                OP_STORY_REVIEW_UNLOCK_BY_COIN => dtnext_rules::unlock_story_by_coin(&mut prepared, package, record.ts, story_id).map(|_| ()),
                OP_STORY_REVIEW_REWARD_GROUP => dtnext_rules::reward_group(&mut prepared, package, record.ts, group_id).map(|_| ()),
                OP_STORY_REVIEW_TRAIL_REWARD => {
                    let ids = payload.get("rewardIdList").and_then(serde_json::Value::as_array)
                        .map(|ids| ids.iter().filter_map(serde_json::Value::as_str).map(str::to_string).collect::<Vec<_>>())
                        .unwrap_or_default();
                    dtnext_rules::trail_reward(&mut prepared, package, record.ts, group_id, &ids).map(|_| ())
                }
                OP_FINISH_STORY => dtnext_rules::finish_story(&mut prepared, package, record.ts, story_id).map(|_| ()),
                _ => unreachable!(),
            };
            match result {
                Ok(()) => *state = prepared,
                Err(error) => tracing::warn!(seq = record.seq, uid = %record.uid, %error, "replay story v2 failed; state unchanged"),
            }
            return;
        }
    }
    match record.op {
        persist::OP_MISSION_PERIOD_REFRESH => {
            if let Some(package) = package {
                if let Err(err) =
                    dtnext_rules::mission::refresh_mission_period(state, package, record.ts)
                {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay mission period refresh failed");
                }
            }
        }
        persist::OP_USER_COMMIT_V2 | persist::OP_RETRO_REFRESH | persist::OP_SOCIAL_COMMIT => {
            let Some(payload) = record_payload(record) else { return; };
            if record.op == persist::OP_SOCIAL_COMMIT && payload.get("version").and_then(serde_json::Value::as_i64)!=Some(1){
                tracing::error!(seq=record.seq,"unsupported social commit version");return;
            }
            if record.op == persist::OP_RETRO_REFRESH
                && payload.get("retroVersion").and_then(serde_json::Value::as_i64) != Some(1)
            {
                tracing::error!(seq = record.seq, "unsupported retro refresh WAL version");
                return;
            }
            let Some(parts) = payload.get("partitions").and_then(serde_json::Value::as_object) else { return; };
            let mut prepared = state.fork();
            for (key, value) in parts {
                if let Err(error) = prepared.set_value(&[key], value.clone()) {
                    tracing::error!(seq = record.seq, op = record.op, %error, "replay partition commit failed");
                    return;
                }
            }
            *state = prepared;
        }
        OP_SYNC_DATA => {
            // pushFlags.status 与 lastOnlineTs 由下面的 refresh_missions 按同一「新会话」
            // 判定重算（与 live 路径同一函数），这里不再单独置位。
            // 凭证区月度轮转已从 syncData 移出（官方 syncData 不推进 LS 编号），
            // 列表/购买端点各自在 live 路径处理，因此重放 syncData 时不再轮转。
            if let Err(err) = dtnext_rules::credit_shop_refresh_daily(state, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay refresh credit shop failed"
                );
            }
            if let Some(package) = package {
                // 与 live 路径同一门控：同一条 syncData 记录在「状态没变」时重放只是空转。
                // 门控记录本身也是幂等的（版本号/时刻/游戏日都取自本次重放），因此崩溃重试
                // 不会漏掉首次点亮：任何真实写入都会让版本号失配、下一次重放必然完整回算。
                match dtnext_rules::refresh_sync(state, package, record.ts) {
                    Ok(refresh) if !refresh.medals.finished_ids.is_empty() => {
                        // 重放发生在物化/首个请求之前，没有稳定的响应边界；只回填状态并记日志，
                        // 不在这里下发 medalFinish（否则崩溃重试会重复弹窗，且可能无人接收）。
                        tracing::info!(
                            seq = record.seq,
                            uid = %record.uid,
                            count = refresh.medals.finished_ids.len(),
                            "replay syncData backfilled medals (no push)"
                        );
                    }
                    Ok(_) => {}
                    Err(err) => tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay refresh missions and medals failed"
                    ),
                }
                if let Err(err) =
                    dtnext_rules::tower_refresh_period(state, Some(package), record.ts)
                {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay refresh tower reward period failed"
                    );
                }
            }
        }
        OP_SHOP_REFRESH_MONTHLY => {
            // 列表端点触发的凭证区月度轮转：重放按同一 dnExt.shop.lsResetMonth 基线与
            // 记录时戳重算，幂等（同月重复重放不改状态）。
            if let Err(err) = dtnext_rules::refresh_monthly_shop(state, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay refresh monthly shop failed"
                );
            }
            // 切片 164：同一记录可携带 LS 期次轮转（payload.ls=true）。
            let ls_rotated = record_payload(record)
                .and_then(|payload| payload.get("ls").and_then(serde_json::Value::as_bool))
                .unwrap_or(false);
            if ls_rotated {
                if let Some(shop) = shop {
                    if let Err(err) = dtnext_rules::refresh_ls_shop(state, shop, record.ts) {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay refresh ls shop failed"
                        );
                    }
                }
            }
        }
        OP_SHOP_REFRESH_GP => {
            // 列表端点触发的 GP 周/月组轮转：重放按同一官方载荷（内容包外置
            // GPGoodList.json）与记录时戳重算，幂等（组 id 未变时不写状态）。
            if let Some(shop) = shop {
                if let Err(err) = dtnext_rules::refresh_gp_shop(state, shop, record.ts) {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay refresh gp shop failed"
                    );
                }
            }
        }
        OP_RLV2_CREATE_GAME => {
            // 建局重放：用记录时间戳作 now（pending 里的确定性随机由此与实时一致），
            // 规则层整段重写 current，幂等。
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let args = dtnext_rules::rlv2::CreateGameArgs {
                theme: payload
                    .get("theme")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                mode: payload
                    .get("mode")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                mode_grade: payload
                    .get("modeGrade")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or_default(),
                predefined_id: payload
                    .get("predefinedId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
                activity_id: payload
                    .get("activityId")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
            };
            if let Err(err) = dtnext_rules::rlv2::create_game(state, package, record.ts, &args) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 createGame failed"
                );
            }
        }
        OP_RLV2_CHOOSE_INITIAL_RELIC => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let select = payload
                .get("select")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::rlv2::choose_initial_relic(state, package, record.ts, select)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 chooseInitialRelic failed"
                );
            }
        }
        OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let select = payload
                .get("select")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::rlv2::choose_initial_recruit_set(state, package, record.ts, select)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 chooseInitialRecruitSet failed"
                );
            }
        }
        OP_RLV2_GIVE_UP_GAME => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2::give_up_game(state, package, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 giveUpGame failed"
                );
            }
        }
        OP_RLV2_FINISH_EVENT => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2::finish_event(state, package, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 finishEvent failed"
                );
            }
        }
        OP_RLV2_CONFIRM_PREDICT => {
            if let Err(err) = dtnext_rules::rlv2::confirm_predict(state) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 confirmPredict failed"
                );
            }
        }
        OP_RLV2_MOVE_AND_BATTLE_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let to = payload
                .get("to")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if let Err(err) =
                dtnext_rules::rlv2::move_and_battle_start(state, package, record.ts, &to)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 moveAndBattleStart failed"
                );
            }
        }
        OP_RLV2_BATTLE_FINISH => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let outcome = dtnext_rules::rlv2::BattleOutcome {
                complete_state: payload
                    .get("completeState")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                kill_cnt: payload
                    .get("killCnt")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                interrupt: payload
                    .get("interrupt")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                give_up: payload
                    .get("giveUp")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            };
            if let Err(err) = dtnext_rules::rlv2::battle_finish(state, package, record.ts, &outcome)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 battleFinish failed"
                );
            }
        }
        OP_RLV2_CHOOSE_BATTLE_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2::choose_battle_reward(
                state,
                package,
                record.ts,
                payload
                    .get("index")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
                payload
                    .get("sub")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0),
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 chooseBattleReward failed"
                );
            }
        }
        OP_RLV2_FINISH_BATTLE_REWARD => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2::finish_battle_reward(state, package, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 finishBattleReward failed"
                );
            }
        }
        OP_RLV2_MOVE_TO => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let to = payload
                .get("to")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if let Err(err) = dtnext_rules::rlv2::move_to(state, package, record.ts, &to) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 moveTo failed"
                );
            }
        }
        OP_RLV2_SELECT_CHOICE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let choice = payload
                .get("choice")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::rlv2::select_choice(state, package, record.ts, choice) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 selectChoice failed"
                );
            }
        }
        OP_RLV2_ACTIVE_RECRUIT_TICKET => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::rlv2::active_recruit_ticket(state, package, record.ts, id)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 activeRecruitTicket failed"
                );
            }
        }
        OP_RLV2_RECRUIT_CHAR => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let ticket_index = payload
                .get("ticketIndex")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let option_id = payload
                .get("optionId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::rlv2::recruit_char(state, ticket_index, option_id) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 recruitChar failed"
                );
            }
        }
        OP_RLV2_CLOSE_RECRUIT_TICKET => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::rlv2::close_recruit_ticket(state, id) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 closeRecruitTicket failed"
                );
            }
        }

        OP_RLV2_DICE_CHOICE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let choice = payload
                .get("choice")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::rlv2::dice_choice(state, package, record.ts, choice) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 diceChoice failed"
                );
            }
        }
        OP_RLV2_GAME_SETTLE => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2_settle::game_settle(state, package, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 gameSettle failed"
                );
            }
        }
        OP_RLV2_SHOP_ACTION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let strings = |key: &str| {
                payload
                    .get(key)
                    .and_then(serde_json::Value::as_array)
                    .map(|values| {
                        values
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            };
            let buy = strings("buy");
            let recycle = strings("recycle");
            let leave = payload
                .get("leave")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if let Err(err) =
                dtnext_rules::rlv2::shop_action(state, package, record.ts, &buy, &recycle, leave)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 shopAction failed"
                );
            }
        }
        OP_RLV2_REFRESH_SHOP => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2::refresh_shop(state, package, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 refreshShop failed"
                );
            }
        }
        OP_RLV2_BANK_PUT => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2::bank_put(state, package, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 bankPut failed"
                );
            }
        }
        OP_RLV2_BANK_WITHDRAW => {
            let Some(package) = package else {
                return;
            };
            let count = record_payload(record)
                .and_then(|payload| payload.get("count").and_then(serde_json::Value::as_i64));
            if let Err(err) = dtnext_rules::rlv2::bank_withdraw(state, package, count) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 bankWithdraw failed"
                );
            }
        }
        OP_RLV2_CONFIRM_TRADER_RETURN => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2::confirm_trader_return(state, package, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 confirmTraderReturn failed"
                );
            }
        }
        OP_RLV2_SHOP_BATTLE_START => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::rlv2::shop_battle_start(state, package, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 shopBattleStart failed"
                );
            }
        }
        OP_RLV2_READ_ENDING_CHANGE => {
            if let Err(err) = dtnext_rules::rlv2::read_ending_change(state) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 readEndingChange failed"
                );
            }
        }
        OP_RLV2_SET_PINNED => {
            let Some(package) = package else {
                return;
            };
            let id = record_payload(record).and_then(|payload| {
                payload
                    .get("id")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            });
            if let Err(err) = dtnext_rules::rlv2::set_pinned(state, package, id.as_deref()) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 setPinned failed"
                );
            }
        }
        OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL => {
            let select = record_payload(record)
                .and_then(|payload| {
                    payload
                        .get("select")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::rlv2::choose_initial_explore_tool(state, record.ts, &select)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 chooseInitialExploreTool failed"
                );
            }
        }
        OP_RLV2_CONFIRM_ZONE_REWARD => {
            let item_type = record_payload(record)
                .and_then(|payload| {
                    payload
                        .get("itemType")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::rlv2::confirm_zone_reward(state, &item_type) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 confirmZoneReward failed"
                );
            }
        }
        OP_RLV2_REROLL_NODE => {
            let Some(package) = package else {
                return;
            };
            let node_index = record_payload(record)
                .and_then(|payload| {
                    payload
                        .get("nodeIndex")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                })
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::rlv2::reroll_node(state, package, record.ts, &node_index)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rlv2 rerollNode failed"
                );
            }
        }
        OP_SHOP_BUY_LOW_GOOD
        | OP_SHOP_BUY_HIGH_GOOD
        | OP_SHOP_BUY_CLASSIC_GOOD
        | OP_SHOP_BUY_EXTRA_GOOD
        | OP_SHOP_BUY_LMTGS_GOOD
        | OP_SHOP_BUY_EPGS_GOOD
        | OP_SHOP_BUY_REP_GOOD
        | OP_SHOP_BUY_SOCIAL_GOOD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(shop) = shop else {
                return;
            };
            let kind = payload
                .get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let Some(kind) = dtnext_rules::ShopListKind::from_wire(kind) else {
                return;
            };
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let count = payload
                .get("count")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            if let Err(err) = dtnext_rules::shop_buy::legacy::buy_store_good(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                gacha,
                kind,
                good_id,
                count,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop buy good failed; skipping"
                );
            }
        }
        OP_SHOP_BUY_CASH_GOOD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(shop) = shop else {
                return;
            };
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            // 已落 WAL 的现金购买说明当时放行过，重放按放行走（否则重启后与客户端不一致）。
            if let Err(err) = dtnext_rules::shop_buy::legacy::buy_cash_good(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                good_id,
                true,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop buyCashGood failed; skipping"
                );
            }
        }
        OP_SHOP_BUY_FURNI_GOOD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(shop) = shop else {
                return;
            };
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let buy_count = payload
                .get("buyCount")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let cost_type = payload.get("costType").and_then(serde_json::Value::as_str);
            if let Err(err) = dtnext_rules::shop_buy::legacy::buy_furni_good(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                good_id,
                buy_count,
                cost_type,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop buyFurniGood failed; skipping"
                );
            }
        }
        OP_SHOP_BUY_FURNI_GROUP => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(shop) = shop else {
                return;
            };
            let goods = payload
                .get("goods")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Err(err) = dtnext_rules::shop_buy::legacy::buy_furni_group(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                &goods,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop buyFurniGroup failed; skipping"
                );
            }
        }
        OP_SHOP_BUY_SKIN_GOOD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(shop) = shop else {
                return;
            };
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::shop_buy::legacy::buy_skin_good(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                good_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop buySkinGood failed; skipping"
                );
            }
        }
        OP_SHOP_BUY_GP_GOOD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(shop) = shop else {
                return;
            };
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            // 同 buyCashGood：记录存在即代表当时放行。
            if let Err(err) = dtnext_rules::shop_buy::legacy::buy_gp_good(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                good_id,
                true,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop buyGPGood failed; skipping"
                );
            }
        }
        OP_SHOP_BUY_GP_GOOD_WITH_TICKET => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(shop) = shop else {
                return;
            };
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let ticket_id = payload
                .get("ticketId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::shop_buy::legacy::buy_gp_good_with_ticket(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                good_id,
                ticket_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop buyGPGoodWithTicket failed; skipping"
                );
            }
        }
        OP_SHOP_BUY_GACHA_SKIN_GOOD => {
            // 无盲盒数据，恒拒绝，不写 WAL；防御性忽略历史记录。
        }
        OP_SHOP_DECOMPOSE_POTENTIAL | OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let classic = record.op == OP_SHOP_DECOMPOSE_CLASSIC_POTENTIAL;
            let ids: Vec<String> = payload
                .get("charInstIds")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::shop_buy::legacy::decompose_potential_item(
                state,
                package.as_ref(),
                record.ts,
                classic,
                &ids,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop decomposePotentialItem failed; skipping"
                );
            }
        }
        OP_SHOP_USE_VOUCHER_SKIN => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(shop) = shop else {
                return;
            };
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let skin_id = payload.get("skinId").and_then(serde_json::Value::as_str);
            let item_id = payload.get("itemId").and_then(serde_json::Value::as_str);
            if let Err(err) = dtnext_rules::shop_buy::legacy::use_voucher_skin(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                good_id,
                skin_id,
                item_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay shop useVoucherSkin failed; skipping"
                );
            }
        }

        OP_CRISIS_GET_INFO => {
            if let Some(tables) = crisis {
                let _ = dtnext_rules::v1_get_info(state, tables, record.ts);
            }
        }
        OP_CRISIS_BATTLE_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(tables) = crisis else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let rune: Vec<String> = payload
                .get("rune")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let used_assist = payload
                .get("usedAssist")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let _ = dtnext_rules::v1_battle_start(
                state,
                tables,
                record.ts,
                stage_id,
                &rune,
                used_assist,
            );
        }
        OP_CRISIS_BATTLE_FINISH => {
            if let Some(tables) = crisis {
                let season_id = tables.v1_season_id();
                let before = crisis_assist_count(state, "CrisisUseAssist", &season_id);
                let _ = dtnext_rules::v1_battle_finish(state, tables, record.ts);
                if let Err(err) = settle_crisis_assist_event(
                    state,
                    package.map(|p| p.as_ref()),
                    record.ts,
                    "CrisisUseAssist",
                    &season_id,
                    before,
                ) {
                    tracing::warn!(error = %err, "replay crisis assist medals failed");
                }
            }
        }
        OP_CRISIS_CHALLENGE_REWARD_TASK
        | OP_CRISIS_CHALLENGE_REWARD_POINT
        | OP_CRISIS_CHALLENGE_REWARD_ALL => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(tables) = crisis else {
                return;
            };
            let season_id = payload
                .get("seasonId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let task_id = payload
                .get("taskId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let point_id = payload
                .get("pointId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let result = match record.op {
                OP_CRISIS_CHALLENGE_REWARD_ALL => {
                    dtnext_rules::v1_challenge_reward_all(state, tables, record.ts, season_id)
                }
                OP_CRISIS_CHALLENGE_REWARD_POINT => dtnext_rules::v1_challenge_reward_point(
                    state, tables, record.ts, season_id, point_id,
                ),
                _ => dtnext_rules::v1_challenge_reward_task(
                    state, tables, record.ts, season_id, task_id,
                ),
            };
            if let Err(err) = result {
                tracing::warn!(error = %err, "replay crisis challenge reward failed");
            }
        }
        OP_CRISIS_BUY_GOODS | OP_CRISIS_V2_BUY_GOOD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let count = payload
                .get("count")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let result = if record.op == OP_CRISIS_BUY_GOODS {
                dtnext_rules::v1_buy_goods(state, good_id, count)
            } else {
                dtnext_rules::v2_buy_good(state, good_id, count)
            };
            if let Err(err) = result {
                tracing::warn!(error = %err, "replay crisis buy failed");
            }
        }
        OP_CRISIS_UNLOCK_MAP_RANK => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let map_id = payload
                .get("mapId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::v1_unlock_map_rank(state, map_id) {
                tracing::warn!(error = %err, "replay crisis unlockMapRank failed");
            }
        }
        OP_CRISIS_UNLOCK_RUNE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(tables) = crisis else {
                return;
            };
            let season_id = payload
                .get("seasonId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let rune_id = payload
                .get("runeId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::v1_unlock_rune(state, tables, season_id, rune_id) {
                tracing::warn!(error = %err, "replay crisis unlockRune failed");
            }
        }
        OP_CRISIS_V2_GET_INFO => {
            if let Some(tables) = crisis {
                let _ = dtnext_rules::v2_get_info(state, tables, record.ts);
            }
        }
        OP_CRISIS_V2_BATTLE_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(tables) = crisis else {
                return;
            };
            let map_id = payload
                .get("mapId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let rune_slots: Vec<String> = payload
                .get("runeSlots")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let used_assist = payload
                .get("usedAssist")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if let Err(err) = dtnext_rules::v2_battle_start(
                state,
                tables,
                record.ts,
                map_id,
                &rune_slots,
                used_assist,
            ) {
                tracing::warn!(error = %err, "replay crisisV2 battleStart failed");
            }
        }
        OP_CRISIS_V2_BATTLE_FINISH => {
            if let Some(tables) = crisis {
                let season_id = tables.v2_season_id();
                let before = crisis_assist_count(state, "CrisisV2UseAssist", &season_id);
                // 新 WAL payload 带 cleared（live 的战报判定）；旧记录缺该字段 → None →
                // 规则层按旧行为计分（兼容，见 crisis.rs v2_battle_finish_replay）。
                let cleared = record_payload(record).and_then(|payload| {
                    payload.get("cleared").and_then(serde_json::Value::as_bool)
                });
                if let Err(err) =
                    dtnext_rules::v2_battle_finish_replay(state, tables, record.ts, cleared)
                {
                    tracing::warn!(error = %err, "replay crisisV2 battleFinish failed");
                }
                if let Err(err) = settle_crisis_assist_event(
                    state,
                    package.map(|p| p.as_ref()),
                    record.ts,
                    "CrisisV2UseAssist",
                    &season_id,
                    before,
                ) {
                    tracing::warn!(error = %err, "replay crisisV2 assist medals failed");
                }
            }
        }
        OP_CRISIS_V2_CONFIRM_MISSIONS => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(tables) = crisis else {
                return;
            };
            let map_id = payload.get("mapId").and_then(serde_json::Value::as_str);
            let missions = payload
                .get("missions")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Err(err) = dtnext_rules::crisis::v2_confirm_missions_legacy(
                state,
                package.map(|value| &**value),
                tables,
                record.ts,
                map_id,
                &missions,
            ) {
                tracing::warn!(error = %err, "replay crisisV2 confirmMissions failed");
            }
        }
        OP_CRISIS_GET_GOOD_LIST
        | OP_CRISIS_GET_ALL_ITEMS
        | OP_CRISIS_V2_GET_SNAPSHOT
        | OP_CRISIS_V2_GET_GOOD_LIST => {}
        OP_RECAL_RUNE_BATTLE_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let season_id = payload
                .get("seasonId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let runes: Vec<String> = payload
                .get("runes")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::recal_rune_battle_start_replay(
                state, record.ts, season_id, stage_id, &runes,
            ) {
                tracing::warn!(error = %err, "replay recalRune battleStart failed");
            }
        }
        OP_RECAL_RUNE_BATTLE_FINISH => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let season_id = payload
                .get("seasonId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let state_value = payload
                .get("state")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let score = payload
                .get("score")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let hp = payload
                .get("hp")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let runes: Vec<String> = payload
                .get("runes")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::recal_rune_battle_finish_replay(
                state,
                record.ts,
                season_id,
                stage_id,
                state_value == 1,
                score,
                &runes,
                hp,
            ) {
                tracing::warn!(error = %err, "replay recalRune battleFinish failed");
            }
        }
        OP_RECAL_RUNE_SEASON_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let season_id = payload
                .get("seasonId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let senior = payload
                .get("senior")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let items: Vec<dtnext_rules::RewardBundle> = payload
                .get("items")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|entry| {
                            let id = entry.get("id").and_then(serde_json::Value::as_str)?;
                            let count = entry
                                .get("count")
                                .and_then(serde_json::Value::as_i64)
                                .unwrap_or(0);
                            let ty = entry
                                .get("type")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("ITEM");
                            Some(dtnext_rules::RewardBundle::new(id, count, ty))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::recal_rune_gain_season_reward_replay(
                state, record.ts, season_id, senior, &items,
            ) {
                tracing::warn!(error = %err, "replay recalRune gainSeasonReward failed");
            }
        }
        OP_TEMPLATE_SHOP_GET => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let shop_id = payload
                .get("shopId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let coin = payload
                .get("coin")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            if let Err(err) =
                dtnext_rules::TemplateShopTables::get_good_list_replay(state, shop_id, coin)
            {
                tracing::warn!(error = %err, "replay templateShop top-up failed");
            }
        }
        OP_TEMPLATE_SHOP_BUY => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let shop_id = payload
                .get("shopId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let count = payload
                .get("count")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let price = payload
                .get("price")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let progress: Option<(String, i64, i64)> = payload
                .get("progress")
                .and_then(serde_json::Value::as_array)
                .and_then(|list| {
                    let id = list.first()?.as_str()?.to_string();
                    let order = list.get(1)?.as_i64()?;
                    let extra = list.get(2)?.as_i64()?;
                    Some((id, order, extra))
                });
            let items: Vec<dtnext_rules::RewardBundle> = payload
                .get("items")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|entry| {
                            let id = entry.get("id").and_then(serde_json::Value::as_str)?;
                            let count = entry
                                .get("count")
                                .and_then(serde_json::Value::as_i64)
                                .unwrap_or(0);
                            let ty = entry
                                .get("type")
                                .and_then(serde_json::Value::as_str)
                                .unwrap_or("MATERIAL");
                            Some(dtnext_rules::RewardBundle::new(id, count, ty))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let progress_ref = progress
                .as_ref()
                .map(|(id, order, extra)| (id.as_str(), *order, *extra));
            if let Err(err) = dtnext_rules::TemplateShopTables::buy_good_replay(
                state,
                package.map(|value| &**value),
                record.ts,
                shop_id,
                good_id,
                count,
                price,
                progress_ref,
                &items,
            ) {
                tracing::warn!(error = %err, "replay templateShop buyGood failed");
            }
        }
        OP_PAY_CONFIRM => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let order_id = payload
                .get("orderId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let good_id = payload
                .get("goodId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let store_id = payload
                .get("storeId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let amount = payload
                .get("amount")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let product_name = payload
                .get("productName")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let Some(shop) = shop else {
                return;
            };
            let mut orders = match db.aux_get(PAY_ORDERS_KEY) {
                Ok(Some(bytes)) => {
                    match serde_json::from_slice::<Vec<dtnext_rules::PayOrder>>(&bytes) {
                        Ok(orders) => orders,
                        Err(err) => {
                            tracing::warn!(error = %err, "replay pay orders decode failed");
                            return;
                        }
                    }
                }
                Ok(None) => Vec::new(),
                Err(err) => {
                    tracing::warn!(error = %err, "replay pay orders load failed");
                    return;
                }
            };
            match dtnext_rules::pay_replay_confirm(
                state,
                package.map(|value| &**value),
                record.ts,
                shop,
                &mut orders,
                order_id,
                good_id,
                store_id,
                amount,
                product_name,
            ) {
                Ok(outcome) => {
                    if outcome.result == 0 {
                        match serde_json::to_vec(&orders) {
                            Ok(bytes) => {
                                if let Err(err) = db.aux_set_durable(PAY_ORDERS_KEY, &bytes) {
                                    tracing::warn!(error = %err, "replay pay orders save failed");
                                }
                            }
                            Err(err) => {
                                tracing::warn!(error = %err, "replay pay orders encode failed");
                            }
                        }
                    } else {
                        tracing::warn!(
                            seq = record.seq,
                            order_id,
                            good_id,
                            "replay pay confirm delivery rejected"
                        );
                    }
                }
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    order_id,
                    error = %err,
                    "replay pay confirm failed"
                ),
            }
        }
        OP_TRAINING_GROUND_BATTLE_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let battle_id = payload
                .get("battleId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::training_ground_battle_start_replay(
                state, record.ts, stage_id, battle_id,
                payload.get("loginTime").and_then(serde_json::Value::as_i64),
            ) {
                tracing::warn!(error = %err, "replay trainingGround battleStart failed");
            }
        }
        OP_TRAINING_GROUND_BATTLE_FINISH => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let first = payload
                .get("first")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let items: Vec<dtnext_rules::RewardBundle> = payload
                .get("items")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|item| {
                            Some(dtnext_rules::RewardBundle::new(
                                item.get("id")?.as_str()?,
                                item.get("count")?.as_i64()?,
                                item.get("type")?.as_str()?,
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::training_ground_battle_finish_replay(
                state, record.ts, stage_id, first, &items,
            ) {
                tracing::warn!(error = %err, "replay trainingGround battleFinish failed");
            }
        }
        OP_CAMPAIGN_V2_BATTLE_START
        | OP_QUEST_BATTLE_START
        | OP_FOOTBALL_BATTLE_START
        | OP_RUNE_BATTLE_START
        | OP_CHAR_BUILD_ADDON_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let battle_id = payload
                .get("battleId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let is_practice = payload
                .get("isPractice")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let ap_charged = payload
                .get("apCharged")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let ap_fail_return = payload
                .get("apFailReturn")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let practice_cost = payload
                .get("practiceCost")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let login_time = payload
                .get("loginTime")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let squad = payload
                .get("squad")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let assist_friend = payload
                .get("assistFriend")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            let is_replay = payload
                .get("isReplay")
                .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                .unwrap_or(false);
            let package = package.map(|value| &**value);
            if payload.get("campaignKind").and_then(serde_json::Value::as_i64).is_some() {
                if let Some(package) = package {
                    if let Err(err) = dtnext_rules::campaign::refresh(state, package, record.ts) {
                        tracing::warn!(error = %err, "replay campaign refresh failed");
                    }
                }
            }
            if let Err(err) = dtnext_rules::standard_battle_start_replay(
                state,
                package,
                record.ts,
                stage_id,
                battle_id,
                is_practice,
                ap_charged,
                ap_fail_return,
                practice_cost,
                login_time,
                &squad,
                assist_friend.as_deref(),
                is_replay,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay campaignV2 battleStart failed; skipping"
                );
            } else if let Some(provider) = payload.get("providerUid")
                .and_then(serde_json::Value::as_str).filter(|value| !value.is_empty())
            {
                if let Err(err) = dtnext_rules::ext::ext_set(
                    state, &["battle", "pendingBattle", "providerUid"], serde_json::json!(provider),
                ) {
                    tracing::warn!(error = %err, "replay assist provider failed");
                }
                if let Some(is_friend) = payload.get("providerIsFriend").and_then(serde_json::Value::as_bool) {
                    if let Err(err) = dtnext_rules::ext::ext_set(
                        state, &["battle", "pendingBattle", "providerIsFriend"], serde_json::json!(is_friend),
                    ) {
                        tracing::warn!(error = %err, "replay assist provider relation failed");
                    }
                }
            }
            if let Some(tags) = payload.get("sixStarTags").filter(|value| value.is_array()) {
                if let Err(err) = dtnext_rules::ext::ext_set(
                    state, &["battle", "pendingBattle", "sixStarTags"], tags.clone(),
                ) {
                    tracing::warn!(error = %err, "replay six star tags failed");
                }
            }
            if record.op == OP_QUEST_BATTLE_START {
                if let Err(err) = dtnext_rules::ext::ext_set(
                    state, &["battle", "pendingBattle", "entry"], serde_json::json!("quest"),
                ) {
                    tracing::warn!(error = %err, "replay quest entry failed");
                }
            }
            if let Some(kind) = payload.get("campaignKind").and_then(serde_json::Value::as_i64) {
                if let Err(err) = dtnext_rules::ext::ext_set(
                    state, &["battle", "pendingBattle", "campaignKind"], serde_json::json!(kind),
                ) {
                    tracing::warn!(error = %err, "replay campaign kind failed");
                }
            }
        }
        OP_CAMPAIGN_V2_BATTLE_FINISH
        | OP_QUEST_BATTLE_FINISH
        | OP_RUNE_BATTLE_FINISH
        | OP_CHAR_BUILD_ADDON_FINISH => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let complete_state = payload
                .get("completeState")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let is_practice = payload
                .get("isPractice")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let campaign = payload
                .get("campaign")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let ap_fail_return = payload
                .get("apFailReturn")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let exp_gain = payload
                .get("expGain")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let gold_gain = payload
                .get("goldGain")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let first_clear = payload
                .get("firstClear")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let state_after = payload
                .get("stateAfter")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let complete_times_delta = payload
                .get("completeTimesDelta")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let no_cost_cnt = payload.get("noCostCnt").and_then(serde_json::Value::as_i64);
            let favor_gain = payload
                .get("favorGain")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let kills = payload
                .get("kills")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let squad = payload
                .get("squad")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let enemies: Vec<String> = payload
                .get("enemies")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let write_dex = payload
                .get("writeDex")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let first_rewards = payload_reward_list(payload.get("firstRewards"));
            let drop_rewards = payload_reward_list(payload.get("dropRewards"));
            let unusual_rewards = payload_reward_list(payload.get("unusualRewards"));
            let additional_rewards = payload_reward_list(payload.get("additionalRewards"));
            let furniture_rewards = payload_reward_list(payload.get("furnitureRewards"));
            let addon = payload.get("addon").and_then(|value| {
                let char_id = value.get("charId").and_then(serde_json::Value::as_str)?;
                let stage_id = value.get("stageId").and_then(serde_json::Value::as_str)?;
                let entry = value
                    .get("value")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                Some(dtnext_rules::ParadoxAddon {
                    char_id: char_id.to_string(),
                    stage_id: stage_id.to_string(),
                    value: entry,
                })
            });
            let package = package.map(|value| &**value);
            if let Err(err) = dtnext_rules::standard_battle_finish_replay(
                state,
                package,
                record.ts,
                &dtnext_rules::StandardBattleFinishReplay {
                    stage_id,
                    complete_state,
                    is_practice,
                    campaign,
                    campaign_kind: payload.get("campaignKind").and_then(serde_json::Value::as_i64),
                    ap_fail_return,
                    exp_gain,
                    gold_gain,
                    first_clear,
                    state_after,
                    complete_times_delta,
                    no_cost_cnt,
                    first_rewards: &first_rewards,
                    drop_rewards: &drop_rewards,
                    unusual_rewards: &unusual_rewards,
                    additional_rewards: &additional_rewards,
                    furniture_rewards: &furniture_rewards,
                    favor_gain,
                    squad: &squad,
                    kills,
                    enemies: &enemies,
                    write_dex,
                    assist_friend: payload
                        .get("assistFriend")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    is_replay: payload
                        .get("isReplay")
                        .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                        .unwrap_or(false),
                    auto_replay_cancelled: payload
                        .get("autoReplayCancelled")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    addon: addon.as_ref(),
                },
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay campaignV2 battleFinish failed; skipping"
                );
            } else if let Some(patch) = payload.get("socialPatch").and_then(serde_json::Value::as_object) {
                // 新 finish 的社交事实与战斗同一条 WAL；旧记录缺字段时完全沿用旧语义。
                let paths: [(&str, &[&str]); 3] = [
                    ("credit", &["dnExt", "socialCredit"]),
                    ("outbox", &["dnExt", "socialOutbox"]),
                    ("yesterdayReward", &["social", "yesterdayReward"]),
                ];
                let mut prepared = state.fork();
                for (key, path) in paths {
                    if let Some(value) = patch.get(key) {
                        if let Err(error) = prepared.set_value(path, value.clone()) {
                            tracing::error!(seq = record.seq, %error, "replay battle social patch failed");
                            return;
                        }
                    }
                }
                *state = prepared;
            }
        }
        OP_MEDAL_BATTLE_ACHIEVE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let medal_ids: Vec<String> = payload
                .get("medalIds")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let counters: Vec<(String, i64)> = payload
                .get("counters")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|row| {
                            let row = row.as_array()?;
                            let key = row.first()?.as_str()?.to_string();
                            let delta = row.get(1)?.as_i64()?;
                            Some((key, delta))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let vals: Vec<(String, i64, i64)> = payload
                .get("vals")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|row| {
                            let row = row.as_array()?;
                            Some((
                                row.first()?.as_str()?.to_string(),
                                row.get(1)?.as_i64()?,
                                row.get(2)?.as_i64()?,
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Some(pkg) = package.map(|value| &**value) {
                dtnext_rules::medal_progress::prepare_battle_medal_replay(state, pkg);
            }
            dtnext_rules::apply_battle_counters(state, &counters);
            // 先补 fts 再补 val：累计型的 val 一旦先落地（progress>=target），entry_done
            // 就会把勋章判成已达成的达成态，导致 fts 不再被补写。
            match dtnext_rules::apply_battle_medals(state, &medal_ids, record.ts) {
                Ok(applied) if !applied.is_empty() => {
                    // 同 syncData 重放：补状态但不推，推送时机只在 live 结算/同步响应里。
                    tracing::info!(
                        seq = record.seq,
                        uid = %record.uid,
                        count = applied.len(),
                        "replay battle medals backfilled (no push)"
                    );
                }
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay battle medals failed; skipping"
                ),
            }
            if let Err(err) = dtnext_rules::apply_battle_medal_vals(state, &vals) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay battle medal vals failed; skipping"
                );
            }
        }
        OP_EQUIP_MISSION_PROGRESS => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let advances: Vec<dtnext_rules::EquipMissionAdvance> = payload
                .get("missions")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|row| {
                            let row = row.as_array()?;
                            Some(dtnext_rules::EquipMissionAdvance {
                                mission_id: row.first()?.as_str()?.to_string(),
                                value: row.get(1)?.as_i64()?,
                                target: row.get(2)?.as_i64()?,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::apply_equip_mission_progress(state, &advances) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay equip mission progress failed; skipping"
                );
            }
        }
        OP_QUEST_SAVE_REPLAY => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let replay = payload
                .get("battleReplay")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::quest_save_battle_replay_replay(state, stage_id, replay)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay quest saveBattleReplay failed; skipping"
                );
            }
        }
        OP_VEC_BREAK_CHANGE_BUFF => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let activity_id = payload
                .get("activityId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string();
            let buff_list: Vec<String> = payload
                .get("buffList")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::vec_break_change_buff_replay(state, &activity_id, &buff_list)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak changeBuffList failed");
            }
        }
        OP_VEC_BREAK_SET_DEFEND => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let activity_id = payload
                .get("activityId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let squad_slots = payload
                .get("squadSlots")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Err(err) = dtnext_rules::vec_break_set_defend_replay(
                state,
                activity_id,
                stage_id,
                &squad_slots,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak setDefend failed");
            }
        }
        OP_VEC_BREAK_DEFEND_START | OP_VEC_BREAK_OFFENSE_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let battle_id = payload
                .get("battleId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let is_practice = payload
                .get("isPractice")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let ap_charged = payload
                .get("apCharged")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let ap_fail_return = payload
                .get("apFailReturn")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let practice_cost = payload
                .get("practiceCost")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let login_time = payload
                .get("loginTime")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let squad = payload
                .get("squad")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let activity_id = payload
                .get("activityId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let assist_friend = payload
                .get("assistFriend")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            let is_replay = payload
                .get("isReplay")
                .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                .unwrap_or(false);
            // 进攻开战把勋章快照写进 payload；旧 WAL（字段缺失）重放时跳过勋章记录。
            let buff_snapshot: Option<Vec<String>> = if record.op == OP_VEC_BREAK_OFFENSE_START {
                payload
                    .get("buffSnapshot")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
            } else {
                None
            };
            let package = package.map(|value| &**value);
            if let Err(err) = dtnext_rules::standard_battle_start_replay(
                state,
                package,
                record.ts,
                stage_id,
                battle_id,
                is_practice,
                ap_charged,
                ap_fail_return,
                practice_cost,
                login_time,
                &squad,
                assist_friend.as_deref(),
                is_replay,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak battleStart failed; skipping");
                return;
            }
            let kind = if record.op == OP_VEC_BREAK_DEFEND_START {
                "defend"
            } else {
                "offense"
            };
            let marker_squad = if kind == "defend" { Some(&squad) } else { None };
            if let Err(err) = dtnext_rules::vec_break_start_marker_replay(
                state,
                activity_id,
                kind,
                stage_id,
                marker_squad,
                buff_snapshot.as_deref(),
                record.ts,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak marker failed");
            }
        }
        OP_VEC_BREAK_DEFEND_FINISH => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let activity_id = payload
                .get("activityId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let first_clear = payload
                .get("firstClear")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let defend_squad = payload
                .get("defendSquad")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let gain = payload
                .get("gain")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let time_limited = payload
                .get("timeLimited")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let ms_after = payload
                .get("msAfter")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            if let Err(err) = dtnext_rules::vec_break_defend_finish_replay(
                state,
                activity_id,
                stage_id,
                first_clear,
                &defend_squad,
                gain,
                time_limited,
                ms_after,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak defendBattleFinish failed");
            }
        }
        OP_VEC_BREAK_OFFENSE_FINISH => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let applied = payload
                .get("applied")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if applied {
                let stage_id = payload
                    .get("stageId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default();
                let complete_state = payload
                    .get("completeState")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let is_practice = payload
                    .get("isPractice")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let campaign = payload
                    .get("campaign")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let ap_fail_return = payload
                    .get("apFailReturn")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let exp_gain = payload
                    .get("expGain")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let gold_gain = payload
                    .get("goldGain")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let first_clear = payload
                    .get("firstClear")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let state_after = payload
                    .get("stateAfter")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let complete_times_delta = payload
                    .get("completeTimesDelta")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let no_cost_cnt = payload.get("noCostCnt").and_then(serde_json::Value::as_i64);
                let first_rewards = payload_reward_list(payload.get("firstRewards"));
                let drop_rewards = payload_reward_list(payload.get("dropRewards"));
                let unusual_rewards = payload_reward_list(payload.get("unusualRewards"));
                let additional_rewards = payload_reward_list(payload.get("additionalRewards"));
                let furniture_rewards = payload_reward_list(payload.get("furnitureRewards"));
                let favor_gain = payload
                    .get("favorGain")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let squad = payload
                    .get("squad")
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                let kills = payload
                    .get("kills")
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0);
                let enemies: Vec<String> = payload
                    .get("enemies")
                    .and_then(serde_json::Value::as_array)
                    .map(|list| {
                        list.iter()
                            .filter_map(serde_json::Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let write_dex = payload
                    .get("writeDex")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false);
                let replay = dtnext_rules::StandardBattleFinishReplay {
                    stage_id,
                    complete_state,
                    is_practice,
                    campaign,
                    campaign_kind: payload.get("campaignKind").and_then(serde_json::Value::as_i64),
                    ap_fail_return,
                    exp_gain,
                    gold_gain,
                    first_clear,
                    state_after,
                    complete_times_delta,
                    no_cost_cnt,
                    first_rewards: &first_rewards,
                    drop_rewards: &drop_rewards,
                    unusual_rewards: &unusual_rewards,
                    additional_rewards: &additional_rewards,
                    furniture_rewards: &furniture_rewards,
                    favor_gain,
                    squad: &squad,
                    kills,
                    enemies: &enemies,
                    write_dex,
                    assist_friend: payload
                        .get("assistFriend")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    is_replay: payload
                        .get("isReplay")
                        .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                        .unwrap_or(false),
                    auto_replay_cancelled: payload
                        .get("autoReplayCancelled")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(false),
                    addon: None,
                };
                if let Err(err) = dtnext_rules::standard_battle_finish_replay(
                    state,
                    package.map(|value| &**value),
                    record.ts,
                    &replay,
                ) {
                    tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak battleFinish failed; skipping");
                    return;
                }
            }
            let activity_id = payload
                .get("activityId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let first_clear = payload
                .get("firstClear")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            // 首通勋章快照（旧 WAL 无该字段 = 不回填，宁可少判定也不写错快照）。
            let buff_snapshot: Option<Vec<String>> = payload
                .get("buffSnapshot")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                });
            let gain = payload
                .get("vecBreakGain")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let ms_after = payload
                .get("vecBreakMsAfter")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let best_show_ts = payload
                .get("bestShowTs")
                .and_then(serde_json::Value::as_i64);
            if let Err(err) = dtnext_rules::vec_break_offense_milestone_replay(
                state,
                activity_id,
                stage_id,
                first_clear,
                buff_snapshot.as_deref(),
                gain,
                ms_after,
                best_show_ts,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay vecBreak milestone failed");
            }
        }
        OP_USE_ITEM => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay useItem payload is not json; skipping"
                    );
                    return;
                }
            };
            let item_id = payload
                .get("itemId")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string();
            let inst_id = payload
                .get("instId")
                .and_then(|value| value.as_str())
                .map(str::to_string);
            let count = payload
                .get("count")
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            let Some(package) = package else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay useItem skipped: content package not loaded"
                );
                return;
            };
            let request = dtnext_rules::item::legacy::UseItemRequest {
                item_id,
                inst_id,
                count,
            };
            match dtnext_rules::item::legacy::use_item(package, state, record.ts, &request) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay useItem failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_BUILDING_SYNC => {
            // tick 只依赖 (状态, ts)，重放幂等；副手报告的信赖日变化与实时路径同序取快照。
            let favor_before = assist_report_favor_snapshot(state);
            if let Err(err) = building::tick(
                state,
                formulas,
                constants,
                trading,
                clue,
                package.map(|value| &**value),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay building/sync tick failed; skipping"
                );
            }
            let favor_after = assist_report_favor_snapshot(state);
            assist_report_record_favor(state, record.ts, &favor_before, &favor_after);
        }
        OP_SETTLE_MANUFACTURE => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay settleManufacture payload is not json; skipping"
                    );
                    return;
                }
            };
            let room_slot_ids: Vec<String> = payload
                .get("roomSlotIdList")
                .and_then(|value| value.as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let supplement = payload
                .get("supplement")
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            let input_capacity = package
                .as_deref()
                .map(|pkg| dtnext_rules::manufact_input_capacity(pkg.as_ref()))
                .unwrap_or(dtnext_rules::MANUFACT_INPUT_CAPACITY);
            match dtnext_rules::settle_manufacture(
                state,
                formulas,
                &room_slot_ids,
                supplement,
                input_capacity,
                record.ts,
            ) {
                Ok(outcome) => {
                    if let Some(pkg) = package.map(|value| &**value) {
                        if let Err(err) = dtnext_rules::mission_on_manufacture_settle(
                            state,
                            pkg,
                            &outcome.gained,
                            outcome.produced_total,
                        ) {
                            tracing::warn!(
                                seq = record.seq,
                                uid = %record.uid,
                                error = %err,
                                "replay mission manufacture progress failed"
                            );
                        }
                        if outcome.produced_total > 0 {
                            if let Err(err) =
                                dtnext_rules::medal_progress::settle_event_counter_medals(
                                    state,
                                    pkg,
                                    record.ts,
                                    "BuildingManufactureProductTimes",
                                )
                            {
                                tracing::warn!(error = %err, "replay manufacture medals failed");
                            }
                        }
                    }
                    // 副手报告日聚合：重放与实时路径同函数同 ts，桶取值幂等不双计。
                    for (item_id, count, seconds) in &outcome.assist {
                        assist_report_add_manufacture(state, record.ts, item_id, *count, *seconds);
                    }
                }
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay settleManufacture failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_WORKSHOP_SYNTHESIS => {
            let Some(package) = package else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay workshopSynthesis without a content package; skipping"
                );
                return;
            };
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay workshopSynthesis payload is not json; skipping"
                    );
                    return;
                }
            };
            let formula_id = payload
                .get("formulaId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let times = payload
                .get("times")
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            // 随机结果必须与实时执行逐字一致：种子只由 (uid, seq, ts, formulaId, times) 决定。
            let seed =
                dtnext_rules::synthesis_seed(&record.uid, record.seq, record.ts, formula_id, times);
            let mut rng = dtnext_rules::SeededRng::new(seed);
            if let Err(err) = replay_workshop_synthesis(
                state,
                workshop_formulas,
                workshop_bonus,
                item_catalog,
                char_names,
                package.as_ref(),
                record.ts,
                formula_id,
                times,
                &mut rng,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay workshopSynthesis failed; skipping (original request did not apply)"
                );
            }
        }
        OP_ASSIGN_CHAR => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay assignChar payload is not json; skipping"
                    );
                    return;
                }
            };
            let room_slot_id = payload
                .get("roomSlotId")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string();
            if room_slot_id.is_empty() {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay assignChar skipped: missing roomSlotId"
                );
                return;
            }
            let char_inst_ids: Vec<i64> = payload
                .get("charInstIdList")
                .and_then(|value| value.as_array())
                .map(|list| list.iter().filter_map(|item| item.as_i64()).collect())
                .unwrap_or_default();
            match dtnext_rules::assign_char(
                state,
                package.map(|pkg| pkg.as_ref()),
                record.ts,
                &room_slot_id,
                &char_inst_ids,
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay assignChar failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_BATCH_CHANGE_WORK_CHAR => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay batchChangeWorkChar payload is not json; skipping"
                    );
                    return;
                }
            };
            let room_slot_id = payload
                .get("roomSlotId")
                .and_then(|value| value.as_str())
                .map(str::to_string);
            let char_inst_ids = payload
                .get("charInstIdList")
                .and_then(|value| value.as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_i64())
                        .collect::<Vec<i64>>()
                });
            match dtnext_rules::batch_change_work_char(
                state,
                package.map(|pkg| pkg.as_ref()),
                record.ts,
                room_slot_id.as_deref(),
                char_inst_ids.as_deref(),
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay batchChangeWorkChar failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_BATCH_REST_CHAR => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay batchRestChar payload is not json; skipping"
                    );
                    return;
                }
            };
            let char_inst_ids = payload
                .get("charInstIdList")
                .and_then(|value| value.as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_i64())
                        .collect::<Vec<i64>>()
                });
            match dtnext_rules::batch_rest_char(
                state,
                package.map(|pkg| pkg.as_ref()),
                record.ts,
                char_inst_ids.as_deref(),
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay batchRestChar failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_USE_ONE_PRESET_QUEUE => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay useOnePresetQueue payload is not json; skipping"
                    );
                    return;
                }
            };
            let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay useOnePresetQueue has no slotId; skipping"
                );
                return;
            };
            // 旧 WAL 缺 index 时保留历史自动推荐行为。
            match dtnext_rules::room::use_one_preset_queue_at(
                state,
                package.map(|pkg| pkg.as_ref()),
                record.ts,
                slot_id,
                payload.get("index").and_then(serde_json::Value::as_i64),
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay useOnePresetQueue failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_ADD_PRESET_QUEUE => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay addPresetQueue payload is not json; skipping"
                    );
                    return;
                }
            };
            let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay addPresetQueue has no slotId; skipping"
                );
                return;
            };
            let list: Option<Vec<i64>> = payload
                .get("charInstIdList")
                .and_then(|value| value.as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(serde_json::Value::as_i64)
                        .collect()
                });
            match dtnext_rules::add_preset_queue(state, slot_id, list.as_deref()) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay addPresetQueue failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_DELETE_PRESET_QUEUE => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deletePresetQueue payload is not json; skipping"
                    );
                    return;
                }
            };
            let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay deletePresetQueue has no slotId; skipping"
                );
                return;
            };
            let index = payload.get("index").and_then(serde_json::Value::as_i64);
            match dtnext_rules::delete_preset_queue(state, slot_id, index) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay deletePresetQueue failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_CHANGE_BGM => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeBGM payload is not json; skipping"
                    );
                    return;
                }
            };
            let Some(music_id) = payload.get("musicId").and_then(|value| value.as_str()) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay changeBGM has no musicId; skipping"
                );
                return;
            };
            match dtnext_rules::change_bgm(state, package.map(|pkg| pkg.as_ref()), music_id) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeBGM failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_SET_BUILDING_ASSIST => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setBuildingAssist payload is not json; skipping"
                    );
                    return;
                }
            };
            let Some(slot_type) = payload.get("type").and_then(serde_json::Value::as_i64) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay setBuildingAssist has no type; skipping"
                );
                return;
            };
            let Some(char_inst_id) = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
            else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay setBuildingAssist has no charInstId; skipping"
                );
                return;
            };
            match dtnext_rules::set_building_assist(
                state,
                package.map(|value| &**value),
                slot_type,
                char_inst_id,
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay setBuildingAssist failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_BUY_LABOR => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay buyLabor payload is not json; skipping"
                    );
                    return;
                }
            };
            let buy_count = payload.get("buyCount").and_then(serde_json::Value::as_i64);
            let cost_ap = payload.get("costAp").and_then(serde_json::Value::as_i64);
            match dtnext_rules::buy_labor(state, package.map(|value| &**value), buy_count, cost_ap)
            {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay buyLabor failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_SET_PRIVATE_DORM_OWNER => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay setPrivateDormOwner payload is not json; skipping"
                    );
                    return;
                }
            };
            let slot_id = payload
                .get("slotId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64);
            if slot_id.is_empty() {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay setPrivateDormOwner skipped: missing slotId"
                );
                return;
            }
            let result = if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::set_private_dorm_owner(state, slot_id, char_inst_id)
            } else {
                dtnext_rules::housing::set_private_dorm_owner_legacy(state, slot_id, char_inst_id)
            };
            match result {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay setPrivateDormOwner failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_CLEAN_ROOM_SLOT => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay cleanRoomSlot payload is not json; skipping"
                    );
                    return;
                }
            };
            let room_slot_id = payload
                .get("roomSlotId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            if room_slot_id.is_empty() {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay cleanRoomSlot skipped: missing roomSlotId"
                );
                return;
            }
            match dtnext_rules::clean_room_slot(
                state,
                package.map(|pkg| pkg.as_ref()),
                record.ts,
                room_slot_id,
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay cleanRoomSlot failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_SETTLE_SALE => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay settleSale payload is not json; skipping"
                    );
                    return;
                }
            };
            let legacy = payload.get("version").and_then(serde_json::Value::as_i64) != Some(2);
            let settle = if legacy { dtnext_rules::trading::settle_sale_legacy } else { dtnext_rules::trading::settle_sale };
            let mission_snapshot = if legacy { dtnext_rules::trading::delivery_mission_items_legacy } else { delivery_mission_items };
            let room_slot_ids: Vec<String> = payload
                .get("roomSlotIdList")
                .and_then(|value| value.as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            // 与实时路径同序：先在记录时刻推进订单时间模型，再结算。
            if let Err(err) = dtnext_rules::accrue_trading_with_package(
                state,
                trading,
                package.map(|value| &**value),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay settleSale accrue failed"
                );
            }
            let mission_items =
                mission_snapshot(state, &room_slot_ids, DeliverySelection::All);
            match settle(state, trading, &room_slot_ids, record.ts) {
                Ok(outcome) => {
                    if !legacy && outcome.settled_orders > 0 {
                        if let Err(err) = dtnext_rules::recompute_char_scales_at(state, package.map(|value| &**value), record.ts) {
                            tracing::warn!(seq=record.seq, uid=%record.uid, error=%err, "replay trade speed refresh failed");
                        }
                    }
                    if let Err(err) = advance_delivery_missions(
                        state,
                        package.map(|value| &**value),
                        &mission_items,
                    ) {
                        tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay mission settle sale progress failed");
                    }
                    // 副手报告日聚合：与实时路径一致（完成订单数 + 龙门币）。
                    assist_report_add_trading(
                        state,
                        record.ts,
                        assist_report_gold(&outcome.gains),
                        outcome.settled_orders as i64,
                    );
                }
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay settleSale failed; skipping (original request did not apply)"
                ),
            }
            if let Err(err) =
                dtnext_rules::refresh_trading_timeline(state, trading, &room_slot_ids, record.ts)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay settleSale timeline refresh failed");
            }
        }
        OP_DELIVERY_ORDER => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deliveryOrder payload is not json; skipping"
                    );
                    return;
                }
            };
            let legacy = payload.get("version").and_then(serde_json::Value::as_i64) != Some(2);
            let settle = if legacy { dtnext_rules::trading::delivery_order_legacy } else { dtnext_rules::trading::delivery_order };
            let mission_snapshot = if legacy { dtnext_rules::trading::delivery_mission_items_legacy } else { delivery_mission_items };
            let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay deliveryOrder has no slotId; skipping"
                );
                return;
            };
            let order_id = payload.get("orderId").and_then(serde_json::Value::as_i64);
            if let Err(err) = dtnext_rules::accrue_trading_with_package(
                state,
                trading,
                package.map(|value| &**value),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay deliveryOrder accrue failed"
                );
            }
            let selection = order_id
                .map(DeliverySelection::Order)
                .unwrap_or(DeliverySelection::First);
            let mission_items = mission_snapshot(state, &[slot_id.to_string()], selection);
            match settle(state, slot_id, order_id) {
                Ok(outcome) => {
                    if outcome.delivered {
                        if !legacy {
                            if let Err(err) = dtnext_rules::recompute_char_scales_at(state, package.map(|value| &**value), record.ts) {
                                tracing::warn!(seq=record.seq, uid=%record.uid, error=%err, "replay trade speed refresh failed");
                            }
                        }
                        // 副手报告日聚合：完成 1 单 + 龙门币收益。
                        assist_report_add_trading(
                            state,
                            record.ts,
                            assist_report_gold(&outcome.gains),
                            1,
                        );
                        if let Err(err) = advance_delivery_missions(
                            state,
                            package.map(|value| &**value),
                            &mission_items,
                        ) {
                            tracing::warn!(
                                seq = record.seq,
                                uid = %record.uid,
                                error = %err,
                                "replay mission delivery progress failed"
                            );
                        }
                    }
                }
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay deliveryOrder failed; skipping (original request did not apply)"
                ),
            }
            if let Err(err) = dtnext_rules::refresh_trading_timeline(
                state,
                trading,
                &[slot_id.to_string()],
                record.ts,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay deliveryOrder timeline refresh failed");
            }
        }
        OP_DELIVERY_BATCH_ORDER => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay deliveryBatchOrder payload is not json; skipping"
                    );
                    return;
                }
            };
            let legacy = payload.get("version").and_then(serde_json::Value::as_i64) != Some(2);
            let settle = if legacy { dtnext_rules::trading::delivery_batch_legacy } else { dtnext_rules::trading::delivery_batch };
            let mission_snapshot = if legacy { dtnext_rules::trading::delivery_mission_items_legacy } else { delivery_mission_items };
            let slot_list: Vec<String> = payload
                .get("slotList")
                .and_then(|value| value.as_array())
                .map(|list| {
                    list.iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::accrue_trading_with_package(
                state,
                trading,
                package.map(|value| &**value),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay deliveryBatchOrder accrue failed"
                );
            }
            // 规则会清空库存，完成订单数必须在调用前统计（与实时路径同序）。
            let mission_items = mission_snapshot(state, &slot_list, DeliverySelection::All);
            let orders = mission_items.len() as i64;
            match settle(state, &slot_list) {
                Ok(delivered) => {
                    if !legacy && orders > 0 {
                        if let Err(err) = dtnext_rules::recompute_char_scales_at(state, package.map(|value| &**value), record.ts) {
                            tracing::warn!(seq=record.seq, uid=%record.uid, error=%err, "replay trade speed refresh failed");
                        }
                    }
                    if let Err(err) = advance_delivery_missions(
                        state,
                        package.map(|value| &**value),
                        &mission_items,
                    ) {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay mission delivery batch progress failed"
                        );
                    }
                    // 副手报告日聚合：批量交付完成订单数 + 龙门币收益。
                    if orders > 0 {
                        let gold: i64 = delivered
                            .values()
                            .flatten()
                            .map(|bundle| {
                                if bundle.id == "4001" || bundle.ty == "GOLD" {
                                    bundle.count.max(0)
                                } else {
                                    0
                                }
                            })
                            .sum();
                        assist_report_add_trading(state, record.ts, gold, orders);
                    }
                }
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay deliveryBatchOrder failed; skipping (original request did not apply)"
                ),
            }
            if let Err(err) =
                dtnext_rules::refresh_trading_timeline(state, trading, &slot_list, record.ts)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay deliveryBatchOrder timeline refresh failed");
            }
        }
        OP_ACCELERATE_ORDER => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay accelerateOrder payload is not json; skipping"
                    );
                    return;
                }
            };
            let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay accelerateOrder has no slotId; skipping"
                );
                return;
            };
            let Some(order_id) = payload.get("orderId").and_then(serde_json::Value::as_i64) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay accelerateOrder has no orderId; skipping"
                );
                return;
            };
            let cost = payload.get("cost").and_then(serde_json::Value::as_i64);
            if let Err(err) = dtnext_rules::accrue_trading_with_package(
                state,
                trading,
                package.map(|value| &**value),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay accelerateOrder accrue failed"
                );
            }
            match dtnext_rules::accelerate_order(
                state,
                trading,
                slot_id,
                order_id,
                cost,
                record.ts,
                package.map(|value| &**value),
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay accelerateOrder failed; skipping (original request did not apply)"
                ),
            }
            if let Err(err) = dtnext_rules::refresh_trading_timeline(
                state,
                trading,
                &[slot_id.to_string()],
                record.ts,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay accelerateOrder timeline refresh failed");
            }
        }
        OP_CLUE => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay clue payload is not json; skipping"
                    );
                    return;
                }
            };
            let Some(op) = ClueOp::from_payload(&payload) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay clue has unknown op; skipping"
                );
                return;
            };
            if let Err(err) =
                replay_clue(state, clue, &op, record.ts, package.map(|value| &**value))
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay clue failed; skipping (original request did not apply)"
                );
            }
        }
        OP_GAIN_INTIMACY => {
            let versioned = serde_json::from_slice::<serde_json::Value>(&record.payload).unwrap_or(serde_json::Value::Null);
            let current = versioned.get("version").and_then(serde_json::Value::as_i64) == Some(2);
            let maximum = versioned.get("maxFavor").and_then(serde_json::Value::as_i64).unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(char_inst_id) = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
            else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay gainIntimacy has no charInstId; skipping"
                );
                return;
            };
            let result = if current { dtnext_rules::intimacy::consume_intimacy(state, char_inst_id, maximum) } else { dtnext_rules::gain_intimacy(state, constants.basic_favor_per_day, char_inst_id) };
            match result {
                Ok(outcome) => {
                    if outcome.applied {
                        if let Some(package) = package {
                            let _ = dtnext_rules::mission_on_gain_intimacy(state, package, 1);
                        }
                    }
                }
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay gainIntimacy failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_GAIN_ALL_INTIMACY => {
            let versioned = serde_json::from_slice::<serde_json::Value>(&record.payload).unwrap_or(serde_json::Value::Null);
            let current = versioned.get("version").and_then(serde_json::Value::as_i64) == Some(2);
            let maximum = versioned.get("maxFavor").and_then(serde_json::Value::as_i64).unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
            let result = if current { dtnext_rules::intimacy::consume_all_intimacy(state, maximum) } else { dtnext_rules::gain_all_intimacy(state, constants.basic_favor_per_day) };
            match result {
                Ok(outcome) => {
                    if let Some(package) = package {
                        let _ = dtnext_rules::mission_on_gain_intimacy(
                            state,
                            package,
                            outcome.normal.saturating_add(outcome.assist).saturating_add(outcome.private_related),
                        );
                    }
                }
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay gainAllIntimacy failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_GAIN_ASSIST_INTIMACY => {
            let versioned = serde_json::from_slice::<serde_json::Value>(&record.payload).unwrap_or(serde_json::Value::Null);
            let maximum = versioned.get("maxFavor").and_then(serde_json::Value::as_i64).unwrap_or(dtnext_rules::DEFAULT_MAX_FAVOR);
            let result = match versioned.get("version").and_then(serde_json::Value::as_i64) {
                Some(3) => {
                    let Some(char_inst_id) = versioned.get("charInstId").and_then(serde_json::Value::as_i64) else {
                        tracing::warn!(seq=record.seq, uid=%record.uid, "replay gainAssistIntimacy has no charInstId; skipping");
                        return;
                    };
                    dtnext_rules::intimacy::consume_assist_intimacy_for(state, char_inst_id, maximum)
                }
                Some(2) => dtnext_rules::intimacy::consume_assist_intimacy(state, maximum),
                None => dtnext_rules::gain_assist_intimacy(state, constants.basic_favor_per_day),
                Some(version) => {
                    tracing::warn!(seq=record.seq, uid=%record.uid, version, "unsupported gainAssistIntimacy WAL version; skipping");
                    return;
                }
            };
            match result {
                Ok(outcome) => {
                    if let Some(package) = package {
                        let _ =
                            dtnext_rules::mission_on_gain_intimacy(state, package, outcome.assist);
                    }
                }
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay gainAssistIntimacy failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_CONFIRM_PRIVATE_DORM_INTIMACY => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64);
            let max_favor = payload.get("maxFavor").and_then(serde_json::Value::as_i64);
            let (Some(char_inst_id), Some(max_favor)) = (char_inst_id, max_favor) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay confirmPrivateDormIntimacy payload incomplete; skipping"
                );
                return;
            };
            let result = if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::intimacy::consume_private_dorm_intimacy(state, char_inst_id, max_favor).map(|_| ())
            } else {
                dtnext_rules::confirm_private_dorm_intimacy(state, char_inst_id, max_favor).map(|_| ())
            };
            if let Err(err) = result
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay confirmPrivateDormIntimacy failed; skipping (original request did not apply)"
                );
            }
        }
        OP_UPGRADE_DIY_LEVEL => {
            if let Err(err) = dtnext_rules::upgrade_diy_level(state, record.ts) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay upgradeDiyLevel failed; skipping (original request did not apply)"
                );
            }
        }
        OP_CHANGE_STRATEGY => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
            let strategy = payload.get("strategy").and_then(serde_json::Value::as_str);
            let (Some(slot_id), Some(strategy)) = (slot_id, strategy) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay changeStrategy payload incomplete; skipping"
                );
                return;
            };
            if let Err(err) = dtnext_rules::change_strategy(state, slot_id, strategy) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeStrategy failed; skipping (original request did not apply)"
                );
            }
        }
        OP_CHANGE_SALE_SOLUTION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(slot_id) = payload.get("slotId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay changeSaleSolution has no slotId; skipping"
                );
                return;
            };
            let strategy = payload
                .get("targetFormulaId")
                .and_then(serde_json::Value::as_str);
            let stock_limit = payload
                .get("solutionCount")
                .and_then(serde_json::Value::as_i64);
            if let Err(err) =
                dtnext_rules::change_sale_solution(state, trading, slot_id, strategy, stock_limit)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeSaleSolution failed; skipping (original request did not apply)"
                );
            }
        }
        OP_DELETE_ORDER => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
            let order_id = payload.get("orderId").and_then(serde_json::Value::as_i64);
            let (Some(slot_id), Some(order_id)) = (slot_id, order_id) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay deleteOrder payload incomplete; skipping"
                );
                return;
            };
            if let Err(err) = dtnext_rules::accrue_trading_with_package(
                state,
                trading,
                package.map(|value| &**value),
                record.ts,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay deleteOrder accrue failed");
            }
            if let Err(err) = dtnext_rules::delete_order(state, slot_id, order_id) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay deleteOrder failed; skipping (original request did not apply)"
                );
            }
            if let Err(err) = dtnext_rules::refresh_trading_timeline(
                state,
                trading,
                &[slot_id.to_string()],
                record.ts,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay deleteOrder timeline refresh failed");
            }
        }
        OP_WORKSHOP_DECOMPOSITION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let furni_id = payload.get("furniId").and_then(serde_json::Value::as_str);
            let times = payload.get("times").and_then(serde_json::Value::as_i64);
            let (Some(furni_id), Some(times)) = (furni_id, times) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay workshopDecomposition payload incomplete; skipping"
                );
                return;
            };
            let decompose = if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) { dtnext_rules::furniture::decompose_furniture } else { dtnext_rules::furniture::decompose_furniture_legacy };
            if let Err(err) = decompose(state, furniture, furni_id, times) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay workshopDecomposition failed; skipping (original request did not apply)"
                );
            }
        }
        OP_CHANGE_PRESET_NAME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
            let name = payload.get("name").and_then(serde_json::Value::as_str);
            if let Err(err) = dtnext_rules::change_preset_name(state, slot_id, name) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changePresetName failed; skipping"
                );
            }
        }
        OP_SAVE_DIY_PRESET_SOLUTION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let name = payload.get("name").and_then(serde_json::Value::as_str);
            let solution_id = payload
                .get("solutionId")
                .and_then(serde_json::Value::as_i64);
            let solution = payload
                .get("solution")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Err(err) = dtnext_rules::save_diy_preset_solution(
                state,
                furniture,
                name,
                solution_id,
                &solution,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay saveDiyPresetSolution failed; skipping"
                );
            }
        }
        OP_CHANGE_DIY_SOLUTION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let room_slot_id = payload
                .get("roomSlotId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let solution = payload
                .get("solution")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let change = if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) { dtnext_rules::diy::change_diy_solution } else { dtnext_rules::diy::change_diy_solution_legacy };
            if let Err(err) = change(
                state,
                furniture,
                room_slot_id,
                &solution,
                package.map(|value| &**value),
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeDiySolution failed; skipping"
                );
            }
        }
        OP_EDIT_LOCK_QUEUE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let lock_pos = payload.get("lockPos");
            let slot_id = payload.get("slotId").and_then(serde_json::Value::as_str);
            let locked = payload.get("locked").and_then(serde_json::Value::as_bool);
            if let Err(err) = dtnext_rules::edit_lock_queue(state, lock_pos, slot_id, locked) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay editLockQueue failed; skipping"
                );
            }
        }
        OP_ACCELERATE_SOLUTION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let slot_id = payload
                .get("slotId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let cost = payload.get("cost").and_then(serde_json::Value::as_i64);
            let reduce_time_unit = package
                .map(|pkg| dtnext_rules::manufact_reduce_time_unit(pkg))
                .unwrap_or(dtnext_rules::DEFAULT_MANUFACT_REDUCE_TIME_UNIT);
            if let Err(err) = dtnext_rules::accelerate_solution(
                state,
                formulas,
                slot_id,
                cost,
                reduce_time_unit,
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay accelerateSolution failed; skipping"
                );
            }
        }
        OP_UPGRADE_SPECIALIZATION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64);
            let skill_index = payload
                .get("skillIndex")
                .and_then(serde_json::Value::as_i64);
            let instant = payload
                .get("instant")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let request = dtnext_rules::UpgradeRequest {
                char_inst_id,
                skill_index,
                target_level: None,
            };
            if let Err(err) =
                dtnext_rules::upgrade_specialization(state, package, record.ts, &request, instant)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay upgradeSpecialization failed; skipping"
                );
            }
        }
        OP_COMPLETE_UPGRADE_SPECIALIZATION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64);
            let target_skill = payload
                .get("targetSkill")
                .and_then(serde_json::Value::as_i64);
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::complete_upgrade_specialization(
                state,
                &**package,
                record.ts,
                char_inst_id,
                target_skill,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay completeUpgradeSpecialization failed; skipping"
                );
            }
        }
        OP_CONFIRM_MISSION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(mission_id) = payload.get("missionId").and_then(serde_json::Value::as_str)
            else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay confirmMission has no missionId; skipping");
                return;
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::confirm_mission(state, &**package, record.ts, mission_id)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay confirmMission failed; skipping");
            }
        }
        OP_CONFIRM_MISSION_LIST => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(raw_ids) = payload
                .get("missionIds")
                .and_then(serde_json::Value::as_array)
            else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay confirmMissionList has no missionIds; skipping");
                return;
            };
            let ids: Vec<String> = raw_ids
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect();
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::confirm_mission_list(state, &**package, record.ts, &ids)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay confirmMissionList failed; skipping");
            }
        }
        OP_AUTO_CONFIRM_MISSIONS => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(mission_type) = payload.get("type").and_then(serde_json::Value::as_str) else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay autoConfirmMissions has no type; skipping");
                return;
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::auto_confirm_missions(state, &**package, record.ts, mission_type)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay autoConfirmMissions failed; skipping");
            }
        }
        OP_CONFIRM_MISSION_GROUP => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(group_id) = payload
                .get("missionGroupId")
                .and_then(serde_json::Value::as_str)
            else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay confirmMissionGroup has no missionGroupId; skipping");
                return;
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::confirm_mission_group(state, &**package, record.ts, group_id)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay confirmMissionGroup failed; skipping");
            }
        }
        OP_CONFIRM_MULTI_GROUP_MISSION_LIST => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            // 新 payload 同时含 missionIds / missionGroupIds；旧 WAL 只有 missionGroupIds。
            let string_list = |key: &str| -> Vec<String> {
                payload
                    .get(key)
                    .and_then(serde_json::Value::as_array)
                    .map(|raw| {
                        raw.iter()
                            .filter_map(|value| value.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            let mission_ids = string_list("missionIds");
            let group_ids = string_list("missionGroupIds");
            if mission_ids.is_empty() && group_ids.is_empty() {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay confirmMultiGroupMissionList has no ids; skipping");
                return;
            }
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::confirm_multi_group_missions(
                state,
                &**package,
                record.ts,
                &mission_ids,
                &group_ids,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay confirmMultiGroupMissionList failed; skipping");
            }
        }
        OP_EXCHANGE_MISSION_REWARDS => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(reward_id) = payload
                .get("targetRewardsId")
                .and_then(serde_json::Value::as_str)
            else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay exchangeMissionRewards has no targetRewardsId; skipping");
                return;
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::exchange_mission_rewards(state, &**package, record.ts, reward_id)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay exchangeMissionRewards failed; skipping");
            }
        }
        OP_SET_DEFAULT_SKILL => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let index = payload
                .get("defaultSkillIndex")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            if let Err(err) = dtnext_rules::set_default_skill(state, char_inst_id, index) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setDefaultSkill failed; skipping");
            }
        }
        OP_UPGRADE_SKILL => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let target_level = payload
                .get("targetLevel")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::upgrade_skill(state, Some(&**package), char_inst_id, target_level)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeSkill failed; skipping");
            }
        }
        OP_CHANGE_CHAR_SKIN => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let Some(skin_id) = payload.get("skinId").and_then(serde_json::Value::as_str) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::change_char_skin(state, Some(&**package), char_inst_id, skin_id)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeCharSkin failed; skipping");
            }
        }
        OP_CHANGE_CHAR_TEMPLATE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let Some(template_id) = payload
                .get("templateId")
                .and_then(serde_json::Value::as_str)
            else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::change_char_template(
                state,
                Some(&**package),
                char_inst_id,
                template_id,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeCharTemplate failed; skipping");
            }
        }
        OP_CHANGE_SKIN_SP_STATE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(skin_id) = payload.get("skinId").and_then(serde_json::Value::as_str) else {
                return;
            };
            let is_special = payload
                .get("isSpecial")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::change_skin_sp_state(state, Some(&**package), skin_id, is_special)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeSkinSpState failed; skipping");
            }
        }
        OP_BOOST_POTENTIAL => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str) else {
                return;
            };
            let target_rank = payload
                .get("targetRank")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::boost_potential(
                state,
                Some(&**package),
                char_inst_id,
                item_id,
                target_rank,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay boostPotential failed; skipping");
            }
        }
        OP_SET_CHAR_VOICE_LAN => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_list: Vec<i64> = payload
                .get("charList")
                .and_then(serde_json::Value::as_array)
                .map(|items| items.iter().filter_map(serde_json::Value::as_i64).collect())
                .unwrap_or_default();
            let Some(voice_lan) = payload.get("voiceLan").and_then(serde_json::Value::as_str)
            else {
                return;
            };
            if let Err(err) = dtnext_rules::set_char_voice_lan(state, package.map(AsRef::as_ref), &char_list, voice_lan) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setCharVoiceLan failed; skipping");
            }
        }
        OP_BATCH_SET_CHAR_VOICE_LAN => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(voice_lan) = payload.get("voiceLan").and_then(serde_json::Value::as_str)
            else {
                return;
            };
            if let Err(err) = dtnext_rules::batch_set_char_voice_lan(state, package.map(AsRef::as_ref), voice_lan) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay batchSetCharVoiceLan failed; skipping");
            }
        }
        OP_CHANGE_MARK_STAR => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let marks = payload
                .get("set")
                .and_then(serde_json::Value::as_object)
                .cloned()
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::change_mark_star(state, &marks) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay changeMarkStar failed; skipping");
            }
        }
        OP_UPGRADE_CHAR => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let exp_mats: Vec<(String, i64)> = payload
                .get("expMats")
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| {
                            let id = item.get("id").and_then(serde_json::Value::as_str)?;
                            let count = item
                                .get("count")
                                .and_then(serde_json::Value::as_i64)
                                .unwrap_or(0);
                            if count <= 0 {
                                return None;
                            }
                            Some((id.to_string(), count))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::upgrade_char(state, Some(&**package), char_inst_id, &exp_mats)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeChar failed; skipping");
            }
        }
        OP_EVOLVE_CHAR => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let dest_evolve_phase = payload
                .get("destEvolvePhase")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::evolve_char(state, Some(&**package), char_inst_id, dest_evolve_phase)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay evolveChar failed; skipping");
            }
        }
        OP_EVOLVE_CHAR_USE_ITEM => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str) else {
                return;
            };
            let inst_id = match payload.get("instId") {
                None => None, // 旧 WAL 只从 inventory 扣券。
                Some(serde_json::Value::String(id)) => Some(id.as_str()),
                Some(_) => return,
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) =
                dtnext_rules::evolve_char_use_item(state, Some(&**package), char_inst_id, item_id, inst_id, record.ts)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay evolveCharUseItem failed; skipping");
            }
        }
        OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str) else {
                return;
            };
            let inst_id = match payload.get("instId") {
                None => None,
                Some(serde_json::Value::String(id)) => Some(id.as_str()),
                Some(_) => return,
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::upgrade_char_level_max_use_item(
                state,
                Some(&**package),
                char_inst_id,
                item_id,
                inst_id,
                record.ts,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeCharLevelMaxUseItem failed; skipping");
            }
        }
        OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let skill_index = payload
                .get("skillIndex")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            let Some(item_id) = payload.get("itemId").and_then(serde_json::Value::as_str) else {
                return;
            };
            let inst_id = match payload.get("instId") {
                None => None,
                Some(serde_json::Value::String(id)) => Some(id.as_str()),
                Some(_) => return,
            };
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::upgrade_specialized_skill_use_item(
                state,
                Some(&**package),
                char_inst_id,
                skill_index,
                item_id,
                inst_id,
                record.ts,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay upgradeSpecializedSkillUseItem failed; skipping");
            }
        }
        OP_SET_EQUIPMENT => {
            replay_equipment(record, state, package, false, false);
        }
        OP_UNLOCK_EQUIPMENT => {
            replay_equipment(record, state, package, true, false);
        }
        OP_UPGRADE_EQUIPMENT => {
            replay_equipment(record, state, package, false, true);
        }
        OP_SET_HOME_THEME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(theme_id) = payload.get("themeId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay homeThemeChange has no themeId; skipping");
                return;
            };
            if let Err(err) =
                dtnext_rules::set_home_theme(state, package.map(|value| &**value), theme_id)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay homeThemeChange failed; skipping");
            }
        }
        OP_SET_BACKGROUND => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(bg_id) = payload.get("bgId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay setBackground has no bgId; skipping");
                return;
            };
            if let Err(err) =
                dtnext_rules::set_background(state, package.map(|value| &**value), bg_id)
            {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setBackground failed; skipping");
            }
        }
        OP_SET_LOW_POWER => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let new_value = payload
                .get("newValue")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            if let Err(err) = dtnext_rules::set_low_power(state, new_value) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay setLowPower failed; skipping");
            }
        }
        OP_NPC_AUDIO_CHANGE_LAN => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(char_id) = payload.get("charId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay npcAudioChangeLan has no charId; skipping");
                return;
            };
            let voice_lan = payload
                .get("voiceLan")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if let Err(err) = dtnext_rules::npc_audio_change_lan(
                state,
                package.map(|value| &**value),
                char_id,
                voice_lan,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay npcAudioChangeLan failed; skipping");
            }
        }
        OP_CHAR_ROTATION_SET_CURRENT => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationSetCurrent has no instId; skipping");
                return;
            };
            if let Err(err) = dtnext_rules::set_current(state, package.map(|value| &**value), inst_id) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationSetCurrent failed; skipping");
            }
        }
        OP_CHAR_ROTATION_CREATE_PRESET => {
            if let Err(err) = dtnext_rules::create_preset(state, package.map(|value| &**value)) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationCreatePreset failed; skipping");
            }
        }
        OP_CHAR_ROTATION_DELETE_PRESET => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationDeletePreset has no instId; skipping");
                return;
            };
            if let Err(err) = dtnext_rules::delete_preset(state, inst_id) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationDeletePreset failed; skipping");
            }
        }
        OP_CHAR_ROTATION_UPDATE_PRESET => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(inst_id) = payload.get("instId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(seq = record.seq, uid = %record.uid, "replay charRotationUpdatePreset has no instId; skipping");
                return;
            };
            let data = payload
                .get("data")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            // Historical records predate flag persistence. Reconstruct only the fields
            // the old rule actually consumed; profileSp alone was previously ignored.
            let flag = payload
                .get("flag")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or_else(|| {
                    let mut inferred = 0;
                    for (name, bit) in [("name", 1), ("background", 2), ("homeTheme", 4)] {
                        if data.get(name).is_some_and(serde_json::Value::is_string) {
                            inferred |= bit;
                        }
                    }
                    if ["profile", "secretarySkinId"].iter().any(|key| {
                        data.get(*key).is_some_and(serde_json::Value::is_string)
                    }) || ["profileInst", "secretaryCharInstId"].iter().any(|key| {
                        data.get(*key).is_some_and(|value| {
                            value.is_i64()
                                || value
                                    .as_str()
                                    .is_some_and(|text| text.parse::<i64>().is_ok())
                        })
                    }) {
                        inferred |= 8;
                    }
                    if data.get("slots").is_some_and(serde_json::Value::is_array) {
                        inferred |= 16;
                    }
                    inferred
                });
            if let Err(err) = dtnext_rules::update_preset(
                state,
                package.map(|value| &**value),
                inst_id,
                flag,
                &data,
            ) {
                tracing::warn!(seq = record.seq, uid = %record.uid, error = %err, "replay charRotationUpdatePreset failed; skipping");
            }
        }
        OP_GRANT_MAIL_ITEMS => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(items) = payload.get("items").and_then(serde_json::Value::as_array) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay mailGrantItems has no items; skipping"
                );
                return;
            };
            let rewards: Vec<dtnext_rules::RewardBundle> = items
                .iter()
                .filter_map(|item| {
                    let id = item.get("id").and_then(serde_json::Value::as_str)?;
                    let ty = item.get("type").and_then(serde_json::Value::as_str)?;
                    let count = item.get("count").and_then(serde_json::Value::as_i64)?;
                    Some(dtnext_rules::RewardBundle::new(id, count, ty))
                })
                .collect();
            let mut prepared = state.fork();
            if let Err(err) = dtnext_rules::grant_rewards(
                &mut prepared,
                package.map(|value| &**value),
                record.ts,
                &rewards,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay mailGrantItems failed; skipping"
                );
            } else {
                *state = prepared;
            }
        }
        OP_SQUAD_FORMATION => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(squad_id) = payload.get("squadId").and_then(serde_json::Value::as_i64) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay squadFormation has no squadId; skipping"
                );
                return;
            };
            let slots = payload
                .get("slots")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Err(err) = dtnext_rules::quest::legacy::squad_formation(
                state,
                package.map(|value| &**value),
                squad_id,
                &slots,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay squadFormation failed; skipping (original request did not apply)"
                );
            }
        }
        OP_CHANGE_SQUAD_NAME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(squad_id) = payload.get("squadId").and_then(serde_json::Value::as_i64) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay changeSquadName has no squadId; skipping"
                );
                return;
            };
            let name = payload
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::quest::legacy::change_squad_name(
                state,
                package.map(|value| &**value),
                squad_id,
                name,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeSquadName failed; skipping (original request did not apply)"
                );
            }
        }
        OP_UNLOCK_HIDE_STAGE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(stage_id) = payload.get("stageId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay unlockHideStage has no stageId; skipping"
                );
                return;
            };
            if let Err(err) =
                dtnext_rules::quest::legacy::unlock_hide_stage(state, package.map(|value| &**value), stage_id)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay unlockHideStage failed; skipping (original request did not apply)"
                );
            }
        }
        OP_FINISH_STORY_STAGE => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(stage_id) = payload.get("stageId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay finishStoryStage has no stageId; skipping"
                );
                return;
            };
            if let Err(err) = dtnext_rules::finish_story_stage(
                state,
                package.map(|value| &**value),
                record.ts,
                stage_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay finishStoryStage failed; skipping (original request did not apply)"
                );
            }
        }
        OP_GET_MAINLINE_CACHE => {
            if let Err(err) =
                dtnext_rules::quest::legacy::mainline_cache(state, package.map(|value| &**value), record.ts)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getMainlineCache failed; skipping (original request did not apply)"
                );
            }
        }
        OP_GET_COW_LEVEL_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(stage_id) = payload.get("stageId").and_then(serde_json::Value::as_str) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay getCowLevelReward has no stageId; skipping"
                );
                return;
            };
            if let Err(err) = dtnext_rules::cow_level_reward(
                state,
                package.map(|value| &**value),
                record.ts,
                stage_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getCowLevelReward failed; skipping (original request did not apply)"
                );
            }
        }
        OP_GET_MAINLINE_RECORD_REWARDS => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_ids: Vec<String> = payload
                .get("stageIds")
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::mainline_record_rewards(
                state,
                package.map(|value| &**value),
                record.ts,
                &stage_ids,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getMainlineRecordRewards failed; skipping (original request did not apply)"
                );
            }
        }

        OP_RESLOCK => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(kind) = payload
                .get("op")
                .and_then(serde_json::Value::as_str)
                .and_then(dtnext_rules::ReslockKind::from_wire)
            else {
                return;
            };
            let item_id = payload
                .get("itemId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
            let count = payload
                .get("count")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let result = if payload.get("reslockVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                let mut prepared = state.fork();
                dtnext_rules::apply_reslock(&mut prepared, package.map(|value| &**value), kind, item_id, inst_id, count, record.ts)
                    .map(|moved| { *state = prepared; moved })
            } else {
                dtnext_rules::reslock::legacy::apply_reslock(state, package.map(|value| &**value), kind, item_id, inst_id, count)
            };
            if let Err(err) = result {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay reslock failed; skipping (original request did not apply)"
                );
            }
        }
        OP_MEDAL_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let medal_id = payload
                .get("medalId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let group = payload
                .get("group")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let Some(package) = package.map(|value| &**value) else {
                return;
            };
            if let Err(err) = dtnext_rules::reward_medal(state, package, record.ts, medal_id, group)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rewardMedal failed; skipping (original request did not apply)"
                );
            }
        }
        OP_MEDAL_SET_CUSTOM => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let index = payload.get("index").and_then(serde_json::Value::as_str);
            let data = payload
                .get("data")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Err(err) = dtnext_rules::set_custom_data(state, index, &data) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay setMedalCustomData failed; skipping (original request did not apply)"
                );
            }
        }
        OP_EDIT_NAME_CARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let flag = payload
                .get("flag")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let content = payload
                .get("content")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            if let Err(err) =
                dtnext_rules::edit_name_card(state, package.map(|value| &**value), flag, &content)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay editNameCard failed; skipping (original request did not apply)"
                );
            }
        }
        OP_CHECK_IN => {
            let Some(package) = package.map(|value| &**value) else {
                return;
            };
            match dtnext_rules::checkin::legacy::check_in(state, package, record.ts) {
                Ok(outcome) => {
                    // 与 HTTP 路径同口径：只有真正发出发签到奖励才计入勋章累计。
                    if !outcome.sign_in.is_empty() {
                        dtnext_rules::record_checkin(state);
                        if let Err(err) = dtnext_rules::medal_progress::settle_event_counter_medals(
                            state,
                            package,
                            record.ts,
                            "TotalCheckinCount",
                        ) {
                            tracing::warn!(error = %err, "replay check-in medals failed");
                        }
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay checkIn failed; skipping (original request did not apply)"
                    );
                }
            }
        }
        OP_TEAM_COLLECTION_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let reward_id = payload
                .get("rewardId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let Some(package) = package.map(|value| &**value) else {
                return;
            };
            if let Err(err) =
                dtnext_rules::checkin::legacy::team_collection_reward(state, package, record.ts, reward_id)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay receiveTeamCollectionReward failed; skipping (original request did not apply)"
                );
            }
        }
        OP_STORY_REVIEW_MARK_ACCE_KNOWN => {
            if let Err(err) = dtnext_rules::mark_story_acce_known(state) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay markStoryAcceKnown failed; skipping (original request did not apply)"
                );
            }
        }
        OP_STORY_REVIEW_READ => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let story_id = payload
                .get("storyId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::story_review::legacy::read_story(
                state,
                package.map(|pkg| pkg.as_ref()),
                record.ts,
                story_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay readStory failed; skipping (original request did not apply)"
                );
            }
        }
        OP_STORY_REVIEW_UNLOCK_BY_COIN => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let story_id = payload
                .get("storyId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::story_review::legacy::unlock_story_by_coin(
                state,
                package.map(|pkg| pkg.as_ref()),
                record.ts,
                story_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay unlockStoryByCoin failed; skipping (original request did not apply)"
                );
            }
        }
        OP_STORY_REVIEW_REWARD_GROUP => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let group_id = payload
                .get("groupId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::story_review::legacy::reward_group(
                state,
                package.map(|value| &**value),
                record.ts,
                group_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay rewardGroup failed; skipping (original request did not apply)"
                );
            }
        }
        OP_STORY_REVIEW_TRAIL_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let group_id = payload
                .get("groupId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let reward_ids: Vec<String> = payload
                .get("rewardIdList")
                .and_then(serde_json::Value::as_array)
                .map(|array| {
                    array
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::story_review::legacy::trail_reward(
                state,
                package.map(|value| &**value),
                record.ts,
                group_id,
                &reward_ids,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay trailReward failed; skipping (original request did not apply)"
                );
            }
        }
        OP_FINISH_STORY => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let story_id = payload
                .get("storyId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::story_review::legacy::finish_story(state, package.map(|value| &**value), story_id)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay finishStory failed; skipping (original request did not apply)"
                );
            }
        }
        OP_RETRO_UNLOCK_BLOCK => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let retro_id = payload
                .get("retroId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let result = if payload.get("retroVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                let mut prepared = state.fork();
                dtnext_rules::unlock_retro_block(&mut prepared, package, record.ts, retro_id)
                    .map(|_| { *state = prepared; })
            } else {
                dtnext_rules::retro::legacy::unlock_retro_block(state, package, retro_id)
                    .map(|_| ())
            };
            if let Err(err) = result {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay unlockRetroBlock failed; skipping"
                );
            }
        }
        OP_RETRO_TRAIL_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let retro_id = payload
                .get("retroId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let reward_id = payload
                .get("rewardId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let result = if payload.get("retroVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                let mut prepared = state.fork();
                dtnext_rules::retro_trail_reward(&mut prepared, package, record.ts, retro_id, reward_id)
                    .map(|items| { *state = prepared; items })
            } else {
                dtnext_rules::retro::legacy::retro_trail_reward(state, package, record.ts, retro_id, reward_id)
            };
            if let Err(err) = result {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getRetroTrailReward failed; skipping"
                );
            }
        }
        OP_CAMPAIGN_BREAK_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let index_list: Vec<i64> = payload
                .get("indexList")
                .and_then(serde_json::Value::as_array)
                .map(|list| list.iter().filter_map(serde_json::Value::as_i64).collect())
                .unwrap_or_default();
            let result = if payload.get("campaignVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::break_reward(state, &**package, record.ts, stage_id, &index_list).map(|_| ())
            } else {
                dtnext_rules::campaign::legacy::break_reward(state, &**package, record.ts, stage_id, &index_list).map(|_| ())
            };
            if let Err(err) = result {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getBreakReward failed; skipping"
                );
            }
        }
        OP_CAMPAIGN_EX_MISSION_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let mission_id = payload
                .get("missionId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let result = if payload.get("campaignVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::ex_mission_reward(state, &**package, record.ts, mission_id)
            } else {
                dtnext_rules::campaign::legacy::ex_mission_reward(state, &**package, record.ts, mission_id)
            };
            if let Err(err) = result {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getExMissionReward failed; skipping"
                );
            }
        }
        OP_CAMPAIGN_BATTLE_SWEEP => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let item_id = payload
                .get("itemId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let inst_id = payload.get("instId").and_then(serde_json::Value::as_i64);
            let result = if payload.get("campaignVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::battle_sweep(state, &**package, record.ts, stage_id, item_id, inst_id).map(|_| ())
            } else {
                dtnext_rules::campaign::legacy::battle_sweep(state, &**package, record.ts, stage_id, item_id, inst_id).map(|_| ())
            };
            if let Err(err) = result {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay battleSweep failed; skipping"
                );
            }
        }
        OP_CHAIN_LOGIN_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let index = payload
                .get("index")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            if let Err(err) = dtnext_rules::chain_login_reward(state, &**package, record.ts, index)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getChainLogInReward failed; skipping"
                );
            }
        }
        OP_CHAIN_LOGIN_FINAL_REWARDS => {
            let Some(package) = package else {
                return;
            };
            if let Err(err) = dtnext_rules::chain_login_final_rewards(state, &**package, record.ts)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getChainLogInFinalRewards failed; skipping"
                );
            }
        }
        OP_OPEN_SERVER_CHECKIN_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let index = payload
                .get("index")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            if let Err(err) =
                dtnext_rules::open_server_checkin_reward(state, &**package, record.ts, index)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getOpenServerCheckInReward failed; skipping"
                );
            }
        }
        OP_INVITE_SWITCH_ACCEPT => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let invite_type = payload
                .get("inviteType")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let invite_id = payload
                .get("inviteId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let operate = payload
                .get("operate")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            if let Err(err) =
                dtnext_rules::switch_invite_accept(state, invite_type, invite_id, operate)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay switchInviteAccept failed; skipping"
                );
            }
        }
        OP_INVITE_PROCESS => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let invite_type = payload
                .get("inviteType")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let invite_id = payload
                .get("inviteId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let from_uid = payload
                .get("fromUid")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let from_idx = payload
                .get("fromIdx")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-1);
            if let Err(err) =
                dtnext_rules::process_invite(state, invite_type, invite_id, from_uid, from_idx)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay processInvite failed; skipping"
                );
            }
        }
        OP_TOWER_CREATE_GAME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let tower = payload
                .get("tower")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let is_hard = payload
                .get("isHard")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if let Err(err) = dtnext_rules::create_game(
                state,
                package.map(|value| &**value),
                tower,
                is_hard,
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower createGame failed; skipping"
                );
            }
        }
        OP_TOWER_INIT_GOD_CARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let god_card_id = payload
                .get("godCardId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::init_god_card(state, package.map(|value| &**value), god_card_id)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower initGodCard failed; skipping"
                );
            }
        }
        OP_TOWER_INIT_GAME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let strategy = payload
                .get("strategy")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let tactical = payload
                .get("tactical")
                .cloned()
                .unwrap_or_else(|| serde_json::json!({}));
            if let Err(err) =
                dtnext_rules::init_game(state, package.map(|value| &**value), strategy, &tactical)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower initGame failed; skipping"
                );
            }
        }
        OP_TOWER_INIT_CARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let slots = tower_slots(&payload["slots"]);
            if let Err(err) = dtnext_rules::init_card(state, package.map(|value| &**value), &slots)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower initCard failed; skipping"
                );
            }
        }
        OP_TOWER_BATTLE_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let stage_id = payload
                .get("stageId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::battle_start(state, stage_id) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower battleStart failed; skipping"
                );
            }
        }
        OP_TOWER_BATTLE_FINISH => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let complete_state = payload
                .get("completeState")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            let trap: Vec<(String, String)> = payload
                .get("trap")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|entry| {
                            let pair = entry.as_array()?;
                            Some((
                                pair.first()?.as_str()?.to_string(),
                                pair.get(1)?.as_str()?.to_string(),
                            ))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let seed = payload
                .get("seed")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            if let Err(err) = dtnext_rules::battle_finish_replay(
                state,
                package.map(|value| &**value),
                complete_state,
                &trap,
                seed,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower battleFinish failed; skipping"
                );
            }
        }
        OP_TOWER_RECRUIT => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let char_id = payload
                .get("charId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let give_up = payload
                .get("giveUp")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let seed = payload
                .get("seed")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0);
            if let Err(err) = dtnext_rules::recruit(
                state,
                package.map(|value| &**value),
                char_id,
                give_up,
                record.ts,
                seed,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower recruit failed; skipping"
                );
            }
        }
        OP_TOWER_CHOOSE_SUB_GOD_CARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let sub_god_card_id = payload
                .get("subGodCardId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::choose_sub_god_card(
                state,
                package.map(|value| &**value),
                sub_god_card_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower chooseSubGodCard failed; skipping"
                );
            }
        }
        OP_TOWER_SETTLE_GAME => {
            if let Err(err) =
                dtnext_rules::settle_game(state, package.map(|value| &**value), record.ts)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower settleGame failed; skipping"
                );
            }
        }
        OP_TOWER_LAYER_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let tower = payload.get("tower").and_then(serde_json::Value::as_str);
            let layers = payload
                .get("layers")
                .cloned()
                .unwrap_or_else(|| serde_json::json!([]));
            if let Err(err) = dtnext_rules::layer_reward(
                state,
                package.map(|value| &**value),
                tower,
                Some(&layers),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower layerReward failed; skipping"
                );
            }
        }
        OP_TOWER_SEASON_MISSION_AWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let mission_ids: Vec<String> = payload
                .get("missionIds")
                .and_then(serde_json::Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::season_mission_award(
                state,
                package.map(|value| &**value),
                Some(&mission_ids),
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower seasonMissionAward failed; skipping"
                );
            }
        }
        OP_TOWER_SWEEP_GAME => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let tower = payload.get("tower").and_then(serde_json::Value::as_str);
            let is_hard = payload.get("isHard").and_then(serde_json::Value::as_bool);
            let item_id = payload.get("itemId").and_then(serde_json::Value::as_str);
            if let Err(err) = dtnext_rules::sweep_game(
                state,
                package.map(|value| &**value),
                tower,
                is_hard,
                item_id,
                record.ts,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay tower sweepGame failed; skipping"
                );
            }
        }
        OP_TEMPLATE_TRAP_SET_SQUAD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let domain_id = payload
                .get("trapDomainId")
                .and_then(serde_json::Value::as_str);
            let squad: Option<Vec<String>> = payload
                .get("trapSquad")
                .and_then(|value| serde_json::from_value(value.clone()).ok());
            if let Err(err) = dtnext_rules::set_trap_squad(state, domain_id, squad.as_deref()) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay setTrapSquad failed; skipping (original request did not apply)"
                );
            }
        }
        OP_PERFORMANCE_STORY_START => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let story_id = payload
                .get("storyId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::performance_story::replay_start_story(state, story_id) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay startPerformanceStory failed"
                );
            }
        }
        OP_DEPOT_VOUCHER_GACHA => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let item_id = payload
                .get("itemId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
            let char_id = payload
                .get("charId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let apply = if payload.get("depotVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::voucher_gacha
            } else {
                dtnext_rules::depot::legacy::voucher_gacha
            };
            if let Err(err) = apply(
                state,
                package.map(|value| &**value),
                voucher,
                record.ts,
                item_id,
                inst_id,
                char_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay depot voucherGacha failed; skipping"
                );
            }
        }
        OP_DEPOT_USE_CHAR_VOUCHER => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let item_id = payload
                .get("itemId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
            let Some(char_id) = payload.get("charId").and_then(serde_json::Value::as_str) else {
                return;
            };
            let picked = dtnext_rules::VoucherItem {
                id: char_id.to_string(),
                count: 1,
                ty: "CHAR".to_string(),
            };
            let applied = if payload.get("depotVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::depot::replay_char_voucher(
                    state, package, record.ts, item_id, inst_id, &picked,
                )
            } else {
                dtnext_rules::depot::legacy::apply_char_voucher(
                    state, package, record.ts, item_id, inst_id, &picked,
                )
            };
            if let Err(err) = applied {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay depot useCharGachaVoucher failed; skipping"
                );
            }
        }
        OP_DEPOT_USE_MATERIAL_VOUCHER => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let item_id = payload
                .get("itemId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
            let current = payload.get("depotVersion").and_then(serde_json::Value::as_i64) == Some(2);
            let picks: Option<Vec<dtnext_rules::VoucherItem>> = payload.get("picks")
                .and_then(serde_json::Value::as_array).and_then(|list| {
                    list.iter().map(|raw| {
                        if current {
                            Some(dtnext_rules::VoucherItem {
                                id: raw.get("id")?.as_str()?.to_string(),
                                count: raw.get("count")?.as_i64()?,
                                ty: raw.get("type")?.as_str()?.to_string(),
                            })
                        } else {
                            Some(dtnext_rules::VoucherItem { id: raw.as_str()?.to_string(), count: 1, ty: String::new() })
                        }
                    }).collect()
                });
            let Some(picks) = picks else { return; };
            let applied = if current {
                dtnext_rules::depot::replay_material_voucher(
                    state, package, record.ts, item_id, inst_id, &picks,
                ).map(|_| ())
            } else {
                dtnext_rules::depot::legacy::apply_material_voucher(
                    state, package, record.ts, item_id, inst_id, &picks,
                ).map(|_| ())
            };
            if let Err(err) = applied {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay depot useMaterialVoucher failed; skipping"
                );
            }
        }
        OP_DEPOT_USE_FULL_POTENTIAL => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let item_id = payload
                .get("itemId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64);
            let apply = if payload.get("depotVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::use_full_potential
            } else {
                dtnext_rules::depot::legacy::use_full_potential
            };
            if let Err(err) = apply(
                state,
                package.map(|value| &**value),
                item_id,
                char_inst_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay depot useFullPotentialItem failed; skipping"
                );
            }
        }
        OP_DEPOT_USE_OPTION_VOUCHER => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let item_id = payload
                .get("itemId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let inst_id = payload.get("instId").and_then(serde_json::Value::as_str);
            let voucher_count = payload
                .get("voucherCount")
                .and_then(serde_json::Value::as_i64);
            let choices = payload
                .get("choices")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            let apply = if payload.get("depotVersion").and_then(serde_json::Value::as_i64) == Some(2) {
                dtnext_rules::use_option_voucher
            } else {
                dtnext_rules::depot::legacy::use_option_voucher
            };
            if let Err(err) = apply(
                state,
                package.map(|value| &**value),
                voucher,
                record.ts,
                item_id,
                inst_id,
                voucher_count,
                &choices,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay depot useOptionVoucher failed; skipping"
                );
            }
        }
        OP_SP_CHAR_MISSION_REWARD => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let char_id = payload
                .get("charId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let mission_id = payload
                .get("missionId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::get_sp_char_mission_reward(
                state, package, record.ts, char_id, mission_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay getSpCharMissionReward failed; skipping (original request did not apply)"
                );
            }
        }
        OP_ADDON_STORY_UNLOCK => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(package) = package else {
                return;
            };
            let char_id = payload
                .get("charId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let story_id = payload
                .get("storyId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::addon_story_unlock(state, package, record.ts, char_id, story_id)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay addonStoryUnlock failed; skipping (original request did not apply)"
                );
            }
        }
        OP_SET_PUSH_FLAG => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(key) = payload.get("key").and_then(serde_json::Value::as_str) else {
                return;
            };
            let value = payload
                .get("value")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);
            if let Err(err) = state.set_i64(&["pushFlags", key], value) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay setPushFlag failed; skipping"
                );
            }
        }
        OP_VISIT_BUILDING => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let Some(friend_id) = payload.get("friendId").and_then(serde_json::Value::as_str)
            else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay visitBuilding has no friendId; skipping"
                );
                return;
            };
            if let Err(err) = dtnext_rules::visit_building(
                state,
                package.map(|value| &**value),
                record.ts,
                friend_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay visitBuilding failed; skipping (original request did not apply)"
                );
            }
        }
        OP_SET_ASSIST_CHAR_LIST | persist::OP_SET_ASSIST_CHAR_LIST_V2 => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let entries: Vec<serde_json::Value> = payload
                .get("assistCharList")
                .and_then(serde_json::Value::as_array)
                .cloned()
                .unwrap_or_default();
            let apply = if record.op == OP_SET_ASSIST_CHAR_LIST {
                dtnext_rules::social_ops::legacy::set_assist_char_list
            } else {
                dtnext_rules::set_assist_char_list
            };
            if let Err(err) = apply(state, package.map(|value| &**value), &entries) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay setAssistCharList failed; skipping (original request did not apply)"
                );
            }
        }
        OP_SET_CARD_SHOW_MEDAL | persist::OP_SET_CARD_SHOW_MEDAL_V2 => {
            let Some(payload) = record_payload(record) else {
                return;
            };
            let board_type = payload
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let custom_index = payload
                .get("customIndex")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let template_group = payload
                .get("templateGroup")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let apply = if record.op == OP_SET_CARD_SHOW_MEDAL {
                dtnext_rules::social_ops::legacy::set_card_show_medal
            } else {
                dtnext_rules::set_card_show_medal
            };
            if let Err(err) = apply(
                state,
                package.map(|value| &**value),
                board_type,
                custom_index,
                template_group,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay setCardShowMedal failed; skipping (original request did not apply)"
                );
            }
        }
        OP_RECEIVE_SOCIAL_POINT | persist::OP_RECEIVE_SOCIAL_POINT_V2 => {
            let apply = if record.op == OP_RECEIVE_SOCIAL_POINT {
                dtnext_rules::social_ops::legacy::receive_social_point
            } else {
                dtnext_rules::receive_social_point
            };
            if let Err(err) = apply(state, package.map(|value| &**value)) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay receiveSocialPoint failed; skipping (original request did not apply)"
                );
            }
        }
        OP_CHANGE_SECRETARY => {
            let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                .unwrap_or(serde_json::Value::Null);
            let char_inst_id = payload
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or_default();
            let skin_id = payload
                .get("skinId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::user_profile::legacy::change_secretary(state, char_inst_id, skin_id) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeSecretary failed; skipping (original request did not apply)"
                );
            }
        }
        OP_CHANGE_AVATAR => {
            let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                .unwrap_or(serde_json::Value::Null);
            let avatar_type = payload
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let avatar_id = payload
                .get("id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::user_profile::legacy::change_avatar(
                state,
                package.map(|value| &**value),
                avatar_type,
                avatar_id,
            ) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeAvatar failed; skipping (original request did not apply)"
                );
            }
        }
        OP_CHANGE_RESUME => {
            let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                .unwrap_or(serde_json::Value::Null);
            let resume = payload
                .get("resume")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::user_profile::legacy::change_resume(state, resume) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeResume failed; skipping (original request did not apply)"
                );
            }
        }
        OP_BIND_NICK_NAME => {
            let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                .unwrap_or(serde_json::Value::Null);
            let nick_name = payload
                .get("nickName")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            if let Err(err) = dtnext_rules::user_profile::legacy::bind_nick_name(state, nick_name) {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay bindNickName failed; skipping (original request did not apply)"
                );
            }
        }
        OP_USE_RENAME_CARD => {
            let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                .unwrap_or(serde_json::Value::Null);
            let item_id = payload
                .get("itemId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let inst_id = payload
                .get("instId")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            let nick_name = payload
                .get("nickName")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            match package {
                Some(package) => {
                    if let Err(err) = dtnext_rules::user_profile::legacy::use_rename_card(
                        package,
                        state,
                        record.ts,
                        item_id,
                        Some(inst_id),
                        nick_name,
                    ) {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay useRenameCard failed; skipping (original request did not apply)"
                        );
                    }
                }
                None => tracing::warn!(
                    seq = record.seq,
                    "replay useRenameCard needs the content package; skipping"
                ),
            }
        }
        OP_BUY_AP => {
            if let Err(err) = dtnext_rules::user_profile::legacy::buy_ap(package.map(|value| &**value), state, record.ts)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay buyAp failed; skipping (original request did not apply)"
                );
            }
        }
        OP_EXCHANGE_DIAMOND_SHARD => {
            let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                .unwrap_or(serde_json::Value::Null);
            let count = payload
                .get("count")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or_default();
            if let Err(err) =
                dtnext_rules::user_profile::legacy::exchange_diamond_shard(package.map(|value| &**value), state, count)
            {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay exchangeDiamondShard failed; skipping (original request did not apply)"
                );
            }
        }
        OP_USE_ITEMS => {
            let payload = serde_json::from_slice::<serde_json::Value>(&record.payload)
                .unwrap_or(serde_json::Value::Null);
            let items = payload
                .get("items")
                .cloned()
                .unwrap_or(serde_json::Value::Null);
            match (dtnext_rules::user_profile::legacy::parse_use_item_commands(&items), package) {
                (Some(commands), Some(package)) => {
                    if let Err(err) = dtnext_rules::user_profile::legacy::use_items(package, state, record.ts, &commands)
                    {
                        tracing::warn!(
                            seq = record.seq,
                            uid = %record.uid,
                            error = %err,
                            "replay useItems failed; skipping (original request did not apply)"
                        );
                    }
                }
                _ => tracing::warn!(
                    seq = record.seq,
                    "replay useItems payload is unusable; skipping"
                ),
            }
        }
        OP_EDIT_PRESET_QUEUE => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay editPresetQueue payload is not json; skipping"
                    );
                    return;
                }
            };
            let Some(slot_id) = payload.get("slotId").and_then(|value| value.as_str()) else {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay editPresetQueue has no slotId; skipping"
                );
                return;
            };
            let index = payload.get("index").and_then(serde_json::Value::as_i64);
            let queue: Option<Vec<i64>> = payload
                .get("queue")
                .and_then(|value| value.as_array())
                .map(|values| {
                    values
                        .iter()
                        .filter_map(serde_json::Value::as_i64)
                        .collect()
                });
            match dtnext_rules::edit_preset_queue(state, slot_id, index, queue.as_deref()) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay editPresetQueue failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_CHANGE_MANUFACTURE_SOLUTION => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay changeManufactureSolution payload is not json; skipping"
                    );
                    return;
                }
            };
            let room_slot_id = payload
                .get("roomSlotId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let target_formula_id = payload
                .get("targetFormulaId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let solution_count = payload
                .get("solutionCount")
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            if room_slot_id.is_empty() || target_formula_id.is_empty() {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay changeManufactureSolution skipped: missing roomSlotId/targetFormulaId"
                );
                return;
            }
            let input_capacity = package
                .as_deref()
                .map(|pkg| dtnext_rules::manufact_input_capacity(pkg.as_ref()))
                .unwrap_or(dtnext_rules::MANUFACT_INPUT_CAPACITY);
            match dtnext_rules::change_manufacture_solution(
                state,
                formulas,
                room_slot_id,
                target_formula_id,
                solution_count,
                input_capacity,
                record.ts,
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay changeManufactureSolution failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_BUILD_ROOM => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay buildRoom payload is not json; skipping"
                    );
                    return;
                }
            };
            let room_slot_id = payload
                .get("roomSlotId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let room_id = payload
                .get("roomId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            if room_slot_id.is_empty() || room_id.is_empty() {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay buildRoom skipped: missing roomSlotId/roomId"
                );
                return;
            }
            match dtnext_rules::build_room(
                state,
                package.map(|pkg| pkg.as_ref()),
                room_slot_id,
                room_id,
                record.ts,
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay buildRoom failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_UPGRADE_ROOM => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay upgradeRoom payload is not json; skipping"
                    );
                    return;
                }
            };
            let room_slot_id = payload
                .get("roomSlotId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            let target_level = payload
                .get("targetLevel")
                .and_then(|value| value.as_i64())
                .unwrap_or(0);
            if room_slot_id.is_empty() || target_level <= 0 {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay upgradeRoom skipped: missing roomSlotId/targetLevel"
                );
                return;
            }
            let upgrade = if payload.get("version").and_then(serde_json::Value::as_i64) == Some(2) { dtnext_rules::construction::upgrade_room } else { dtnext_rules::construction::upgrade_room_legacy };
            match upgrade(
                state,
                package.map(|pkg| pkg.as_ref()),
                room_slot_id,
                target_level,
            ) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay upgradeRoom failed; skipping (original request did not apply)"
                ),
            }
        }
        OP_COMPLETE_UPGRADE_ROOM => {
            // 历史记录 payload 为空；新记录只完成明确指定且已到期的房间。
            let result = if record.payload.is_empty() {
                dtnext_rules::complete_upgrade_room(state, package.map(|pkg| pkg.as_ref()), record.ts)
            } else {
                let Some(payload) = record_payload(record) else { return; };
                let (Some(2), Some(slot), Some(level)) = (
                    payload.get("version").and_then(serde_json::Value::as_i64),
                    payload.get("roomSlotId").and_then(serde_json::Value::as_str),
                    payload.get("targetLevel").and_then(serde_json::Value::as_i64),
                ) else {
                    tracing::warn!(seq=record.seq, uid=%record.uid, "invalid completeUpgradeRoom payload; skipping");
                    return;
                };
                dtnext_rules::construction::complete_upgrade_room_targeted(state, package.map(|pkg| pkg.as_ref()), slot, level, record.ts)
            };
            match result {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay completeUpgradeRoom failed; skipping"
                ),
            }
        }
        OP_DEGRADE_ROOM => {
            let payload = match serde_json::from_slice::<serde_json::Value>(&record.payload) {
                Ok(payload) => payload,
                Err(err) => {
                    tracing::warn!(
                        seq = record.seq,
                        uid = %record.uid,
                        error = %err,
                        "replay degradeRoom payload is not json; skipping"
                    );
                    return;
                }
            };
            let room_slot_id = payload
                .get("roomSlotId")
                .and_then(|value| value.as_str())
                .unwrap_or_default();
            if room_slot_id.is_empty() {
                tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    "replay degradeRoom skipped: missing roomSlotId"
                );
                return;
            }
            match dtnext_rules::degrade_room(state, package.map(|pkg| pkg.as_ref()), room_slot_id) {
                Ok(_) => {}
                Err(err) => tracing::warn!(
                    seq = record.seq,
                    uid = %record.uid,
                    error = %err,
                    "replay degradeRoom failed; skipping (original request did not apply)"
                ),
            }
        }
        op => tracing::warn!(
            seq = record.seq,
            op,
            uid = %record.uid,
            "unknown wal op ignored during replay"
        ),
    }
}

/// 单玩家工作区。
struct PlayerWorker {
    player: PlayerState,
    /// 共享只读内容包（mmap + schema）；分片内解码记录零拷贝。
    package: Option<Arc<Package>>,
    cache: Option<BodyCache>,
    /// /building/sync 响应缓存（与 syncData 缓存独立，318 号测例口径）。
    building_cache: Option<BodyCache>,
    /// 最近一次已做时间线 tick 的 ts（同一秒重复请求不重复遍历房间树）。
    building_ticked_ts: Option<i64>,
    /// 最近一次访问序号（LRU）。
    last_used: u64,
}

/// 全量 syncData 响应字节缓存：同 (ts, version) 直接复用，避免重复拼接与 gzip。
struct BodyCache {
    ts: i64,
    version: u64,
    identity: Bytes,
    gzip: Option<Bytes>,
}

impl PlayerWorker {
    fn new(player: PlayerState, package: Option<Arc<Package>>) -> Self {
        Self {
            player,
            package,
            cache: None,
            building_cache: None,
            building_ticked_ts: None,
            last_used: 0,
        }
    }

    /// push_medals 非空时在 user 之后追加 pushMessage（medalFinish）。
    ///
    /// 带推送的响应不写缓存：同 ts 重试必须静默（frozen_time 下 ts 不前进，
    /// 缓存了会把推送重放给客户端），而「推过一次」的状态已经落盘，不会再次点亮。
    fn sync_data_response(
        &mut self,
        ts: i64,
        accept_gzip: bool,
        push_medals: &[String],
    ) -> ShardReply {
        // pushFlags.status 不在这里推进：官服只在登录（新会话）时写，由 rules 的
        // reset_periodic（refresh_missions）按 60s 会话间隔判定后写，会话内同步保持原值。
        let version = self.player.version();
        if push_medals.is_empty() {
            if let Some(cache) = &self.cache {
                if cache.ts == ts && cache.version == version {
                    if accept_gzip {
                        if let Some(gz) = &cache.gzip {
                            return ShardReply {
                                bytes: gz.clone(),
                                gzip: true,
                            };
                        }
                    } else {
                        return ShardReply {
                            bytes: cache.identity.clone(),
                            gzip: false,
                        };
                    }
                }
            }
        }
        // 全量装配：prefix + 分区字节 + suffix（一次分配，无 Value 遍历）
        let user = self.player.user_bytes();
        let ts_text = ts.to_string();
        let mut body = Vec::with_capacity(user.len() + 96);
        body.extend_from_slice(b"{\"result\":0,\"ts\":");
        body.extend_from_slice(ts_text.as_bytes());
        body.extend_from_slice(b",\"user\":");
        body.extend_from_slice(user);
        if !push_medals.is_empty() {
            let push = serde_json::json!([{
                "path": "medalFinish",
                "payload": { "idList": push_medals },
            }]);
            body.extend_from_slice(b",\"pushMessage\":");
            body.extend_from_slice(&serde_json::to_vec(&push).unwrap_or_default());
        }
        body.extend_from_slice(b",\"playerDataDelta\":{\"modified\":{},\"deleted\":{}}}");
        // 全量状态已下发，脏位清空（后续 syncStatus 只报新改动）
        self.player.clear_dirty();
        let identity = Bytes::from(body);
        let gzip = if accept_gzip {
            gzip_compress(&identity).ok().map(Bytes::from)
        } else {
            None
        };
        let reply = match &gzip {
            Some(gz) => ShardReply {
                bytes: gz.clone(),
                gzip: true,
            },
            None => ShardReply {
                bytes: identity.clone(),
                gzip: false,
            },
        };
        // 推送只发一次：不缓存带 pushMessage 的响应，下一次同 ts 请求重建为静默响应。
        self.cache = if push_medals.is_empty() {
            Some(BodyCache {
                ts,
                version,
                identity,
                gzip,
            })
        } else {
            None
        };
        reply
    }

    /// building/sync 的单遍装配：直接把响应字节拼进一个缓冲。
    ///
    /// 通用 forced-delta 要经历「分区树编码 → DeltaNode → 整段 197KB JSON String →
    /// delta_part 再拷一次 → body 再拷一次」；这里改成 building 分区 JSON 直接写进
    /// 响应缓冲（一次编码 + 一次拼接），其它脏分区的小路径用 DeltaNode 追加。
    /// 其它分区整体替换（whole）、event 分区有 building 之外的脏路径时返回 None，
    /// 退回通用路径。
    fn building_sync_fast(&mut self, ts: i64) -> Option<Vec<u8>> {
        let dirty = self.player.dirty_partitions();
        let mut event_dirty = false;
        for key in &dirty {
            match *key {
                "building" => {}
                "event" => event_dirty = true,
                _ => {
                    if self.player.partition_is_whole(key) {
                        return None;
                    }
                }
            }
        }
        if self.player.partition_is_whole("event") {
            return None;
        }
        if event_dirty {
            let paths = self.player.dirty_paths("event")?;
            if paths
                .iter()
                .any(|path| path.len() != 1 || path[0] != "building")
            {
                return None;
            }
        }
        let event_ts = self.player.get_i64(&["event", "building"])?;
        let mut body = Vec::with_capacity(200_000);
        body.extend_from_slice(b"{\"ts\":");
        body.extend_from_slice(ts.to_string().as_bytes());
        body.extend_from_slice(b",\"playerDataDelta\":{\"modified\":{\"building\":");
        if !self.player.append_partition_json("building", &mut body) {
            return None;
        }
        body.extend_from_slice(b",\"event\":{\"building\":");
        body.extend_from_slice(event_ts.to_string().as_bytes());
        body.push(b'}');
        let mut tail = Vec::new();
        self.player
            .append_other_dirty_entries(&["building", "event"], &mut tail)?;
        if !tail.is_empty() {
            body.push(b',');
            body.extend_from_slice(&tail);
        }
        body.extend_from_slice(b"},\"deleted\":{}}}");
        self.player.clear_dirty();
        Some(body)
    }

    /// 模块 #2：/building/sync —— 推进时间线 + 恒下发完整 building + 独立缓存。
    ///
    /// 响应形状对齐旧实现：{ts, playerDataDelta:{modified,deleted}}，其中 modified.building
    /// 恒为完整分区（客户端据此渲染房间倒计时并调度下一次 sync，只给增量会触发无限 sync）。
    fn building_sync_response(
        &mut self,
        ts: i64,
        accept_gzip: bool,
        formulas: &HashMap<String, ManufactFormula>,
        constants: &BuildingConstants,
        trading: &TradingConstants,
        clue: &ClueConstants,
    ) -> Result<ShardReply> {
        if self.building_ticked_ts != Some(ts) {
            // 副手报告日聚合：tick 内 accrue_favor 会给在岗+副手加信赖，tick 前后各抓一次快照，
            // 写入当前游戏日 `cur` 的首次/最近值；只有跨 04:00 才结算成已结束日桶。
            let favor_before = assist_report_favor_snapshot(&mut self.player);
            let package = self.package.clone();
            building::tick(
                &mut self.player,
                formulas,
                constants,
                trading,
                clue,
                package.as_deref(),
                ts,
            )?;
            let favor_after = assist_report_favor_snapshot(&mut self.player);
            assist_report_record_favor(&mut self.player, ts, &favor_before, &favor_after);
            self.building_ticked_ts = Some(ts);
        }
        let version = self.player.version();
        if let Some(cache) = &self.building_cache {
            if cache.ts == ts && cache.version == version {
                if accept_gzip {
                    if let Some(gz) = &cache.gzip {
                        return Ok(ShardReply {
                            bytes: gz.clone(),
                            gzip: true,
                        });
                    }
                } else {
                    return Ok(ShardReply {
                        bytes: cache.identity.clone(),
                        gzip: false,
                    });
                }
            }
        }
        // 无论 tick 是否改动，modified.building（完整分区）与 modified.event.building
        // 都必须随响应下发：客户端据此渲染房间倒计时并调度下一次 sync。
        let forced: [&[&str]; 2] = [&["building"], &["event", "building"]];
        let fast = self.building_sync_fast(ts);
        let identity = match fast {
            Some(bytes) => Bytes::from(bytes),
            None => {
                let part = match self.player.take_delta_json_with_forced(&forced) {
                    Some(json) => delta_part(&json).unwrap_or_else(|| {
                        tracing::warn!(
                            "unexpected forced delta shape; falling back to empty delta"
                        );
                        String::from_utf8_lossy(EMPTY_DELTA).into_owned()
                    }),
                    None => String::from_utf8_lossy(EMPTY_DELTA).into_owned(),
                };
                Bytes::from(response::building_sync_body(ts, part.as_bytes()))
            }
        };
        let gzip = if accept_gzip {
            gzip_compress(&identity).ok().map(Bytes::from)
        } else {
            None
        };
        let reply = match &gzip {
            Some(gz) => ShardReply {
                bytes: gz.clone(),
                gzip: true,
            },
            None => ShardReply {
                bytes: identity.clone(),
                gzip: false,
            },
        };
        self.building_cache = Some(BodyCache {
            ts,
            version,
            identity,
            gzip,
        });
        Ok(reply)
    }

    fn sync_status_reply(&mut self, ts: i64) -> ShardReply {
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::sync_status_body(ts, b"{}", part.as_bytes())),
            gzip: false,
        }
    }

    fn sync_push_message_reply(&mut self, ts: i64) -> ShardReply {
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::sync_push_message_body(
                ts,
                ts + 60,
                part.as_bytes(),
            )),
            gzip: false,
        }
    }

    /// 模块 #2：/building/settleManufacture —— 结算制造站产出，响应 {supplement, playerDataDelta}。
    ///
    /// supplement 对齐参考实现：值为结算的房间数（前端用它判断是否有房间被处理）。
    fn settle_manufacture_response(
        &mut self,
        ts: i64,
        room_slot_ids: &[String],
        supplement: i64,
        input_capacity: i64,
        formulas: &HashMap<String, ManufactFormula>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::settle_manufacture(
            &mut self.player,
            formulas,
            room_slot_ids,
            supplement,
            input_capacity,
            ts,
        )?;
        if let Some(pkg) = self.package.clone() {
            // 任务事件：制造站生产（ManufactureItem）。
            dtnext_rules::mission_on_manufacture_settle(
                &mut self.player,
                pkg.as_ref(),
                &outcome.gained,
                outcome.produced_total,
            )?;
            if outcome.produced_total > 0 {
                dtnext_rules::medal_progress::settle_event_counter_medals(
                    &mut self.player,
                    &pkg,
                    ts,
                    "BuildingManufactureProductTimes",
                )?;
            }
        }
        // 副手报告日聚合：制造产出 itemId→{count,time}（time = 方案数×CostPoint/有效速度）。
        for (item_id, count, seconds) in &outcome.assist {
            assist_report_add_manufacture(&mut self.player, ts, item_id, *count, *seconds);
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::settle_manufacture_body(
                outcome.rooms as i64,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/workshopSynthesis —— 合成，响应 {results, playerDataDelta}。
    ///
    /// `results` 在无实际合成时为 `null`（与参考实现一致），成功时为 `{type:3,id,count}`
    /// （`3` = `ItemType.MATERIAL`，`count` 是合成次数而不是产物总数）。
    fn workshop_synthesis_reply(&mut self, applied: Option<(&str, i64)>) -> ShardReply {
        tracing::info!(
            item = applied.map(|(item_id, _)| item_id),
            applied = applied.map(|(_, count)| count),
            "workshopSynthesis applied"
        );
        let results = match applied {
            Some((item_id, applied)) if applied > 0 => {
                let bundle = serde_json::json!({
                    "type": 3,
                    "id": item_id,
                    "count": applied,
                });
                serde_json::to_vec(&bundle).unwrap_or_else(|_| b"null".to_vec())
            }
            _ => b"null".to_vec(),
        };
        let part = self.take_delta_part();
        ShardReply {
            bytes: Bytes::from(response::workshop_synthesis_body(&results, part.as_bytes())),
            gzip: false,
        }
    }

    /// 模块 #2：/building/assignChar —— 派驻干员，响应 {playerDataDelta}。
    fn assign_char_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        char_inst_ids: &[i64],
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::assign_char(&mut self.player, package, now, room_slot_id, char_inst_ids)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(
                slot = room_slot_id,
                reject = ?reject,
                "assignChar rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::assign_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/batchChangeWorkChar —— 批量换班，响应 {playerDataDelta}。
    ///
    /// 参考实现返回 202（Accepted）；状态变化同样走 delta，pushMessage 的 num 只记日志。
    fn batch_change_work_char_response(
        &mut self,
        now: i64,
        room_slot_id: Option<&str>,
        char_inst_ids: Option<&[i64]>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::batch_change_work_char(
            &mut self.player,
            package,
            now,
            room_slot_id,
            char_inst_ids,
        )?;
        tracing::info!(
            auto = outcome.auto,
            changed = outcome.changed_count,
            slots = ?outcome.changed_slots,
            "batchChangeWorkChar applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::batch_change_work_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/batchRestChar —— 清岗 + 自动补宿舍，响应 {playerDataDelta}（HTTP 200）。
    fn batch_rest_char_response(
        &mut self,
        now: i64,
        char_inst_ids: Option<&[i64]>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::batch_rest_char(&mut self.player, package, now, char_inst_ids)?;
        tracing::info!(
            removed = outcome.removed,
            filled = outcome.filled,
            changed = outcome.changed,
            "batchRestChar applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::batch_rest_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/useOnePresetQueue —— 应用推荐预设队列，响应 {playerDataDelta}（HTTP 202）。
    fn use_one_preset_queue_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::room::use_one_preset_queue_at(&mut self.player, package, now, room_slot_id, index)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            chars = ?outcome.char_inst_ids,
            "useOnePresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::use_one_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/addPresetQueue —— 追加预设队列，响应 {playerDataDelta}（HTTP 200）。
    fn add_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        char_inst_ids: Option<&[i64]>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::add_preset_queue(&mut self.player, room_slot_id, char_inst_ids)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "addPresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::add_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deletePresetQueue —— 按下标删除，响应 {playerDataDelta}（HTTP 200）。
    fn delete_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        index: Option<i64>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::delete_preset_queue(&mut self.player, room_slot_id, index)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "deletePresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delete_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/editPresetQueue —— 覆盖指定下标，响应 {playerDataDelta}（HTTP 200）。
    fn edit_preset_queue_response(
        &mut self,
        room_slot_id: &str,
        index: Option<i64>,
        queue: Option<&[i64]>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::edit_preset_queue(&mut self.player, room_slot_id, index, queue)?;
        tracing::info!(
            slot = room_slot_id,
            applied = outcome.applied,
            changed = outcome.changed,
            queue_len = outcome.queue_len,
            "editPresetQueue applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::edit_preset_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeBGM —— 未知音乐按参考实现回 400（BGM_UNKNOWN，body 来自契约）。
    fn change_bgm_response(&mut self, music_id: &str, package: Option<&Package>) -> ShardResult {
        let outcome = dtnext_rules::change_bgm(&mut self.player, package, music_id)
            .map_err(ShardError::from)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(music = music_id, reject = ?reject, "changeBGM rejected");
            return Err(business_error(errors::BGM_UNKNOWN));
        }
        tracing::info!(
            music = music_id,
            changed = outcome.changed,
            "changeBGM applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_bgm_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/setBuildingAssist —— 未知实例按参考实现回 400（CHAR_INST_NOT_FOUND）。
    fn set_building_assist_response(&mut self, slot_type: i64, char_inst_id: i64) -> ShardResult {
        let package = self.package.clone();
        let outcome = dtnext_rules::set_building_assist(
            &mut self.player,
            package.as_deref(),
            slot_type,
            char_inst_id,
        )
        .map_err(ShardError::from)?;
        if let Some(reject) = outcome.reject {
            tracing::warn!(slot = slot_type, inst = char_inst_id, reject = ?reject, "setBuildingAssist rejected");
            return Err(business_error(errors::CHAR_INST_NOT_FOUND));
        }
        tracing::info!(
            slot = slot_type,
            inst = char_inst_id,
            changed = outcome.changed,
            "setBuildingAssist applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_building_assist_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/buyLabor —— 费用不足/手数非法时按参考实现返回空 delta（200）。
    fn buy_labor_response(
        &mut self,
        buy_count: Option<i64>,
        cost_ap: Option<i64>,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::buy_labor(&mut self.player, package, buy_count, cost_ap)
            .map_err(ShardError::from)?;
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            ap_spent = outcome.ap_spent,
            diamond_spent = outcome.diamond_spent,
            labor_gained = outcome.labor_gained,
            labor_value = outcome.labor_value,
            "buyLabor"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::buy_labor_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/setPrivateDormOwner —— 未知宿舍/缺 id 时返回空 delta（200）。
    fn set_private_dorm_owner_response(
        &mut self,
        slot_id: &str,
        char_inst_id: Option<i64>,
    ) -> ShardResult {
        let outcome = dtnext_rules::set_private_dorm_owner(&mut self.player, slot_id, char_inst_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            char_inst_id = char_inst_id,
            changed = outcome.changed,
            reject = ?outcome.reject,
            "setPrivateDormOwner"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_private_dorm_owner_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/cleanRoomSlot —— 未知槽位时返回空 delta（200）。
    fn clean_room_slot_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::clean_room_slot(&mut self.player, package, now, room_slot_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            slot = room_slot_id,
            changed = outcome.changed,
            reject = ?outcome.reject,
            "cleanRoomSlot"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::clean_room_slot_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/settleSale —— 结算每个房间的全部库存订单，响应 {playerDataDelta}。
    fn settle_sale_response(
        &mut self,
        ts: i64,
        room_slot_ids: &[String],
        trading: &TradingConstants,
    ) -> ShardResult {
        {
            let package = self.package.clone();
            dtnext_rules::accrue_trading_with_package(
                &mut self.player,
                trading,
                package.as_deref(),
                ts,
            )
            .map_err(ShardError::from)?;
        }
        let mission_items =
            delivery_mission_items(&mut self.player, room_slot_ids, DeliverySelection::All);
        let outcome = dtnext_rules::settle_sale(&mut self.player, trading, room_slot_ids, ts)
            .map_err(ShardError::from)?;
        if outcome.settled_orders > 0 {
            let package = self.package.clone();
            dtnext_rules::recompute_char_scales_at(&mut self.player, package.as_deref(), ts)
                .map_err(ShardError::from)?;
        }
        dtnext_rules::refresh_trading_timeline(&mut self.player, trading, room_slot_ids, ts)
            .map_err(ShardError::from)?;
        advance_delivery_missions(&mut self.player, self.package.as_deref(), &mission_items)?;
        // 副手报告日聚合：贸易站完成订单数 + 龙门币收益。
        assist_report_add_trading(
            &mut self.player,
            ts,
            assist_report_gold(&outcome.gains),
            outcome.settled_orders as i64,
        );
        tracing::info!(
            rooms = room_slot_ids.len(),
            orders = outcome.settled_orders,
            "settleSale"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::settle_sale_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deliveryOrder —— 交付单笔订单（按 instId，缺省队首），响应 {playerDataDelta}。
    fn delivery_order_response(
        &mut self,
        ts: i64,
        slot_id: &str,
        order_id: Option<i64>,
        trading: &TradingConstants,
    ) -> ShardResult {
        {
            let package = self.package.clone();
            dtnext_rules::accrue_trading_with_package(
                &mut self.player,
                trading,
                package.as_deref(),
                ts,
            )
            .map_err(ShardError::from)?;
        }
        let selection = order_id
            .map(DeliverySelection::Order)
            .unwrap_or(DeliverySelection::First);
        let mission_items =
            delivery_mission_items(&mut self.player, &[slot_id.to_string()], selection);
        let outcome = dtnext_rules::delivery_order(&mut self.player, slot_id, order_id)
            .map_err(ShardError::from)?;
        if outcome.delivered {
            let package = self.package.clone();
            dtnext_rules::recompute_char_scales_at(&mut self.player, package.as_deref(), ts)
                .map_err(ShardError::from)?;
            advance_delivery_missions(&mut self.player, self.package.as_deref(), &mission_items)?;
            // 副手报告日聚合：完成 1 单 + 龙门币收益。
            assist_report_add_trading(&mut self.player, ts, assist_report_gold(&outcome.gains), 1);
        }
        dtnext_rules::refresh_trading_timeline(
            &mut self.player,
            trading,
            &[slot_id.to_string()],
            ts,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            order_id = order_id,
            delivered = outcome.delivered,
            gains = outcome.gains.len(),
            "deliveryOrder"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delivery_order_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deliveryBatchOrder —— 批量交付，响应 {delivered, playerDataDelta}。
    fn delivery_batch_order_response(
        &mut self,
        ts: i64,
        slot_list: &[String],
        trading: &TradingConstants,
    ) -> ShardResult {
        {
            let package = self.package.clone();
            dtnext_rules::accrue_trading_with_package(
                &mut self.player,
                trading,
                package.as_deref(),
                ts,
            )
            .map_err(ShardError::from)?;
        }
        // 规则会清空库存，副手报告需要的完成订单数必须在调用前统计。
        let mission_items =
            delivery_mission_items(&mut self.player, slot_list, DeliverySelection::All);
        let orders = mission_items.len() as i64;
        let delivered =
            dtnext_rules::delivery_batch(&mut self.player, slot_list).map_err(ShardError::from)?;
        if orders > 0 {
            let package = self.package.clone();
            dtnext_rules::recompute_char_scales_at(&mut self.player, package.as_deref(), ts)
                .map_err(ShardError::from)?;
        }
        dtnext_rules::refresh_trading_timeline(&mut self.player, trading, slot_list, ts)
            .map_err(ShardError::from)?;
        advance_delivery_missions(&mut self.player, self.package.as_deref(), &mission_items)?;
        // 副手报告日聚合：本次批量交付完成的订单数 + 龙门币收益。
        if orders > 0 {
            let gold: i64 = delivered
                .values()
                .flatten()
                .map(|bundle| {
                    if bundle.id == "4001" || bundle.ty == "GOLD" {
                        bundle.count.max(0)
                    } else {
                        0
                    }
                })
                .sum();
            assist_report_add_trading(&mut self.player, ts, gold, orders);
        }
        let mut map = serde_json::Map::new();
        for (slot_id, gains) in &delivered {
            let bundles: Vec<serde_json::Value> =
                gains.iter().map(|bundle| bundle.to_json()).collect();
            map.insert(slot_id.clone(), serde_json::Value::Array(bundles));
        }
        let delivered_bytes = serde_json::to_vec(&map).unwrap_or_else(|_| b"{}".to_vec());
        tracing::info!(rooms = slot_list.len(), "deliveryBatchOrder");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delivery_batch_order_body(
                &delivered_bytes,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/accelerateOrder —— 用无人机加速订单，响应 {result, playerDataDelta}。
    ///
    /// 客户端响应类只有 result:int（无自定义内容），这里恒回 0（与服务端权威结果无关）。
    fn accelerate_order_response(
        &mut self,
        ts: i64,
        slot_id: &str,
        order_id: Option<i64>,
        cost: Option<i64>,
        trading: &TradingConstants,
    ) -> ShardResult {
        {
            let package = self.package.clone();
            dtnext_rules::accrue_trading_with_package(
                &mut self.player,
                trading,
                package.as_deref(),
                ts,
            )
            .map_err(ShardError::from)?;
        }
        if let Some(order_id) = order_id {
            let package = self.package.clone();
            let outcome = dtnext_rules::accelerate_order(
                &mut self.player,
                trading,
                slot_id,
                order_id,
                cost,
                ts,
                package.as_deref(),
            )
            .map_err(ShardError::from)?;
            tracing::info!(
                slot = slot_id,
                order_id = order_id,
                applied = outcome.applied,
                drone_cost = outcome.drone_cost,
                "accelerateOrder"
            );
        } else {
            tracing::warn!(
                slot = slot_id,
                "accelerateOrder missing orderId; empty delta"
            );
        }
        dtnext_rules::refresh_trading_timeline(
            &mut self.player,
            trading,
            &[slot_id.to_string()],
            ts,
        )
        .map_err(ShardError::from)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::accelerate_order_body(0, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：会客室/线索 11 个端点（响应形状由契约生成；200 端点带 box/rewards 字段）。
    /// /mission/confirmMission：C# ConfirmMissionResponse 只声明增量信封。
    fn confirm_mission_response(
        &mut self,
        now: i64,
        mission_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务奖励"))?;
        let outcome = dtnext_rules::mission::confirm_mission_v2(&mut self.player, package, now, mission_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            mission = %mission_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "confirmMission"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_mission_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #4：/mission/confirmMissionList 响应（批量领取，items 已按 id 合并）。
    fn confirm_mission_list_response(
        &mut self,
        now: i64,
        mission_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务奖励"))?;
        let outcome =
            dtnext_rules::mission::confirm_mission_list_atomic(&mut self.player, package, now, mission_ids)
                .map_err(ShardError::from)?;
        tracing::info!(
            count = mission_ids.len(),
            items = outcome.items.len(),
            changed = outcome.changed,
            "confirmMissionList"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_mission_list_body(&items, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #4：/mission/autoConfirmMissions 响应（按类型批量领取）。
    fn auto_confirm_missions_response(
        &mut self,
        now: i64,
        mission_type: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务奖励"))?;
        let outcome =
            dtnext_rules::mission::auto_confirm_missions_v2(&mut self.player, package, now, mission_type)
                .map_err(ShardError::from)?;
        tracing::info!(
            mission_type = %mission_type,
            items = outcome.items.len(),
            changed = outcome.changed,
            "autoConfirmMissions"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::auto_confirm_missions_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// /mission/confirmMissionGroup：items 对应 C# MissionGroupRewards（含 charGet）。
    fn confirm_mission_group_response(
        &mut self,
        now: i64,
        group_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务组奖励"))?;
        let outcome = dtnext_rules::mission::confirm_mission_group_v2(&mut self.player, package, now, group_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            group = %group_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "confirmMissionGroup"
        );
        let items = serde_json::to_vec(&outcome.group_rewards)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_mission_group_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #4：/mission/confirmMultiGroupMissionList 响应（先逐条确认任务、再逐组领取，合并 items）。
    fn confirm_multi_group_mission_list_response(
        &mut self,
        now: i64,
        mission_ids: &[String],
        group_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法领取任务组奖励"))?;
        let outcome = dtnext_rules::mission::confirm_multi_group_missions_atomic(
            &mut self.player,
            package,
            now,
            mission_ids,
            group_ids,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            missions = mission_ids.len(),
            groups = group_ids.len(),
            items = outcome.items.len(),
            changed = outcome.changed,
            "confirmMultiGroupMissionList"
        );
        let items = serde_json::to_vec(&outcome.reward_items)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_multi_group_mission_list_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// /mission/exchangeMissionRewards：C# ExchangeMissionRewardsResponse 只声明增量信封。
    fn exchange_mission_rewards_response(
        &mut self,
        now: i64,
        reward_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法兑换任务奖励"))?;
        let outcome =
            dtnext_rules::mission::exchange_mission_rewards_v2(&mut self.player, package, now, reward_id)
                .map_err(ShardError::from)?;
        tracing::info!(
            reward = %reward_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "exchangeMissionRewards"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::exchange_mission_rewards_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/setDefaultSkill 的规则处理（默认技能 / -1 清空）。
    fn set_default_skill_response(
        &mut self,
        char_inst_id: i64,
        default_skill_index: i64,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::set_default_skill(&mut self.player, char_inst_id, default_skill_index)
                .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            default_skill_index,
            changed = outcome.changed,
            "setDefaultSkill"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_default_skill_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/upgradeSkill 的规则处理（逐档累计扣费）。
    fn upgrade_skill_response(
        &mut self,
        char_inst_id: i64,
        target_level: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::upgrade_skill(&mut self.player, package, char_inst_id, target_level)
                .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            target_level,
            changed = outcome.changed,
            "upgradeSkill"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_skill_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/changeCharSkin 的规则处理。
    fn change_char_skin_response(
        &mut self,
        char_inst_id: i64,
        skin_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::change_char_skin(&mut self.player, package, char_inst_id, skin_id)
                .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            skin = %skin_id,
            changed = outcome.changed,
            "changeCharSkin"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_char_skin_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/changeCharTemplate 的规则处理。
    fn change_char_template_response(
        &mut self,
        char_inst_id: i64,
        template_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_char_template(
            &mut self.player,
            package,
            char_inst_id,
            template_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            template = %template_id,
            changed = outcome.changed,
            "changeCharTemplate"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_char_template_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/changeSkinSpState 的规则处理。
    fn change_skin_sp_state_response(
        &mut self,
        skin_id: &str,
        is_special: bool,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::change_skin_sp_state(&mut self.player, package, skin_id, is_special)
                .map_err(ShardError::from)?;
        tracing::info!(
            skin = %skin_id,
            is_special,
            changed = outcome.changed,
            "changeSkinSpState"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_skin_sp_state_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/boostPotential 的规则处理（result 字段 + delta）。
    fn boost_potential_response(
        &mut self,
        char_inst_id: i64,
        item_id: &str,
        target_rank: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::boost_potential(
            &mut self.player,
            package,
            char_inst_id,
            item_id,
            target_rank,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            item = %item_id,
            changed = outcome.changed,
            "boostPotential"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::boost_potential_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/setCharVoiceLan 的规则处理。
    fn set_char_voice_lan_response(&mut self, char_list: &[i64], voice_lan: &str, package: Option<&Package>) -> ShardResult {
        let outcome = dtnext_rules::set_char_voice_lan(&mut self.player, package, char_list, voice_lan)
            .map_err(ShardError::from)?;
        tracing::info!(
            count = char_list.len(),
            voice_lan = %voice_lan,
            changed = outcome.changed,
            "setCharVoiceLan"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_char_voice_lan_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/batchSetCharVoiceLan 的规则处理。
    fn batch_set_char_voice_lan_response(&mut self, voice_lan: &str, package: Option<&Package>) -> ShardResult {
        let outcome = dtnext_rules::batch_set_char_voice_lan(&mut self.player, package, voice_lan)
            .map_err(ShardError::from)?;
        tracing::info!(voice_lan = %voice_lan, changed = outcome.changed, "batchSetCharVoiceLan");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::batch_set_char_voice_lan_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/char/changeMarkStar 的规则处理。
    fn change_mark_star_response(
        &mut self,
        marks: &serde_json::Map<String, serde_json::Value>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::change_mark_star(&mut self.player, marks).map_err(ShardError::from)?;
        tracing::info!(
            count = marks.len(),
            changed = outcome.changed,
            "changeMarkStar"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_mark_star_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/upgradeChar 的规则处理。
    fn upgrade_char_response(
        &mut self,
        char_inst_id: i64,
        exp_mats: &[(String, i64)],
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::upgrade_char(&mut self.player, package, char_inst_id, exp_mats)
            .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            mats = exp_mats.len(),
            changed = outcome.changed,
            "upgradeChar"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/evolveChar 的规则处理。
    fn evolve_char_response(
        &mut self,
        char_inst_id: i64,
        dest_evolve_phase: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::evolve_char(&mut self.player, package, char_inst_id, dest_evolve_phase)
                .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            dest_evolve_phase,
            changed = outcome.changed,
            "evolveChar"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::evolve_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/evolveCharUseItem 的规则处理。
    fn evolve_char_use_item_response(
        &mut self,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::evolve_char_use_item(&mut self.player, package, char_inst_id, item_id, Some(inst_id), now)
                .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, item = %item_id, changed = outcome.changed, "evolveCharUseItem");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::evolve_char_use_item_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/upgradeCharLevelMaxUseItem 的规则处理。
    fn upgrade_char_level_max_use_item_response(
        &mut self,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::upgrade_char_level_max_use_item(
            &mut self.player,
            package,
            char_inst_id,
            item_id,
            Some(inst_id),
            now,
        )
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, item = %item_id, changed = outcome.changed, "upgradeCharLevelMaxUseItem");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_char_level_max_use_item_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/upgradeSpecializedSkillUseItem 的规则处理。
    fn upgrade_specialized_skill_use_item_response(
        &mut self,
        char_inst_id: i64,
        skill_index: i64,
        item_id: &str,
        inst_id: &str,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::upgrade_specialized_skill_use_item(
            &mut self.player,
            package,
            char_inst_id,
            skill_index,
            item_id,
            Some(inst_id),
            now,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            char_inst_id,
            skill_index,
            item = %item_id,
            changed = outcome.changed,
            "upgradeSpecializedSkillUseItem"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_specialized_skill_use_item_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/setEquipment 的规则处理。
    fn set_equipment_response(
        &mut self,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::set_equipment(
            &mut self.player,
            package,
            char_inst_id,
            template_id,
            equip_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, equip = %equip_id, changed = outcome.changed, "setEquipment");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_equipment_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/unlockEquipment 的规则处理。
    fn unlock_equipment_response(
        &mut self,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::unlock_equipment(
            &mut self.player,
            package,
            char_inst_id,
            template_id,
            equip_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, equip = %equip_id, changed = outcome.changed, "unlockEquipment");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::unlock_equipment_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #6：/charBuild/upgradeEquipment 的规则处理。
    fn upgrade_equipment_response(
        &mut self,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        target_level: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::upgrade_equipment(
            &mut self.player,
            package,
            char_inst_id,
            template_id,
            equip_id,
            target_level,
        )
        .map_err(ShardError::from)?;
        tracing::info!(char_inst_id, equip = %equip_id, target_level, changed = outcome.changed, "upgradeEquipment");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_equipment_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }
    /// 模块 #7：/homeTheme/change 的规则处理。
    fn set_home_theme_response(
        &mut self,
        theme_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed = dtnext_rules::set_home_theme(&mut self.player, package, theme_id)
            .map_err(ShardError::from)?;
        tracing::info!(theme = %theme_id, changed, "homeThemeChange");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::home_theme_change_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/background/setBackground 的规则处理。
    fn set_background_response(&mut self, bg_id: &str, package: Option<&Package>) -> ShardResult {
        let changed = dtnext_rules::set_background(&mut self.player, package, bg_id)
            .map_err(ShardError::from)?;
        tracing::info!(background = %bg_id, changed, "setBackground");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_background_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/setting/perf/setLowPower 的规则处理。
    fn set_low_power_response(&mut self, new_value: i64) -> ShardResult {
        let changed =
            dtnext_rules::set_low_power(&mut self.player, new_value).map_err(ShardError::from)?;
        tracing::info!(new_value, changed, "setLowPower");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_low_power_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/npcAudio/changeLan 的规则处理（未知干员回 result:1）。
    fn npc_audio_change_lan_response(
        &mut self,
        char_id: &str,
        voice_lan: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::npc_audio_change_lan(&mut self.player, package, char_id, voice_lan)
                .map_err(ShardError::from)?;
        tracing::info!(char_id = %char_id, voice_lan = %voice_lan, result = outcome.result, changed = outcome.changed, "npcAudioChangeLan");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::npc_audio_change_lan_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #7：/charRotation/setCurrent 的规则处理。
    fn char_rotation_set_current_response(
        &mut self,
        preset_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed =
            dtnext_rules::set_current(&mut self.player, package, preset_id).map_err(ShardError::from)?;
        tracing::info!(inst_id = %preset_id, changed, "charRotationSetCurrent");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_set_current_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/charRotation/createPreset 的规则处理（回新 instId）。
    fn char_rotation_create_preset_response(&mut self, package: Option<&Package>) -> ShardResult {
        let inst_id =
            dtnext_rules::create_preset(&mut self.player, package).map_err(ShardError::from)?;
        tracing::info!(inst_id = %inst_id, "charRotationCreatePreset");
        let part = self.take_delta_part();
        let inst_bytes = serde_json::to_vec(&inst_id).unwrap_or_default();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_create_preset_body(
                &inst_bytes,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #7：/charRotation/deletePreset 的规则处理。
    fn char_rotation_delete_preset_response(&mut self, preset_id: &str) -> ShardResult {
        let changed =
            dtnext_rules::delete_preset(&mut self.player, preset_id).map_err(ShardError::from)?;
        tracing::info!(inst_id = %preset_id, changed, "charRotationDeletePreset");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_delete_preset_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #7：/charRotation/updatePreset 的规则处理。
    fn char_rotation_update_preset_response(
        &mut self,
        preset_id: &str,
        flag: i64,
        data: &serde_json::Value,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::update_preset(&mut self.player, package, preset_id, flag, data)
                .map_err(ShardError::from)?;
        tracing::info!(inst_id = %preset_id, changed = outcome.changed, result = outcome.result, "charRotationUpdatePreset");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_rotation_update_preset_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #6：邮件附件发放的规则处理；按 all 拼 receiveMail/receiveAllMail 的完整响应体。
    fn mail_grant_items_response(
        &mut self,
        now: i64,
        items: &[dtnext_rules::RewardBundle],
        all: bool,
    ) -> ShardResult {
        let mut prepared = self.player.fork();
        let granted =
            dtnext_rules::grant_rewards(&mut prepared, self.package.as_deref(), now, items)
                .map_err(ShardError::from)?;
        tracing::info!(items = granted.len(), all, "mailGrantItems");
        let items = Self::granted_items_json(&granted)?;
        self.player = prepared;
        let part = self.take_delta_part();
        let bytes = if all {
            response::receive_all_mail_body(&items, part.as_bytes())
        } else {
            response::receive_mail_body(0, &items, part.as_bytes())
        };
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/lockChar 的校验（空操作，恒空增量）。
    fn lock_char_response(&mut self, char_inst_ids: &[i64]) -> ShardResult {
        dtnext_rules::validate_char_instances(&mut self.player, char_inst_ids)
            .map_err(ShardError::from)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::lock_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #5：/charBuild/sellChar 的校验（空操作，恒空增量）。
    fn sell_char_response(&mut self, char_inst_ids: &[i64]) -> ShardResult {
        dtnext_rules::validate_char_instances(&mut self.player, char_inst_ids)
            .map_err(ShardError::from)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::sell_char_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #9：/reslock/* 的规则处理（四方向共用一个响应形状：仅 delta）。
    fn reslock_response(
        &mut self,
        kind: dtnext_rules::ReslockKind,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let moved =
            dtnext_rules::apply_reslock(&mut self.player, package, kind, item_id, inst_id, count, now)
                .map_err(ShardError::from)?;
        tracing::info!(op = kind.wire(), item_id, count = moved, "reslock");
        let part = self.take_delta_part();
        let bytes = match kind {
            dtnext_rules::ReslockKind::LockInventory => {
                response::reslock_lock_inventory_body(part.as_bytes())
            }
            dtnext_rules::ReslockKind::UnlockInventory => {
                response::reslock_unlock_inventory_body(part.as_bytes())
            }
            dtnext_rules::ReslockKind::LockConsumable => {
                response::reslock_lock_consumable_body(part.as_bytes())
            }
            dtnext_rules::ReslockKind::UnlockConsumable => {
                response::reslock_unlock_consumable_body(part.as_bytes())
            }
        };
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 模块 #9：/medal/rewardMedal 的规则处理（items + delta）。
    fn medal_reward_response(
        &mut self,
        now: i64,
        medal_id: &str,
        group: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验勋章"))?;
        let outcome = dtnext_rules::medal::reward_medal_v2(&mut self.player, package, now, medal_id, group)
            .map_err(ShardError::from)?;
        tracing::info!(
            medal_id,
            items = outcome.items.len(),
            finished = outcome.finished,
            "rewardMedal"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        // 领取生效时随响应下发 medalFinish（官方信封的通用 pushMessage 通道，
        // 客户端据此刷新勋章界面；参考实现 medal.ts rewardMedal 同款）。
        let push = if outcome.finished {
            serde_json::to_vec(
                &serde_json::json!([{ "path": "medalFinish", "payload": { "idList": [medal_id] } }]),
            )
            .unwrap_or_else(|_| b"[]".to_vec())
        } else {
            b"[]".to_vec()
        };
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::medal_reward_medal_body(
                &items,
                &push,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #9：/medal/setCustomData 的规则处理（仅 delta）。
    fn medal_set_custom_data_response(
        &mut self,
        index: Option<&str>,
        data: &serde_json::Value,
    ) -> ShardResult {
        let changed = dtnext_rules::medal::set_custom_data_v2(&mut self.player, index, data)
            .map_err(ShardError::from)?;
        tracing::info!(changed, "setMedalCustomData");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::medal_set_custom_data_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #9：/businessCard/editNameCard 的规则处理（仅 delta）。
    fn edit_name_card_response(
        &mut self,
        flag: i64,
        content: &serde_json::Value,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed = dtnext_rules::edit_name_card(&mut self.player, package, flag, content)
            .map_err(ShardError::from)?;
        tracing::info!(flag, changed, "editNameCard");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::business_card_edit_name_card_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #9：/user/checkIn 的规则处理（签到奖励 + 订阅奖励 + delta）。
    fn check_in_response(&mut self, now: i64, package: Option<&Package>) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法结算签到"))?;
        let outcome =
            dtnext_rules::check_in(&mut self.player, package, now).map_err(ShardError::from)?;
        tracing::info!(
            sign_in = outcome.sign_in.len(),
            subscription = outcome.subscription.len(),
            changed = outcome.changed,
            "checkIn"
        );
        // 勋章 TotalCheckinCount 只统计真实签到成功（subscriber 奖励不算）；
        // 与 WAL 重放同口径，保证重启后计数不漂移。
        if !outcome.sign_in.is_empty() {
            dtnext_rules::record_checkin(&mut self.player);
            dtnext_rules::medal_progress::settle_event_counter_medals(
                &mut self.player,
                package,
                now,
                "TotalCheckinCount",
            )
            .map_err(ShardError::from)?;
        }
        let sign_in = Self::granted_items_json(&outcome.sign_in)?;
        let subscription = Self::granted_items_json(&outcome.subscription)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::user_check_in_body(
                &sign_in,
                &subscription,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #9：/user/recvLongTermCheckInReward 的规则处理（一次性奖励 + 领取记录）。
    fn long_term_check_in_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理累计签到领奖"))?;
        let items =
            dtnext_rules::long_term_check_in_reward(&mut self.player, package, now, group_id)
                .map_err(ShardError::from)?;
        tracing::info!(group_id, rewards = items.len(), "recvLongTermCheckInReward");
        let rewards = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::user_recv_long_term_check_in_reward_body(
                &rewards,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #9：/user/receiveTeamCollectionReward 的规则处理（items + delta）。
    fn team_collection_reward_response(
        &mut self,
        now: i64,
        reward_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验团队收集奖励"))?;
        let items = dtnext_rules::team_collection_reward(&mut self.player, package, now, reward_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            reward_id,
            items = items.len(),
            "receiveTeamCollectionReward"
        );
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::user_receive_team_collection_reward_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/markStoryAcceKnown 的规则处理（只回增量）。
    fn story_review_mark_acce_known_response(&mut self) -> ShardResult {
        let changed =
            dtnext_rules::mark_story_acce_known(&mut self.player).map_err(ShardError::from)?;
        tracing::info!(changed, "markStoryAcceKnown");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_mark_acce_known_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/readStory 的规则处理（readCount + delta）。
    fn story_review_read_response(
        &mut self,
        now: i64,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let read_count = dtnext_rules::read_story(&mut self.player, package, now, story_id)
            .map_err(ShardError::from)?;
        tracing::info!(story_id, read_count, "readStory");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_read_story_body(
                read_count.unwrap_or(0),
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/unlockStoryByCoin 的规则处理（unlockTs + delta）。
    fn story_review_unlock_response(
        &mut self,
        now: i64,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let unlock_ts =
            dtnext_rules::unlock_story_by_coin(&mut self.player, package, now, story_id)
                .map_err(ShardError::from)?;
        tracing::info!(story_id, unlock_ts, "unlockStoryByCoin");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_unlock_story_by_coin_body(
                unlock_ts.unwrap_or(0),
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/rewardGroup 的规则处理（items + delta）。
    fn story_review_reward_group_response(
        &mut self,
        now: i64,
        group_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let items = dtnext_rules::reward_group(&mut self.player, package, now, group_id)
            .map_err(ShardError::from)?;
        tracing::info!(group_id, items = items.len(), "rewardGroup");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_reward_group_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/storyreview/trailReward 的规则处理（items + delta）。
    fn story_review_trail_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let items =
            dtnext_rules::trail_reward(&mut self.player, package, now, group_id, reward_ids)
                .map_err(ShardError::from)?;
        tracing::info!(group_id, items = items.len(), "trailReward");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::storyreview_trail_reward_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #10：/story/finishStory 的内容包奖励、引导进度与 delta。
    fn finish_story_response(&mut self, now: i64, story_id: &str, package: Option<&Package>) -> ShardResult {
        let items = dtnext_rules::finish_story(&mut self.player, package, now, story_id)
            .map_err(ShardError::from)?;
        tracing::info!(story_id, items = items.len(), "finishStory");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::story_finish_story_body(&items, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #11：/charBuild/getSpCharMissionReward 的规则处理（items + delta）。
    fn sp_char_mission_reward_response(
        &mut self,
        now: i64,
        char_id: &str,
        mission_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法领取异格干员任务奖励"))?;
        let outcome = dtnext_rules::get_sp_char_mission_reward(
            &mut self.player,
            package,
            now,
            char_id,
            mission_id,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            char_id,
            mission_id,
            items = outcome.items.len(),
            changed = outcome.changed,
            "getSpCharMissionReward"
        );
        let items = Self::granted_items_json(&outcome.items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_build_get_sp_char_mission_reward_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #11：/charBuild/addonStory/unlock 的规则处理（rewards 恒 null + pushMessage + delta）。
    fn addon_story_unlock_response(
        &mut self,
        now: i64,
        char_id: &str,
        story_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法解锁密录"))?;
        let medals =
            dtnext_rules::addon_story_unlock(&mut self.player, package, now, char_id, story_id)
                .map_err(ShardError::from)?;
        tracing::info!(char_id, story_id, medals = ?medals, "addonStoryUnlock");
        let push = if medals.is_empty() {
            b"[]".to_vec()
        } else {
            serde_json::to_vec(
                &serde_json::json!([{ "path": "medalFinish", "payload": { "idList": medals } }]),
            )
            .unwrap_or_else(|_| b"[]".to_vec())
        };
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::char_build_addon_story_unlock_body(
                b"null",
                &push,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/squadFormation 的规则处理（编队槽位覆盖）。
    fn squad_formation_response(
        &mut self,
        squad_id: i64,
        slots: &serde_json::Value,
    ) -> ShardResult {
        let package = self.package.clone();
        let changed =
            dtnext_rules::squad_formation(&mut self.player, package.as_deref(), squad_id, slots)
                .map_err(ShardError::from)?;
        tracing::info!(squad_id, changed, "squadFormation");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_squad_formation_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/changeSquadName 的规则处理。
    fn change_squad_name_response(&mut self, squad_id: i64, name: &str) -> ShardResult {
        let package = self.package.clone();
        let changed =
            dtnext_rules::change_squad_name(&mut self.player, package.as_deref(), squad_id, name)
                .map_err(ShardError::from)?;
        tracing::info!(squad_id, changed, "changeSquadName");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_change_squad_name_body(b"0", part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/unlockHideStage 的规则处理（未知关卡 400）。
    fn unlock_hide_stage_response(
        &mut self,
        stage_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let changed = dtnext_rules::unlock_hide_stage(&mut self.player, package, stage_id)
            .map_err(ShardError::from)?;
        tracing::info!(stage_id, changed, "unlockHideStage");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_unlock_hide_stage_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/editStageSixStarTag 的规则处理（六星词条保存）。
    fn edit_stage_six_star_tag_response(
        &mut self,
        stage_id: &str,
        selected: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法校验六星关卡"))?;
        dtnext_rules::edit_stage_six_star_tag(&mut self.player, package, stage_id, selected)
            .map_err(ShardError::from)?;
        tracing::info!(stage_id, runes = selected.len(), "editStageSixStarTag");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_edit_stage_six_star_tag_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/confirmSixStarReward 的规则处理（里程碑发奖 + 解锁关卡）。
    fn confirm_six_star_reward_response(
        &mut self,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理六星里程碑"))?;
        let items = dtnext_rules::confirm_six_star_reward(
            &mut self.player,
            package,
            now,
            group_id,
            reward_ids,
        )
        .map_err(ShardError::from)?;
        tracing::info!(group_id, rewards = items.len(), "confirmSixStarReward");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_confirm_six_star_reward_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/finishStoryStage 的规则处理（首通奖励 + result）。
    fn finish_story_stage_response(
        &mut self,
        now: i64,
        stage_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::finish_story_stage(&mut self.player, package, now, stage_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            stage_id,
            result = outcome.result,
            rewards = outcome.rewards.len(),
            changed = outcome.changed,
            "finishStoryStage"
        );
        let rewards = Self::granted_items_json(&outcome.rewards)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_finish_story_stage_body(
                &rewards,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/getMainlineCache 的规则处理（发缓存奖励并清空）。
    fn get_mainline_cache_response(&mut self, now: i64, package: Option<&Package>) -> ShardResult {
        let items = dtnext_rules::mainline_cache(&mut self.player, package, now)
            .map_err(ShardError::from)?;
        tracing::info!(items = items.len(), "getMainlineCache");
        let items = Self::granted_items_json(&items)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_get_mainline_cache_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/getCowLevelReward 的规则处理（幂等：已领不再发）。
    fn get_cow_level_reward_response(
        &mut self,
        now: i64,
        stage_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let rewards = dtnext_rules::cow_level_reward(&mut self.player, package, now, stage_id)
            .map_err(ShardError::from)?;
        tracing::info!(stage_id, rewards = rewards.len(), "getCowLevelReward");
        let rewards = Self::granted_items_json(&rewards)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_get_cow_level_reward_body(
                &rewards,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #8：/quest/getMainlineRecordRewards，按绑定关卡发奖并保留实际 ItemGet.charGet。
    fn get_mainline_record_rewards_response(
        &mut self,
        now: i64,
        stage_ids: &[String],
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::mainline_record_rewards(&mut self.player, package, now, stage_ids)
                .map_err(ShardError::from)?;
        tracing::info!(items = outcome.items.len(), "getMainlineRecordRewards");
        let items = serde_json::to_vec(&outcome.reward_items)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::quest_get_mainline_record_rewards_body(
                &items,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }
    /// 模块 #2：/building/visitBuilding 的规则处理（返回完整响应体）。
    fn visit_building_response(
        &mut self,
        now: i64,
        friend_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::visit_building(&mut self.player, package, now, friend_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            credited = outcome.credited,
            social_point = outcome.social_point,
            "visitBuilding"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::visit_building_body(part.as_bytes())),
            gzip: false,
        })
    }

    fn clue_response(
        &mut self,
        now: i64,
        op: &ClueOp,
        clue: &ClueConstants,
        package: Option<&Package>,
    ) -> ShardResult {
        match op {
            ClueOp::Daily => {
                let outcome = dtnext_rules::get_daily_clue(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    granted = outcome.granted,
                    faction = %outcome.faction,
                    clue = %outcome.clue_id,
                    social_point = outcome.social_point,
                    "getDailyClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_daily_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Send { clue_id, friend_id } => {
                let package = self.package.clone();
                let outcome = dtnext_rules::send_clue(
                    &mut self.player,
                    clue,
                    package.as_deref(),
                    clue_id,
                    friend_id,
                    now,
                )
                .map_err(ShardError::from)?;
                tracing::info!(
                    sent = outcome.sent,
                    clue = %outcome.clue_id,
                    social_point = outcome.social_point,
                    "sendClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::send_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::SendAuto => {
                let outcome = dtnext_rules::send_clue_auto(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                tracing::info!(sent = outcome.sent, clue = %outcome.clue_id, "sendClueAuto");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::send_clue_auto_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Receive { clue_ids } => {
                let outcome = dtnext_rules::receive_clue_to_stock(&mut self.player, clue, clue_ids)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    received = outcome.received,
                    social_point = outcome.social_point,
                    "receiveClueToStock"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::receive_clue_to_stock_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::PutBoard { clue_id } => {
                let outcome = dtnext_rules::put_clue_to_the_board(&mut self.player, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(placed = outcome.count, "putClueToTheBoard");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::put_clue_to_the_board_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::PutBoardAuto => {
                let outcome = dtnext_rules::put_clue_to_the_board_auto(&mut self.player)
                    .map_err(ShardError::from)?;
                tracing::info!(placed = outcome.count, "putClueToTheBoardAuto");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::put_clue_to_the_board_auto_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::TakeBoard { ty } => {
                let outcome = dtnext_rules::take_clue_from_board(&mut self.player, ty)
                    .map_err(ShardError::from)?;
                tracing::info!(changed = outcome.changed, board = %ty, "takeClueFromBoard");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::take_clue_from_board_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::DeleteOwn { clue_id } => {
                let outcome = dtnext_rules::delete_own_clue(&mut self.player, clue, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    deleted = outcome.deleted,
                    social_point = outcome.social_point,
                    "deleteOwnClue"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::delete_own_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::DeleteReceive { clue_id } => {
                let outcome = dtnext_rules::delete_receive_clue(&mut self.player, clue_id)
                    .map_err(ShardError::from)?;
                tracing::info!(deleted = outcome.deleted, "deleteReceiveClue");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::delete_receive_clue_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::Box => {
                let outcome = dtnext_rules::get_clue_box(&mut self.player, clue, now)
                    .map_err(ShardError::from)?;
                let boxed = serde_json::to_vec(&outcome.boxed).unwrap_or_else(|_| b"[]".to_vec());
                tracing::info!(
                    clues = outcome.boxed.len(),
                    purged = outcome.purged,
                    "getClueBox"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_clue_box_body(&boxed, part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::MeetingReward => {
                let outcome = dtnext_rules::get_meetingroom_reward(&mut self.player)
                    .map_err(ShardError::from)?;
                let rewards = if outcome.granted > 0 {
                    serde_json::to_vec(&serde_json::json!([{
                        "id": "SOCIAL_PT",
                        "type": "SOCIAL_PT",
                        "count": outcome.granted,
                    }]))
                    .unwrap_or_else(|_| b"[]".to_vec())
                } else {
                    b"[]".to_vec()
                };
                tracing::info!(granted = outcome.granted, "getMeetingroomReward");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_meetingroom_reward_body(
                        &rewards,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::BoardContent => {
                let board = dtnext_rules::get_message_board_content(&mut self.player, now)
                    .map_err(ShardError::from)?;
                tracing::info!(
                    weekly_visit = board.weekly_visit,
                    last_week_visit = board.last_week_visit,
                    last_week_sp_reward = board.last_week_sp_reward,
                    "getMessageBoardContent"
                );
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::get_message_board_content_body(
                        b"[]",
                        b"[]",
                        0,
                        board.weekly_visit,
                        board.last_week_visit,
                        board.last_week_sp_reward,
                        board.last_show_ts,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::ConfirmBoardReward => {
                let outcome = dtnext_rules::confirm_message_board_reward(&mut self.player, now)
                    .map_err(ShardError::from)?;
                let reward = if outcome.reward > 0 {
                    serde_json::to_vec(&serde_json::json!([{
                        "id": "SOCIAL_PT",
                        "type": "SOCIAL_PT",
                        "count": outcome.reward,
                    }]))
                    .unwrap_or_else(|_| b"[]".to_vec())
                } else {
                    b"[]".to_vec()
                };
                tracing::info!(reward = outcome.reward, "confirmMessageBoardReward");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::confirm_message_board_reward_body(
                        &reward,
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            }
            ClueOp::StartInfoShare => {
                dtnext_rules::start_info_share(&mut self.player, package, now)
                    .map_err(ShardError::from)?;
                tracing::info!("startInfoShare");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::start_info_share_body(part.as_bytes())),
                    gzip: false,
                })
            }
            ClueOp::InfoShareReward { friend_count } => {
                // 访客列表由 reactor 侧（好友图）拼；这里只回 delta 内层片段。
                let outcome = dtnext_rules::get_info_share_reward(
                    &mut self.player,
                    package,
                    now,
                    *friend_count,
                )
                .map_err(ShardError::from)?;
                tracing::info!(
                    friend_count = outcome.friend_count,
                    credit_per_visit = outcome.credit_per_visit,
                    search_credit = outcome.search_credit,
                    "getInfoShareReward"
                );
                Ok(ShardReply {
                    bytes: Bytes::from(self.take_delta_part()),
                    gzip: false,
                })
            }
        }
    }

    /// 模块 #2：/building/changeManufactureSolution →
    /// 先结算当前方案已产出，再切到目标配方；响应 {"change":false,<delta inner>}（对齐参考实现 res.send({change, ...player.delta})）。
    fn change_manufacture_solution_response(
        &mut self,
        formulas: &HashMap<String, dtnext_rules::ManufactFormula>,
        room_slot_id: &str,
        target_formula_id: &str,
        solution_count: i64,
        input_capacity: i64,
        ts: i64,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::change_manufacture_solution(
            &mut self.player,
            formulas,
            room_slot_id,
            target_formula_id,
            solution_count,
            input_capacity,
            ts,
        )?;
        tracing::info!(
            room = room_slot_id,
            target = target_formula_id,
            found = outcome.found,
            accepted = outcome.accepted,
            settled = outcome.settled,
            "changeManufactureSolution applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_manufacture_solution_body(
                false,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/upgradeRoom → 升级房间，响应 {playerDataDelta}。
    fn upgrade_room_response(
        &mut self,
        room_slot_id: &str,
        target_level: i64,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::upgrade_room(&mut self.player, package, room_slot_id, target_level)?;
        if let Some(reject) = outcome.reject.as_ref() {
            tracing::warn!(
                slot = room_slot_id,
                target = target_level,
                reject = ?reject,
                "upgradeRoom rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/completeUpgradeRoom → 完成建造/升级，响应 {playerDataDelta}（HTTP 202）。
    fn complete_upgrade_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::construction::complete_upgrade_room_targeted(&mut self.player, package, room_slot_id, target_level, now)?;
        tracing::info!(
            completed = outcome.completed.len(),
            event_building = outcome.event_building,
            "completeUpgradeRoom applied"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::complete_upgrade_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/degradeRoom → 降级房间，响应 {playerDataDelta}。
    fn degrade_room_response(
        &mut self,
        room_slot_id: &str,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome = dtnext_rules::degrade_room(&mut self.player, package, room_slot_id)?;
        if let Some(reject) = outcome.reject.as_ref() {
            tracing::warn!(
                slot = room_slot_id,
                reject = ?reject,
                "degradeRoom rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::degrade_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/buildRoom → 建造房间，响应 {playerDataDelta}。
    fn build_room_response(
        &mut self,
        now: i64,
        room_slot_id: &str,
        room_id: &str,
        package: Option<&Package>,
    ) -> std::result::Result<ShardReply, RuleError> {
        let outcome =
            dtnext_rules::build_room(&mut self.player, package, room_slot_id, room_id, now)?;
        if let Some(reject) = outcome.reject.as_ref() {
            tracing::warn!(
                slot = room_slot_id,
                room = room_id,
                reject = ?reject,
                "buildRoom rejected; returning empty delta"
            );
        }
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::build_room_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #1：使用物品 → 校验/扣减/发放，响应带 items + 本次 delta。
    fn use_item_response(
        &mut self,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> ShardResult {
        let package = self
            .package
            .clone()
            .ok_or_else(|| ShardError::unavailable("内容包未加载"))?;
        let req = dtnext_rules::UseItemRequest {
            item_id: item_id.to_string(),
            inst_id: inst_id.map(str::to_string),
            count,
        };
        let outcome = dtnext_rules::use_item(&package, &mut self.player, now, &req)?;

        // 响应形状对齐旧实现：{items:[ItemBundle...], playerDataDelta:{modified,deleted}}
        let mut items = String::with_capacity(8 + outcome.items.len() * 48);
        items.push('[');
        for (index, item) in outcome.items.iter().enumerate() {
            if index > 0 {
                items.push(',');
            }
            items.push_str(&item.to_json().to_string());
        }
        items.push(']');
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::use_item_body(items.as_bytes(), part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/gainIntimacy。
    fn gain_intimacy_response(
        &mut self,
        basic_favor_per_day: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::intimacy::consume_intimacy(&mut self.player, char_inst_id, basic_favor_per_day)
                .map_err(anyhow_to_shard)?;
        if outcome.applied {
            if let Some(package) = self.package.clone() {
                dtnext_rules::mission_on_gain_intimacy(&mut self.player, &package, 1)
                    .map_err(ShardError::from)?;
            }
        }
        tracing::info!(
            applied = outcome.applied,
            char = char_inst_id,
            favor = outcome.favor,
            gain = outcome.gain,
            "gainIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_intimacy_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/gainAllIntimacy。
    fn gain_all_intimacy_response(&mut self, basic_favor_per_day: i64) -> ShardResult {
        let outcome = dtnext_rules::intimacy::consume_all_intimacy(&mut self.player, basic_favor_per_day)
            .map_err(anyhow_to_shard)?;
        if let Some(package) = self.package.clone() {
            dtnext_rules::mission_on_gain_intimacy(
                &mut self.player,
                &package,
                outcome.normal.saturating_add(outcome.assist).saturating_add(outcome.private_related),
            )
            .map_err(ShardError::from)?;
        }
        tracing::info!(
            normal = outcome.normal,
            assist = outcome.assist,
            "gainAllIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_all_intimacy_body(
                outcome.normal,
                outcome.assist,
                outcome.private_related,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/gainAssistIntimacy。
    fn gain_assist_intimacy_response(&mut self, max_favor: i64, char_inst_id: i64) -> ShardResult {
        let outcome = dtnext_rules::intimacy::consume_assist_intimacy_for(&mut self.player, char_inst_id, max_favor)
            .map_err(anyhow_to_shard)?;
        if let Some(package) = self.package.clone() {
            dtnext_rules::mission_on_gain_intimacy(&mut self.player, &package, outcome.assist)
                .map_err(ShardError::from)?;
        }
        tracing::info!(char = char_inst_id, assist = outcome.assist, "gainAssistIntimacy");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::gain_assist_intimacy_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/confirmPrivateDormIntimacy（抬到上限）。
    fn confirm_private_dorm_intimacy_response(
        &mut self,
        char_inst_id: i64,
        max_favor: i64,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::intimacy::consume_private_dorm_intimacy(&mut self.player, char_inst_id, max_favor)
                .map_err(anyhow_to_shard)?;
        tracing::info!(
            applied = outcome.applied,
            char = char_inst_id,
            favor = outcome.favor,
            "confirmPrivateDormIntimacy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::confirm_private_dorm_intimacy_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #2：/building/getAssistReport（自身基建最近 4 个游戏日的副手报告）。
    ///
    /// 时间桶对齐官服抓包（tmp/off2/…/assistReport.json）：当天 04:00 日界起，连续 -1/-2/-3 天。
    /// 官服实测报告日内冻结：日内结算只累计进 `cur`，读端返回的都是**已结束**游戏日的桶
    /// （`boundary(now)` = 刚结束那一天的桶）。制造 `itemId→{count,time}`（time 为累计生产秒）、
    /// 贸易 `4001→{count,order}`、副手 `favorChange:[before,after]`；缺桶返回空对象/空数组（不伪造历史）。
    fn get_assist_report_response(&mut self, now: i64) -> ShardResult {
        // 官服 assistReport 的 favorChange 上限即 FavorTable.maxFavor（25570）。
        let reports = assist_report_read(&mut self.player, now, dtnext_rules::DEFAULT_MAX_FAVOR);
        let reports = serde_json::to_vec(&reports).unwrap_or_else(|_| b"[]".to_vec());
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::get_assist_report_body(&reports, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/getThumbnailUrl（无缩略图 → 空数组）。
    fn get_thumbnail_url_response(&mut self) -> ShardResult {
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::get_thumbnail_url_body(b"[]", part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/upgradeDiyLevel（刷 event.building，不扣费）。
    fn upgrade_diy_level_response(&mut self, now: i64) -> ShardResult {
        let outcome =
            dtnext_rules::upgrade_diy_level(&mut self.player, now).map_err(anyhow_to_shard)?;
        tracing::info!(
            changed = outcome.changed,
            event_building = outcome.event_building,
            "upgradeDiyLevel"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_diy_level_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeStrategy。
    fn change_strategy_response(&mut self, slot_id: &str, strategy: &str) -> ShardResult {
        let outcome = dtnext_rules::change_strategy(&mut self.player, slot_id, strategy)
            .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            found = outcome.room_found,
            changed = outcome.changed,
            "changeStrategy"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_strategy_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeSaleSolution（O_DIAMOND 站级门控）。
    fn change_sale_solution_response(
        &mut self,
        slot_id: &str,
        strategy: Option<&str>,
        stock_limit: Option<i64>,
        trading: &TradingConstants,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_sale_solution(
            &mut self.player,
            trading,
            slot_id,
            strategy,
            stock_limit,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            locked = outcome.strategy_locked,
            changed = outcome.changed,
            "changeSaleSolution"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_sale_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/deleteOrder。
    fn delete_order_response(
        &mut self,
        ts: i64,
        slot_id: &str,
        order_id: i64,
        trading: &TradingConstants,
    ) -> ShardResult {
        dtnext_rules::accrue_trading_with_package(
            &mut self.player,
            trading,
            self.package.as_deref(),
            ts,
        )
        .map_err(ShardError::from)?;
        let outcome = dtnext_rules::delete_order(&mut self.player, slot_id, order_id)
            .map_err(ShardError::from)?;
        dtnext_rules::refresh_trading_timeline(
            &mut self.player,
            trading,
            &[slot_id.to_string()],
            ts,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            slot = slot_id,
            order = order_id,
            removed = outcome.removed,
            remaining = outcome.remaining,
            "deleteOrder"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::delete_order_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/workshopDecomposition。
    fn workshop_decomposition_response(
        &mut self,
        furni_id: &str,
        times: i64,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let outcome =
            dtnext_rules::decompose_furniture(&mut self.player, furniture, furni_id, times)
                .map_err(anyhow_to_shard)?;
        tracing::info!(
            furni = furni_id,
            times,
            applied = outcome.applied,
            product = %outcome.product_id,
            count = outcome.product_count,
            "workshopDecomposition"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::workshop_decomposition_body(part.as_bytes())),
            gzip: false,
        })
    }
    /// 模块 #2：/building/changePresetName。
    fn change_preset_name_response(
        &mut self,
        slot_id: Option<&str>,
        name: Option<&str>,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_preset_name(&mut self.player, slot_id, name)
            .map_err(anyhow_to_shard)?;
        tracing::info!(
            slot = outcome.slot_id,
            name = outcome.name,
            applied = outcome.applied,
            "changePresetName"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_preset_name_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/saveDiyPresetSolution。
    fn save_diy_preset_solution_response(
        &mut self,
        name: Option<&str>,
        solution_id: Option<i64>,
        solution: &serde_json::Value,
        furniture: &FurnitureIndex,
    ) -> ShardResult {
        let outcome = dtnext_rules::save_diy_preset_solution(
            &mut self.player,
            furniture,
            name,
            solution_id,
            solution,
        )
        .map_err(anyhow_to_shard)?;
        tracing::info!(
            key = outcome.key,
            applied = outcome.applied,
            unknown = outcome.unknown_furniture.len(),
            invalid = outcome.invalid,
            "saveDiyPresetSolution"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::save_diy_preset_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/changeDiySolution。
    fn change_diy_solution_response(
        &mut self,
        room_slot_id: &str,
        solution: &serde_json::Value,
        furniture: &FurnitureIndex,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::change_diy_solution(
            &mut self.player,
            furniture,
            room_slot_id,
            solution,
            package,
        )
        .map_err(anyhow_to_shard)?;
        tracing::info!(
            slot = outcome.slot_id,
            applied = outcome.applied,
            comfort = outcome.comfort,
            "changeDiySolution"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_diy_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/editLockQueue。
    fn edit_lock_queue_response(
        &mut self,
        lock_pos: Option<&serde_json::Value>,
        slot_id: Option<&str>,
        locked: Option<bool>,
    ) -> ShardResult {
        let outcome = dtnext_rules::edit_lock_queue(&mut self.player, lock_pos, slot_id, locked)
            .map_err(anyhow_to_shard)?;
        tracing::info!(
            applied = outcome.applied,
            updated = outcome.updated,
            "editLockQueue"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::edit_lock_queue_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/accelerateSolution。
    fn accelerate_solution_response(
        &mut self,
        now: i64,
        slot_id: &str,
        cost: Option<i64>,
        formula: Option<&ManufactFormula>,
        reduce_time_unit: i64,
    ) -> ShardResult {
        let outcome = match formula {
            Some(formula) => dtnext_rules::accelerate_solution_with(
                &mut self.player,
                formula,
                slot_id,
                cost,
                reduce_time_unit,
                now,
            ),
            None => Ok(dtnext_rules::AccelerateSolutionOutcome {
                slot_id: slot_id.to_string(),
                ..dtnext_rules::AccelerateSolutionOutcome::default()
            }),
        }
        .map_err(ShardError::from)?;
        tracing::info!(
            slot = outcome.slot_id,
            applied = outcome.applied,
            drones = outcome.drone_cost,
            produced = outcome.produced,
            remain = outcome.remain,
            "accelerateSolution"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::accelerate_solution_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/upgradeSpecialization（规则拒绝时返回空 delta，状态不变）。
    fn upgrade_specialization_response(
        &mut self,
        now: i64,
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        instant: bool,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = match package {
            Some(package) => {
                let request = dtnext_rules::UpgradeRequest {
                    char_inst_id,
                    skill_index,
                    target_level: None,
                };
                dtnext_rules::upgrade_specialization(
                    &mut self.player,
                    package,
                    now,
                    &request,
                    instant,
                )
                .map_err(ShardError::from)?
            }
            None => dtnext_rules::SpecUpgradeOutcome {
                reject: Some(dtnext_rules::SpecReject::NoCondition),
                ..dtnext_rules::SpecUpgradeOutcome::default()
            },
        };
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            char_inst_id = outcome.char_inst_id,
            target_skill = outcome.target_skill,
            target_level = outcome.target_level,
            instant = outcome.instant,
            complete_time = outcome.complete_time,
            "upgradeSpecialization"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::upgrade_specialization_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #2：/building/completeUpgradeSpecialization（规则拒绝时返回空 delta）。
    fn complete_upgrade_specialization_response(
        &mut self,
        now: i64,
        char_inst_id: Option<i64>,
        target_skill: Option<i64>,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = match package {
            Some(package) => dtnext_rules::complete_upgrade_specialization(
                &mut self.player,
                package,
                now,
                char_inst_id,
                target_skill,
            )
            .map_err(ShardError::from)?,
            None => dtnext_rules::SpecCompleteOutcome {
                reject: Some(dtnext_rules::SpecReject::NoCondition),
                ..dtnext_rules::SpecCompleteOutcome::default()
            },
        };
        tracing::info!(
            applied = outcome.applied,
            reject = ?outcome.reject,
            char_inst_id = outcome.char_inst_id,
            target_skill = outcome.target_skill,
            settled_level = outcome.settled_level,
            wisdom_points = outcome.wisdom_points,
            "completeUpgradeSpecialization"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::complete_upgrade_specialization_body(
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 社交：写 pushFlags[key] 并回传 delta 内层（好友申请红点）。
    fn set_push_flag_response(&mut self, key: &str, value: i64) -> ShardResult {
        self.player
            .set_i64(&["pushFlags", key], value)
            .map_err(anyhow_to_shard)?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(part.into_bytes()),
            gzip: false,
        })
    }

    /// 社交：写 social.assistCharList 并回传 delta 信封（setAssistCharList）。
    fn set_assist_char_list_response(
        &mut self,
        assist_char_list: &[serde_json::Value],
    ) -> ShardResult {
        let package = self.package.clone();
        let outcome = dtnext_rules::set_assist_char_list(
            &mut self.player,
            package.as_deref(),
            assist_char_list,
        )
        .map_err(ShardError::from)?;
        tracing::info!(count = outcome.count, "setAssistCharList");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_assist_char_list_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 社交：写 social.medalBoard 并回传 delta 信封（setCardShowMedal）。
    fn set_card_show_medal_response(
        &mut self,
        board_type: &str,
        custom_index: &str,
        template_group: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::set_card_show_medal(
            &mut self.player,
            package,
            board_type,
            custom_index,
            template_group,
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            board_type = board_type,
            medals = outcome.medal_ids.len(),
            "setCardShowMedal"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::set_card_show_medal_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 社交：领取昨日信用并返回原生 RewardItemModel 列表。
    fn receive_social_point_response(&mut self) -> ShardResult {
        let package = self.package.clone();
        let outcome = dtnext_rules::receive_social_point(&mut self.player, package.as_deref())
            .map_err(ShardError::from)?;
        tracing::info!(point = outcome.point, "receiveSocialPoint");
        let reward = if outcome.point > 0 {
            serde_json::json!([{"id":"SOCIAL_PT","type":"SOCIAL_PT","count":outcome.point}])
        } else {
            serde_json::json!([])
        };
        let reward = serde_json::to_vec(&reward).map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::receive_social_point_body(&reward, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/changeSecretary 响应（只回 delta）。
    fn change_secretary_response(
        &mut self,
        char_inst_id: i64,
        skin_id: Option<&str>,
    ) -> ShardResult {
        let applied = dtnext_rules::change_secretary(
            &mut self.player,
            self.package.as_deref(),
            char_inst_id,
            skin_id.unwrap_or_default(),
        )
        .map_err(ShardError::from)?;
        tracing::info!(
            applied = applied,
            char_inst_id = char_inst_id,
            "changeSecretary"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_secretary_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/changeAvatar 响应（只回 delta）。
    fn change_avatar_response(
        &mut self,
        avatar_type: &str,
        avatar_id: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        dtnext_rules::change_avatar(&mut self.player, package, avatar_type, avatar_id)
            .map_err(ShardError::from)?;
        tracing::info!(
            avatar_type = avatar_type,
            avatar_id = avatar_id,
            "changeAvatar"
        );
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_avatar_body(part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/changeResume 响应（result 恒 0 + delta）。
    fn change_resume_response(&mut self, resume: &str) -> ShardResult {
        dtnext_rules::change_resume(&mut self.player, resume).map_err(ShardError::from)?;
        tracing::info!(resume = resume, "changeResume");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::change_resume_body(0, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/bindNickName 响应（result = evaluateNickName，非 0 不写）。
    fn bind_nick_name_response(&mut self, nick_name: &str) -> ShardResult {
        let result =
            dtnext_rules::bind_nick_name(&mut self.player, nick_name).map_err(ShardError::from)?;
        tracing::info!(result = result, nick_name = nick_name, "bindNickName");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::bind_nick_name_body(result, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/useRenameCard 响应（昵称被拒时 result 非 0 且不消耗改名卡）。
    fn use_rename_card_response(
        &mut self,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        nick_name: &str,
        package: Option<&Package>,
    ) -> ShardResult {
        let package =
            package.ok_or_else(|| ShardError::internal("内容包未加载，无法使用改名卡"))?;
        let outcome = dtnext_rules::use_rename_card(
            package,
            &mut self.player,
            now,
            item_id,
            inst_id,
            nick_name,
        )
        .map_err(ShardError::from)?;
        tracing::info!(item_id = item_id, nick_name = nick_name, "useRenameCard");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::use_rename_card_body(
                outcome.result,
                part.as_bytes(),
            )),
            gzip: false,
        })
    }

    /// 模块 #3：/user/buyAp 响应（额度耗尽回 result:1 + 空增量）。
    fn buy_ap_response(&mut self, now: i64, package: Option<&Package>) -> ShardResult {
        let outcome =
            dtnext_rules::buy_ap(package, &mut self.player, now).map_err(ShardError::from)?;
        let result = if outcome.allowed { 0 } else { 1 };
        tracing::info!(allowed = outcome.allowed, ap = outcome.ap, "buyAp");
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::buy_ap_body(result, part.as_bytes())),
            gzip: false,
        })
    }

    /// 模块 #3：/user/exchangeDiamondShard 响应（余额不足回业务 result，不写增量）。
    fn exchange_diamond_shard_response(
        &mut self,
        count: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let outcome = dtnext_rules::exchange_diamond_shard(package, &mut self.player, count)
            .map_err(ShardError::from)?;
        match outcome {
            dtnext_rules::DiamondShardOutcome::Insufficient => {
                tracing::info!(count = count, "exchangeDiamondShard insufficient");
                let body = serde_json::json!({
                    "result": 1,
                    "errMsg": dtnext_rules::DIAMOND_SHARD_INSUFFICIENT_MSG,
                });
                let bytes = serde_json::to_vec(&body)
                    .map_err(|err| ShardError::internal(err.to_string()))?;
                Ok(ShardReply {
                    bytes: Bytes::from(bytes),
                    gzip: false,
                })
            }
            dtnext_rules::DiamondShardOutcome::Ok { shard } => {
                tracing::info!(count = count, shard = shard, "exchangeDiamondShard");
                let part = self.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::exchange_diamond_shard_body(part.as_bytes())),
                    gzip: false,
                })
            }
        }
    }

    /// 模块 #3：/user/useItems 响应（items 为礼包产出，delta 为状态变化）。
    fn use_items_response(
        &mut self,
        items: &serde_json::Value,
        now: i64,
        package: Option<&Package>,
    ) -> ShardResult {
        let package = package.ok_or_else(|| ShardError::internal("内容包未加载，无法使用物品"))?;
        let commands = dtnext_rules::parse_use_item_commands(items)
            .ok_or_else(|| ShardError::from(dtnext_rules::RuleError::bad_request("非法参数")))?;
        let outcome = dtnext_rules::use_items(package, &mut self.player, now, &commands)
            .map_err(ShardError::from)?;
        tracing::info!(count = outcome.items.len(), "useItems");
        let granted: Vec<serde_json::Value> =
            outcome.items.iter().map(|item| item.to_json()).collect();
        let granted =
            serde_json::to_vec(&granted).map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.take_delta_part();
        Ok(ShardReply {
            bytes: Bytes::from(response::use_items_body(&granted, part.as_bytes())),
            gzip: false,
        })
    }
    /// 任务奖励列表序列化（响应里的 items 字段）。
    fn granted_items_json(items: &[dtnext_rules::GrantedItem]) -> Result<Vec<u8>, ShardError> {
        let values: Vec<serde_json::Value> = items.iter().map(|item| item.to_json()).collect();
        serde_json::to_vec(&values).map_err(|err| ShardError::internal(err.to_string()))
    }

    /// 取出 delta 的 **内层**（去掉 `{"playerDataDelta":{` 与结尾 `}}`），供契约生成的
    /// `response::*_body`（`Part::Delta`）重新拼信封；无脏分区时给空增量。
    fn take_delta_part(&mut self) -> String {
        match self.player.take_delta_json() {
            Some(json) => delta_part(&json).unwrap_or_else(|| {
                tracing::warn!("unexpected delta shape; falling back to empty delta");
                String::from_utf8_lossy(EMPTY_DELTA).into_owned()
            }),
            None => String::from_utf8_lossy(EMPTY_DELTA).into_owned(),
        }
    }

    /// 同 `take_delta_part`，但把 forced 路径一起强制下发（即使是未标脏的整节）。
    /// 官方 gameSettle 响应必须带 current 全量与 outer.<theme> 五节。
    fn take_delta_part_with_forced(&mut self, forced: &[&[&str]]) -> String {
        match self.player.take_delta_json_with_forced(forced) {
            Some(json) => delta_part(&json).unwrap_or_else(|| {
                tracing::warn!("unexpected forced delta shape; falling back to empty delta");
                String::from_utf8_lossy(EMPTY_DELTA).into_owned()
            }),
            None => String::from_utf8_lossy(EMPTY_DELTA).into_owned(),
        }
    }
}

/// 副手报告（/building/getAssistReport）的 dnExt 日聚合状态。
///
/// 官服实测（2026-11-12 受控实验）：报告**日内冻结**——当天结算制造/交付订单后响应逐字节不变；
/// 只有跨过 04:00 日界，刚结束的游戏日才被结算成新桶。因此这里分两层：
/// - `dnExt.building.assistReport.cur`：当前游戏日（最近一次日界之后）的累计，不直接下发；
/// - `dnExt.building.assistReport.days.<ts>`：已结算桶，`ts` 用该游戏日**结束**的 04:00 日界。
/// 读端返回 `boundary(now)` 起连续 4 个 ts（= 最近 4 个刚结束的游戏日）；缺桶返回空对象/空数组，
/// 不伪造历史。`dnExt` 不进 `user_bytes` / `playerDataDelta`。
const ASSIST_REPORT_CUR: [&str; 3] = ["building", "assistReport", "cur"];
const ASSIST_REPORT_DAYS: [&str; 3] = ["building", "assistReport", "days"];
/// 报告窗口：刚结束的一天 + 前 3 天（与官服 4 桶一致）。
const ASSIST_REPORT_DAY_SPAN: i64 = 4;

fn assist_report_day_boundary(now: i64) -> i64 {
    const DAILY_REFRESH_OFFSET_SECS: i64 = 4 * 3600;
    (now + DAILY_REFRESH_OFFSET_SECS).div_euclid(86_400) * 86_400 - DAILY_REFRESH_OFFSET_SECS
}

fn assist_report_empty() -> serde_json::Value {
    serde_json::json!({ "manufacture": {}, "trading": {}, "favor": {} })
}

/// 等到（必要时创建/推进）当前游戏日的 `cur`，并把刚结束的游戏日结算进 `days`。
///
/// 返回当前游戏日起点日界；跨多日只结算一次（按自然结束日 `start + 86400` 记账，中间缺失的
/// 日界不伪造桶），窗口外旧桶就地清理。
fn assist_report_advance(state: &mut PlayerState, now: i64) -> Option<i64> {
    let boundary = assist_report_day_boundary(now);
    let cur = dtnext_rules::ext_get(state, &ASSIST_REPORT_CUR);
    let start = cur
        .as_ref()
        .and_then(|value| value.get("dayStart"))
        .and_then(serde_json::Value::as_i64);
    if let (Some(cur), Some(start)) = (cur.as_ref(), start) {
        if start < boundary {
            let bucket = serde_json::json!({
                "manufacture": cur.get("manufacture").cloned().unwrap_or_else(|| serde_json::json!({})),
                "trading": cur.get("trading").cloned().unwrap_or_else(|| serde_json::json!({})),
                "favor": assist_report_final_favor(state, cur),
            });
            let ts = (start + 86_400).to_string();
            let mut path = ASSIST_REPORT_DAYS.to_vec();
            path.push(ts.as_str());
            if dtnext_rules::ext_set(state, &path, bucket).is_err() {
                return None;
            }
        }
    }
    if cur.is_none() || start != Some(boundary) {
        let mut fresh = assist_report_empty();
        fresh["dayStart"] = serde_json::json!(boundary);
        if dtnext_rules::ext_set(state, &ASSIST_REPORT_CUR, fresh).is_err() {
            return None;
        }
    }
    let oldest = boundary - (ASSIST_REPORT_DAY_SPAN - 1) * 86_400;
    for key in dtnext_rules::ext_object_keys(state, &ASSIST_REPORT_DAYS) {
        let Ok(day) = key.parse::<i64>() else {
            continue;
        };
        if day < oldest {
            let mut path = ASSIST_REPORT_DAYS.to_vec();
            path.push(key.as_str());
            if dtnext_rules::ext_remove(state, &path).is_err() {
                return None;
            }
        }
    }
    Some(boundary)
}

/// 结算前给当日 `favor` 补齐当前在岗副手：官服桶里每个游戏日都会列出当时的副手
/// （无变化时 `[v,v]`），因此没有观测记录的槽位用结算时的当前信赖值兜底。
fn assist_report_final_favor(
    state: &mut PlayerState,
    cur: &serde_json::Value,
) -> serde_json::Value {
    let mut favor = cur
        .get("favor")
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    for (id, value) in assist_report_favor_snapshot(state) {
        let inst = id.to_string();
        favor
            .entry(inst)
            .or_insert_with(|| serde_json::json!({ "before": value, "after": value }));
    }
    serde_json::Value::Object(favor)
}

/// 制造站结算：在当前游戏日按产出物品累加 `count` 与实际生产秒 `time`（多房间逐次累加），
/// 日内只写 `cur`，跨 04:00 后由 `assist_report_advance` 结算成已结束日桶。
fn assist_report_add_manufacture(
    state: &mut PlayerState,
    now: i64,
    item_id: &str,
    count: i64,
    seconds: i64,
) {
    if count <= 0 {
        return;
    }
    if assist_report_advance(state, now).is_none() {
        return;
    }
    let path = ["building", "assistReport", "cur", "manufacture", item_id];
    let mut count_total = count;
    let mut time_total = seconds.max(0);
    if let Some(value) = dtnext_rules::ext_get(state, &path) {
        count_total += value
            .get("count")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        time_total += value
            .get("time")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
    }
    let value = serde_json::json!({ "count": count_total, "time": time_total });
    let _ = dtnext_rules::ext_set(state, &path, value);
}

/// 贸易结算：在当前游戏日累加龙门币 `count` 与已完成订单数 `order`（口径同制造）。
fn assist_report_add_trading(state: &mut PlayerState, now: i64, gold: i64, orders: i64) {
    if gold <= 0 && orders <= 0 {
        return;
    }
    if assist_report_advance(state, now).is_none() {
        return;
    }
    let path = ["building", "assistReport", "cur", "trading", "4001"];
    let mut count_total = gold.max(0);
    let mut order_total = orders.max(0);
    if let Some(value) = dtnext_rules::ext_get(state, &path) {
        count_total += value
            .get("count")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
        order_total += value
            .get("order")
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0);
    }
    let value = serde_json::json!({ "count": count_total, "order": order_total });
    let _ = dtnext_rules::ext_set(state, &path, value);
}

/// 三种订单交付入口与 WAL 重放使用同一任务事件投影，每单只计一次。
fn advance_delivery_missions(
    state: &mut PlayerState,
    package: Option<&Package>,
    items: &[String],
) -> Result<(), RuleError> {
    let Some(package) = package else {
        return Ok(());
    };
    let mut counts = std::collections::BTreeMap::new();
    for item in items {
        *counts.entry(item.as_str()).or_insert(0_i64) += 1;
    }
    for (item, count) in counts {
        dtnext_rules::mission_on_delivery_order(state, package, item, count)?;
    }
    Ok(())
}

/// 贸易结算 gains 里的龙门币（4001/GOLD）总量。
fn assist_report_gold(gains: &[dtnext_rules::Bundle]) -> i64 {
    gains
        .iter()
        .filter(|bundle| bundle.id == "4001" || bundle.ty == "GOLD")
        .map(|bundle| bundle.count.max(0))
        .sum()
}

fn assist_report_assist_ids(state: &mut PlayerState) -> Vec<i64> {
    state
        .get(&["building", "assist"])
        .and_then(|value| value.as_array().cloned())
        .map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_i64)
                .filter(|id| *id > 0)
                .collect()
        })
        .unwrap_or_default()
}

/// 当前副手（`building.assist` 里 >0 的槽）与其 `favorPoint` 快照，顺序稳定。
///
/// `favorPoint` 在存档里是浮点叶子（`accrue_favor` 用 `leaf_f64` 累加），必须用 `get_f64` 读，
/// 否则日内有一次 `+gain` 后整数读取会失败、报告退化成 0。
fn assist_report_favor_snapshot(state: &mut PlayerState) -> Vec<(i64, f64)> {
    assist_report_assist_ids(state)
        .into_iter()
        .map(|id| {
            let inst = id.to_string();
            let favor = state
                .get_f64(&["troop", "chars", inst.as_str(), "favorPoint"])
                .unwrap_or(0.0);
            (id, favor)
        })
        .collect()
}

/// 记录副手信赖的当日首次值 / 最近值：`before` 保持当日首次观测，`after` 取当日最大值。
///
/// 无变化也落 `[v,v]`，使已结算桶能列出当日全部副手（与官服 4 桶一致）；仅当袭击值倒退
/// （异常）时跳过。tick 的 WAL 重放会再次以同一 (before, after) 落到同一 `cur`，取值幂等。
fn assist_report_record_favor(
    state: &mut PlayerState,
    now: i64,
    before: &[(i64, f64)],
    after: &[(i64, f64)],
) {
    if assist_report_advance(state, now).is_none() {
        return;
    }
    for ((id, before_favor), (_, after_favor)) in before.iter().zip(after.iter()) {
        let inst = id.to_string();
        let path = ["building", "assistReport", "cur", "favor", inst.as_str()];
        let existing = dtnext_rules::ext_get(state, &path);
        let day_before = existing
            .as_ref()
            .and_then(|value| value.get("before"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(*before_favor);
        let day_after = existing
            .as_ref()
            .and_then(|value| value.get("after"))
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(*before_favor);
        let after_value = after_favor.max(day_after);
        if after_value < day_before {
            continue;
        }
        let value = serde_json::json!({ "before": day_before, "after": after_value });
        let _ = dtnext_rules::ext_set(state, &path, value);
    }
}

fn assist_report_clamp_favor(value: i64, max_favor: i64) -> i64 {
    if max_favor > 0 {
        value.min(max_favor)
    } else {
        value
    }
}

/// 读端：按 04:00 日界起连续 0/-1/-2/-3 天的**已结束**游戏日桶组装 4 个报告；
/// 缺桶的日期返回空对象/空数组（不伪造）。
fn assist_report_read(state: &mut PlayerState, now: i64, max_favor: i64) -> Vec<serde_json::Value> {
    let boundary =
        assist_report_advance(state, now).unwrap_or_else(|| assist_report_day_boundary(now));
    let current = assist_report_favor_snapshot(state);
    let mut reports = Vec::with_capacity(ASSIST_REPORT_DAY_SPAN as usize);
    for offset in [0i64, -86_400, -172_800, -259_200] {
        let day = boundary + offset;
        let day_key = day.to_string();
        let mut path = ASSIST_REPORT_DAYS.to_vec();
        path.push(day_key.as_str());
        let bucket = dtnext_rules::ext_get(state, &path);
        let manufacture = bucket
            .as_ref()
            .and_then(|value| value.get("manufacture"))
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let trading = bucket
            .as_ref()
            .and_then(|value| value.get("trading"))
            .cloned()
            .unwrap_or_else(|| serde_json::json!({}));
        let favor = match bucket.as_ref() {
            None => serde_json::json!([]),
            Some(bucket) => {
                let mut list = Vec::with_capacity(current.len());
                for (id, current_favor) in &current {
                    let inst = id.to_string();
                    let entry = bucket
                        .get("favor")
                        .and_then(|value| value.get(inst.as_str()));
                    let (before, after) = match entry {
                        Some(entry) => (
                            entry
                                .get("before")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(*current_favor),
                            entry
                                .get("after")
                                .and_then(serde_json::Value::as_f64)
                                .unwrap_or(*current_favor),
                        ),
                        None => (*current_favor, *current_favor),
                    };
                    list.push(serde_json::json!({
                        "charInstId": id,
                        "favorChange": [
                            assist_report_clamp_favor(before.round() as i64, max_favor),
                            assist_report_clamp_favor(after.round() as i64, max_favor),
                        ],
                    }));
                }
                serde_json::Value::Array(list)
            }
        };
        reports.push(serde_json::json!({
            "ts": day,
            "manufacture": manufacture,
            "trading": trading,
            "favor": favor,
        }));
    }
    reports
}

/// 空增量内层（与 `dtnext_contract::encode::EMPTY_DELTA` 一致）。
const EMPTY_DELTA_PART: &str = r#""modified":{},"deleted":{}"#;

fn is_empty_part(part: &str) -> bool {
    part == EMPTY_DELTA_PART
}

/// 手拼 `{...}` 的普通 delta 响应；`applied=false` 时前置 `"result":1`。
fn tower_plain_body(applied: bool, part: &str) -> ShardResult {
    let mut bytes = Vec::with_capacity(part.len() + 64);
    if applied {
        bytes.extend_from_slice(b"{\"playerDataDelta\":{");
    } else {
        bytes.extend_from_slice(b"{\"result\":1,\"playerDataDelta\":{");
    }
    bytes.extend_from_slice(part.as_bytes());
    bytes.extend_from_slice(b"}}");
    Ok(ShardReply {
        bytes: Bytes::from(bytes),
        gzip: false,
    })
}
/// 把 initCard 的 `slots` JSON 解析成规则层结构（缺元素/类型错一律跳过，由规则层校验空表）。
fn tower_slots(value: &serde_json::Value) -> Vec<dtnext_rules::TowerSlot> {
    value
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(|slot| {
                    Some(dtnext_rules::TowerSlot {
                        char_inst_id: slot.get("charInstId")?.as_i64()?,
                        skill_index: slot.get("skillIndex").and_then(serde_json::Value::as_i64),
                        current_equip: slot
                            .get("currentEquip")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_string),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}
/// 从 `{"playerDataDelta":{...}}` 里取出 brace-less 内层（`"modified":...,"deleted":...`）。
fn delta_part(json: &str) -> Option<String> {
    const PREFIX: &str = "{\"playerDataDelta\":{";
    json.strip_prefix(PREFIX)?
        .strip_suffix("}}")
        .map(|inner| inner.to_string())
}

/// 生成 UUID v4 形状的战斗号（32 hex；无 uuid crate，now/uid/进程内序号混洗）。
fn training_battle_id(now: i64, uid: &str) -> String {
    use std::sync::atomic::Ordering;
    let seq = TRAINING_BATTLE_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut hasher = DefaultHasher::new();
    (now, uid, seq).hash(&mut hasher);
    let mut state = hasher.finish();
    let mut digits: Vec<char> = Vec::with_capacity(32);
    for _ in 0..32 {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        digits.push(char::from_digit((z >> 60) as u32, 16).unwrap_or('0'));
    }
    digits[12] = '4';
    digits[16] = '8';
    let text: String = digits.into_iter().collect();
    format!(
        "{}-{}-{}-{}-{}",
        &text[0..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..32],
    )
}

fn gzip_compress(input: &[u8]) -> Result<Vec<u8>> {
    let mut encoder = flate2::write::GzEncoder::new(
        // 实测压缩比约 1:6.4（building/sync 192KB→30KB、syncData 1.3MB→232KB），
        // 一次留够，避免输出扩容时的整体拷贝。
        Vec::with_capacity(input.len() / 6 + 64),
        flate2::Compression::fast(),
    );
    encoder.write_all(input)?;
    Ok(encoder.finish()?)
}

/// 反解 WAL payload 为 JSON（非法时记日志并返回 None，调用方跳过这条记录）。
/// 从 WAL payload 的奖励数组还原奖励定义（battleFinish 重放用）。
fn payload_reward_list(value: Option<&serde_json::Value>) -> Vec<dtnext_rules::RewardBundle> {
    value
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    Some(dtnext_rules::RewardBundle::new(
                        item.get("id")?.as_str()?,
                        item.get("count")?.as_i64()?,
                        item.get("type")?.as_str()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn record_payload(record: &Record) -> Option<serde_json::Value> {
    match serde_json::from_slice::<serde_json::Value>(&record.payload) {
        Ok(payload) => Some(payload),
        Err(err) => {
            tracing::warn!(
                seq = record.seq,
                uid = %record.uid,
                error = %err,
                "replay payload is not json; skipping"
            );
            None
        }
    }
}
/// 重放一条会客室/线索记录：与实时执行走同一套规则函数。
///
/// 线索 id 的随机部分由 (uid, now, 库存) 确定性推出，重放同一 now 得到同一张线索。
fn replay_clue(
    state: &mut PlayerState,
    clue: &ClueConstants,
    op: &ClueOp,
    now: i64,
    package: Option<&Package>,
) -> Result<(), RuleError> {
    match op {
        ClueOp::Daily => {
            dtnext_rules::get_daily_clue(state, clue, now)?;
        }
        ClueOp::Send { clue_id, friend_id } => {
            dtnext_rules::send_clue(state, clue, package, clue_id, friend_id, now)?;
        }
        ClueOp::SendAuto => {
            dtnext_rules::send_clue_auto(state, clue, now)?;
        }
        ClueOp::Receive { clue_ids } => {
            dtnext_rules::receive_clue_to_stock(state, clue, clue_ids)?;
        }
        ClueOp::PutBoard { clue_id } => {
            dtnext_rules::put_clue_to_the_board(state, clue_id)?;
        }
        ClueOp::PutBoardAuto => {
            dtnext_rules::put_clue_to_the_board_auto(state)?;
        }
        ClueOp::TakeBoard { ty } => {
            dtnext_rules::take_clue_from_board(state, ty)?;
        }
        ClueOp::DeleteOwn { clue_id } => {
            dtnext_rules::delete_own_clue(state, clue, clue_id)?;
        }
        ClueOp::DeleteReceive { clue_id } => {
            dtnext_rules::delete_receive_clue(state, clue_id)?;
        }
        ClueOp::Box => {
            dtnext_rules::get_clue_box(state, clue, now)?;
        }
        ClueOp::MeetingReward => {
            dtnext_rules::get_meetingroom_reward(state)?;
        }
        ClueOp::BoardContent => {
            dtnext_rules::get_message_board_content(state, now)?;
        }
        ClueOp::ConfirmBoardReward => {
            dtnext_rules::confirm_message_board_reward(state, now)?;
        }
        ClueOp::StartInfoShare => {
            dtnext_rules::start_info_share(state, package, now)?;
        }
        ClueOp::InfoShareReward { friend_count } => {
            dtnext_rules::get_info_share_reward(state, package, now, *friend_count)?;
        }
    }
    Ok(())
}

/// 仅真正记录了本场助战事件时结算对应赛季，失败/重复 finish 不触发历史补发。
fn crisis_assist_count(state: &mut PlayerState, template: &str, season_id: &str) -> i64 {
    let key = format!("{template}|{season_id}");
    state
        .get_i64(&["dnExt", "medal", "counters", &key])
        .unwrap_or(0)
}

fn settle_crisis_assist_event(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    template: &str,
    season_id: &str,
    before: i64,
) -> std::result::Result<(), RuleError> {
    if crisis_assist_count(state, template, season_id) > before {
        if let Some(package) = package {
            dtnext_rules::medal_progress::settle_crisis_assist_medals(
                state, package, now, template, season_id,
            )?;
        }
    }
    Ok(())
}

/// 重放一次加工站合成：与实时执行走同一套 plan/apply，随机种子由 WAL 记录推出。
fn replay_workshop_synthesis(
    state: &mut PlayerState,
    formulas: &HashMap<String, WorkshopFormula>,
    bonus: &HashMap<String, Vec<String>>,
    items: &dtnext_rules::ItemCatalog,
    char_names: &dtnext_rules::CharNameIndex,
    package: &Package,
    now: i64,
    formula_id: &str,
    times: i64,
    rng: &mut impl dtnext_rules::WorkshopRng,
) -> std::result::Result<(), anyhow::Error> {
    match dtnext_rules::plan_workshop_synthesis(
        state, formulas, bonus, items, char_names, package, formula_id, times, rng,
    )? {
        Some(plan) => {
            dtnext_rules::apply_workshop_synthesis(state, &plan)?;
            // 任务事件：与实时路径同口径（重放必须复演，否则 WAL 对拍不一致）。
            let produced = plan.item_count.saturating_mul(plan.applied);
            if produced > 0 {
                let _ = dtnext_rules::mission_on_workshop_synthesis(
                    state,
                    package,
                    &plan.item_id,
                    produced,
                );
            }
            if !plan.bonus.is_empty() {
                let _ = dtnext_rules::mission_on_workshop_ex_bonus(state, package);
            }
            if plan.applied > 0 {
                dtnext_rules::medal_progress::settle_event_counter_medals(
                    state,
                    package,
                    now,
                    "BuildingWorkshopSynthesisGroupByID",
                )?;
            }
        }
        None => {}
    }
    Ok(())
}
