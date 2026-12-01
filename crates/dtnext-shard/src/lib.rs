//! 每分片线程独占本片玩家状态并按 uid 执行命令。
//! 请求循环见 `runtime`，状态库、WAL 与恢复生命周期见 `storage`，规则解释见 `replay`。

mod act12side;
mod act9d0;
mod act24side;
mod act25side;
mod act13side;
mod act17side;
mod act20side;
mod act20side_social;
mod act21side;
mod activity_push;
mod act27side;
mod act29side;
mod act35side;
mod vec_break;
mod act36side;
mod act38side;
mod act42d0;
mod act12d6;
mod act3d0;
mod act5d0;
mod act42side;
mod act44side;
mod act45side;
mod act46side;
mod act54side;
mod act55side;
mod act_dp;
mod team_quest;
mod interlock;
mod activity_checkin;
mod activity_mission;
mod default_activity;
mod fifth_anniv;
mod mainline_bp;
mod april_fool;
mod arcade;
mod arkhub;
mod arkodc;
mod boss_rush;
mod football;
mod halfidle;
mod autochess;
mod autochess_verify1;
mod enemy_duel;
mod multiplay;
mod multiplay_v3;
mod multiplay_verify2;
pub mod base_plan;
mod building;
mod persist;
mod player;
mod social;
use player::PlayerWorker;
mod building_report;
mod commit;
mod gallery;
mod mail;
mod operator_backup;
mod operator_building;
mod operator_gold;
mod pay;
pub use pay::ExternalPayCommand;
mod replay;
mod request;
mod resources;
mod rlv2;
mod sandbox;
pub use dtnext_rules::rlv2::NodeMissionAction;
mod router;
mod rune;
mod runtime;
mod save_import;
mod shop_wal;
mod stage_fog;
mod story_collection_legacy;
mod storage;
mod tower;
pub use arkhub::{arkhub_pixel_publish_period, arkhub_pixel_shard, ArkhubCommand, ARKHUB_ACTIVITY_ID, ARKHUB_PIXEL_BYTES, ARKHUB_PIXEL_PUBLISH_LIMIT};
pub use dtnext_rules::act13side::Action as Act13SideAction;
pub use dtnext_rules::act20side::{Act20SideCommand, Act20SideScope};
pub use dtnext_rules::act21side::Command as Act21SideCommand;
pub use dtnext_rules::act25side::Command as Act25SideCommand;
pub use dtnext_rules::act45side::Action as Act45SideAction;
pub use dtnext_rules::act27side::Action as Act27SideCommand;
pub use dtnext_rules::act38side::PlateSlot as FireworkPlateSlot;
pub use dtnext_rules::act17side::{Action as Act17SideCommand, TechBranch as Act17SideTechBranch};
pub use dtnext_rules::social_profile::SocialProfileContext;
pub use request::{Act5D1Action, TeamQuestCommand};
pub use request::parse_recycle_cost_items;
pub use resources::{import_switch_releases, import_system_marquee};
mod server_notice;
pub use server_notice::import_server_notice;
pub use request::{
    Act12SideCommand, Act24SideCommand, Act29SideCommand, Act35SideCommand, Act38SideCommand,
    FireworkWorkshopCommand,
    Act3D0Command, Act42D0Command, Act42SideCommand, Act44SideCommand, Act46SideCommand, Act54SideCommand, ActDpCommand, ActivityMissionClaim,
    ArcadeCommand, ArkOdcCommand, BossRushCommand, ClueOp, FootballCommand, InterlockCommand, MailGrantItem,
    MainlineBpClaim, NativeQuestAssist, Rlv2Command, Rlv2SarkazCommand, ShardRequest, StoryCollectionLegacyCommand,
};
pub use dtnext_rules::act12d6::Command as Act12D6Command;
pub use router::{
    ControlError, ControlHandle, ControlPlayer, ControlPlayerMeta, ControlReply, ControlRequest,
    ControlResult, ControlRouter, ControlStats, ShardHandle, ShardRouter,
};
pub use save_import::{SaveImport, SaveImportError, SaveImportMode};
use storage::ShardStore;

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result};
use bytes::Bytes;
use dtnext_contract::encode::EMPTY_DELTA;
use dtnext_contract::{errors, response};
use dtnext_data::Package;
use dtnext_rules::RuleError;

/// 分片请求里对外暴露的规则枚举（net 层构造请求时无需再依赖 dtnext-rules）。
pub use dtnext_rules::ReslockKind;
use dtnext_state::PlayerState;
use tokio::sync::oneshot;

/// 训练场战斗号在同一进程内递增，保证冻结时钟下多次开战不撞号。
static TRAINING_BATTLE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

use persist::{
    OP_ACTIVITY_CHECKIN, OP_ADDON_STORY_UNLOCK, OP_AUTO_CONFIRM_MISSIONS,
    OP_BATCH_SET_CHAR_VOICE_LAN, OP_BIND_NICK_NAME, OP_BOOST_POTENTIAL, OP_BUY_AP,
    OP_CAMPAIGN_BATTLE_SWEEP, OP_CAMPAIGN_BREAK_REWARD, OP_CAMPAIGN_EX_MISSION_REWARD,
    OP_CAMPAIGN_V2_BATTLE_FINISH, OP_CAMPAIGN_V2_BATTLE_START, OP_CG_COLLECTION,
    OP_CHANGE_AVATAR, OP_CHANGE_CHAR_SKIN,
    OP_CHANGE_CHAR_TEMPLATE, OP_CHANGE_DIY_SOLUTION, OP_CHANGE_MARK_STAR, OP_CHANGE_PRESET_NAME,
    OP_CHANGE_RESUME, OP_CHANGE_SECRETARY, OP_CHANGE_SKIN_SP_STATE,
    OP_CHANGE_SQUAD_NAME, OP_CHAR_BUILD_ADDON_FINISH,
    OP_CHAR_BUILD_ADDON_START, OP_CHAR_ROTATION_CREATE_PRESET, OP_CHAR_ROTATION_DELETE_PRESET,
    OP_CHAR_ROTATION_SET_CURRENT, OP_CHAR_ROTATION_UPDATE_PRESET, OP_CHECK_IN, OP_CLUE,
    OP_COMPLETE_UPGRADE_SPECIALIZATION, OP_CONFIRM_MISSION, OP_CONFIRM_MISSION_GROUP,
    OP_CONFIRM_MISSION_LIST, OP_CONFIRM_MULTI_GROUP_MISSION_LIST, OP_CONFIRM_PRIVATE_DORM_INTIMACY,
    OP_CONFIRM_SIX_STAR_REWARD, OP_CRISIS_BATTLE_FINISH, OP_CRISIS_BATTLE_START,
    OP_CRISIS_BUY_GOODS, OP_CRISIS_CHALLENGE_REWARD_ALL, OP_CRISIS_CHALLENGE_REWARD_POINT,
    OP_CRISIS_CHALLENGE_REWARD_TASK, OP_CRISIS_GET_ALL_ITEMS,
    OP_CRISIS_GET_INFO, OP_CRISIS_UNLOCK_MAP_RANK, OP_CRISIS_UNLOCK_RUNE,
    OP_CRISIS_V2_BATTLE_FINISH, OP_CRISIS_V2_BATTLE_START, OP_CRISIS_V2_BUY_GOOD,
    OP_CRISIS_V2_CONFIRM_MISSIONS, OP_CRISIS_V2_GET_GOOD_LIST, OP_CRISIS_V2_GET_INFO,
    OP_DEPOT_USE_CHAR_VOUCHER, OP_DEPOT_USE_FULL_POTENTIAL, OP_DEPOT_USE_MATERIAL_VOUCHER,
    OP_DEPOT_USE_OPTION_VOUCHER, OP_DEPOT_VOUCHER_GACHA, OP_EDIT_LOCK_QUEUE, OP_EDIT_NAME_CARD,
    OP_EDIT_SIX_STAR_TAG, OP_EQUIP_MISSION_PROGRESS, OP_EVOLVE_CHAR, OP_EVOLVE_CHAR_USE_ITEM,
    OP_EXCHANGE_DIAMOND_SHARD, OP_EXCHANGE_MISSION_REWARDS, OP_FINISH_STORY, OP_FINISH_STORY_STAGE,
    OP_GACHA_ADVANCED, OP_GACHA_CHOOSE_POOL_UP, OP_GACHA_FREE_CHAR,
    OP_GACHA_TEN_ADVANCED, OP_GAIN_ALL_INTIMACY, OP_GAIN_ASSIST_INTIMACY, OP_GAIN_INTIMACY,
    OP_GET_COW_LEVEL_REWARD, OP_GET_MAINLINE_CACHE, OP_GET_MAINLINE_RECORD_REWARDS,
    OP_GRANT_MAIL_ITEMS, OP_INVITE_SWITCH_ACCEPT, OP_LONG_TERM_CHECK_IN_REWARD,
    OP_MAINLINE_CLUE, OP_MEDAL_BATTLE_ACHIEVE, OP_MEDAL_REWARD, OP_MEDAL_SET_CUSTOM,
    OP_NPC_AUDIO_CHANGE_LAN, OP_PERFORMANCE_STORY_START,
    OP_PIN_SPECIAL_OPERATOR, OP_QUEST_BATTLE_FINISH, OP_QUEST_BATTLE_START, OP_QUEST_SAVE_REPLAY,
    OP_RECAL_RUNE_BATTLE_FINISH, OP_RECAL_RUNE_BATTLE_START, OP_RECAL_RUNE_SEASON_REWARD,
    OP_RECEIVE_SOCIAL_POINT, OP_RECRUIT_BOOST, OP_RECRUIT_BUY_SLOT, OP_RECRUIT_CANCEL,
    OP_RECRUIT_FINISH, OP_RECRUIT_NORMAL, OP_RECRUIT_REFRESH_TAGS, OP_RECRUIT_SYNC, OP_RESLOCK,
    OP_RETRO_TRAIL_REWARD, OP_RETRO_UNLOCK_BLOCK, OP_RLV2_ACTIVE_RECRUIT_TICKET, OP_RLV2_BANK_PUT,
    OP_RLV2_BANK_WITHDRAW, OP_RLV2_BATTLE_FINISH, OP_RLV2_CHOOSE_BATTLE_REWARD,
    OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL, OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET,
    OP_RLV2_CHOOSE_INITIAL_RELIC, OP_RLV2_CLOSE_RECRUIT_TICKET, OP_RLV2_CONFIRM_PREDICT,
    OP_RLV2_CONFIRM_TRADER_RETURN, OP_RLV2_CONFIRM_ZONE_REWARD, OP_RLV2_CREATE_GAME,
    OP_RLV2_DICE_CHOICE, OP_RLV2_FINISH_BATTLE_REWARD, OP_RLV2_FINISH_EVENT, OP_RLV2_GAME_SETTLE,
    OP_RLV2_GET_TICKET_ASSIST_LIST, OP_RLV2_GIVE_UP_GAME, OP_RLV2_GRID_ZONE_EMPTY_STEP,
    OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START, OP_RLV2_GRID_ZONE_MOVE_TO,
    OP_RLV2_GRID_ZONE_READ_STEP_ZERO, OP_RLV2_MOVE_AND_BATTLE_START, OP_RLV2_MOVE_TO,
    OP_RLV2_READ_ENDING_CHANGE, OP_RLV2_RECRUIT_ASSIST_CHAR, OP_RLV2_RECRUIT_CHAR,
    OP_RLV2_REFRESH_SHOP, OP_RLV2_REROLL_NODE, OP_RLV2_SELECT_CHOICE, OP_RLV2_SET_PINNED,
    OP_RLV2_SHOP_ACTION, OP_RLV2_SHOP_BATTLE_START, OP_RLV2_SPECIAL_ZONE_LEAVE,
    OP_RLV2_STASH_RECRUIT_TICKET, OP_RLV2_USE_STASHED_TICKET, OP_RUNE_BATTLE_FINISH,
    OP_RUNE_BATTLE_START, OP_SAVE_DIY_PRESET_SOLUTION, OP_SET_ASSIST_CHAR_LIST,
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
    OP_UNLOCK_EQUIPMENT, OP_UNLOCK_HIDE_STAGE, OP_UPGRADE_CHAR,
    OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM, OP_UPGRADE_DIY_LEVEL, OP_UPGRADE_EQUIPMENT,
    OP_UPGRADE_SKILL, OP_UPGRADE_SPECIALIZATION, OP_UPGRADE_SPECIALIZED_SKILL_USE_ITEM,
    OP_USE_ITEMS, OP_USE_RENAME_CARD, OP_VISIT_BUILDING, OP_WORKSHOP_DECOMPOSITION,
};
use persist::{
    OP_ADD_PRESET_QUEUE, OP_ASSIGN_CHAR, OP_BATCH_CHANGE_WORK_CHAR, OP_BATCH_REST_CHAR,
    OP_BUILD_ROOM, OP_BUY_LABOR, OP_CHANGE_BGM, OP_CLEAR_CONSTRUCTION_SLOT,
    OP_COMPLETE_UPGRADE_ROOM, OP_DEGRADE_ROOM, OP_DELETE_PRESET_QUEUE, OP_EDIT_PRESET_QUEUE,
    OP_SET_BUILDING_ASSIST, OP_SET_PRIVATE_DORM_OWNER, OP_SYNC_DATA,
    OP_TEMPLATE_SHOP_BUY, OP_TEMPLATE_SHOP_GET, OP_TRAINING_GROUND_BATTLE_FINISH,
    OP_TRAINING_GROUND_BATTLE_START, OP_UPGRADE_ROOM, OP_USE_ITEM, OP_USE_ONE_PRESET_QUEUE,
    OP_WORKSHOP_SYNTHESIS,
};

/// 每分片常驻玩家上限；超出时按 LRU 淘汰并持久化脏分区。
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

type PurchaseRestrictions = std::collections::BTreeMap<String, dtnext_core::config::PurchaseRestrictions>;

/// 分片运行时选项。
pub struct ShardOptions {
    /// 命令日志/快照根目录；None 表示不做持久化（进程内易失）。
    pub log_dir: Option<PathBuf>,
    pub cache_mib: Option<usize>,
    pub require_storage_on_start: bool,
    pub autochess_hidden_boss: Option<serde_json::Value>,
    pub autochess_season_path: Option<PathBuf>,
    pub autochess_regulation_path: Option<PathBuf>,
    /// 共享只读内容包（mmap + schema，Arc 计数）。
    pub package: Option<Arc<Package>>,
    pub stage_drop_patterns_path: Option<PathBuf>,
    /// 服务端配置库（`data/config.redb`）：商店/危机/凭证/寻访详情/邮件种子都从这里读；
    /// None = 静态配置全部禁用（端点退化）。
    pub config: Option<Arc<dtnext_store::Store>>,
    /// 集成战略地图配置路径；缺省用内置地图。
    pub rlv2_map_path: Option<PathBuf>,
    /// 集成战略候选池权重配置路径；缺省所有候选等权。
    pub rlv2_pool_path: Option<PathBuf>,
    /// 是否允许无支付凭证的现金商品/组合包直接发货（默认 false，仅供本地验证）。
    pub shop_free_cash: bool,
    pub purchase_restrictions: Arc<PurchaseRestrictions>,
    /// 旧支付订单文件（data/pay/orders.json）：首次启动一次性导入分片状态库 aux，之后不读写。
    pub pay_orders_path: Option<PathBuf>,

    /// 危机合约 V1 赛季文件名（data/crisis/<season>.json）。
    pub crisis_v1_season: String,
    /// 危机合约 V2 赛季文件名（data/crisisV2/<season>.json）。
    pub crisis_v2_season: String,
    pub crisis_v2_start_ts: Option<i64>,
    /// 显式初代危机合约归档日；None = 禁用。
    pub rune_archive_day: Option<u8>,

    /// 旧邮件库文件（data/mails.json）；首次启动一次性导入状态库 aux 后置导入标记。
    pub mail_legacy_path: Option<PathBuf>,
    /// 每分片常驻玩家上限。
    pub max_players_per_shard: usize,
    /// 每分片保留解析槽树与同步响应缓存的玩家数，0 表示不限制。
    pub max_hot_players_per_shard: usize,
    /// 自动快照间隔（毫秒）；0 = 禁用自动快照。
    pub snapshot_interval_ms: u64,
    /// 训练室专精是否即时完成（false = 官方按时长训练；true 仅用于本地验证）。
    pub specialization_time_zero: bool,
}

impl Default for ShardOptions {
    fn default() -> Self {
        Self {
            log_dir: None,
            cache_mib: None,
            require_storage_on_start: false,
            autochess_hidden_boss: None,
            autochess_season_path: None,
            autochess_regulation_path: None,
            package: None,
            stage_drop_patterns_path: None,
            config: None,
            rlv2_map_path: None,
            rlv2_pool_path: None,
            shop_free_cash: false,
            purchase_restrictions: Default::default(),
            pay_orders_path: None,
            crisis_v1_season: "cc1".to_string(),
            crisis_v2_season: "cc1".to_string(),
            crisis_v2_start_ts: None,
            rune_archive_day: None,
            mail_legacy_path: None,
            max_players_per_shard: DEFAULT_MAX_PLAYERS_PER_SHARD,
            max_hot_players_per_shard: 0,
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
    shard_id: usize,
    seed: PlayerSeed,
    resources: Arc<resources::ShardResources>,
    shop_free_cash: bool,
    purchase_restrictions: Arc<PurchaseRestrictions>,
    max_players: usize,
    players: HashMap<String, PlayerWorker>,
    max_hot_players: usize,
    hot_players: HashSet<String>,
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
}

impl ShardWorker {
    fn new(
        shard_id: usize,
        seed: PlayerSeed,
        resources: Arc<resources::ShardResources>,
        settings: resources::ShardSettings,
        opened: Option<ShardStore>,
    ) -> Self {
        let store = opened.or_else(|| {
            let log_dir = settings.log_dir.as_deref()?;
            match ShardStore::open(log_dir, shard_id, settings.cache_mib * 1024 * 1024) {
                Ok(store) => Some(store),
                Err(err) => {
                    tracing::warn!(shard = shard_id, error = %err,
                        "open shard persistence failed; running without durability");
                    None
                }
            }
        });
        if let Some(store) = store.as_ref() {
            if let Err(error) = resources.checkin_totals.load(shard_id, store) {
                tracing::error!(shard_id, %error, "load check-in activity counters failed");
            }
        } else if settings.log_dir.is_none() {
            resources.checkin_totals.init_memory(shard_id);
        }
        let snapshot_interval = if settings.snapshot_interval_ms > 0 {
            Some(Duration::from_millis(settings.snapshot_interval_ms))
        } else {
            None
        };
        let mut worker = Self {
            shard_id,
            seed,
            resources,
            max_players: settings.max_players,
            players: HashMap::new(),
            max_hot_players: settings.max_hot_players,
            hot_players: HashSet::new(),
            access_seq: 0,
            synthesis_seq: 0,
            store,
            snapshot_interval,
            shop_free_cash: settings.shop_free_cash,
            purchase_restrictions: settings.purchase_restrictions,
            specialization_time_zero: settings.specialization_time_zero,
            profile_baseline: None,
        };
        worker.import_legacy_mail(settings.mail_legacy_path.as_deref());
        worker.import_legacy_pay_orders(settings.pay_orders_path.as_deref());
        worker
    }

    /// 先写 WAL 再改状态；持久化不可用时静默跳过。
    fn log_record(&mut self, ts: i64, uid: &str, op: u16, payload: &[u8]) {
        if let Some(store) = self.store.as_mut() {
            store.append(ts, uid, op, payload);
        }
    }

    /// 周期重置有独立 WAL，确保跨日后的第一个业务事件写入新桶且恢复顺序一致。
    fn prepare_mission_period(&mut self, uid: &str, now: i64) -> Result<()> {
        let Some(package) = self.resources.package.clone() else {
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

    fn equipment_mission_push(missions: &[dtnext_rules::EquipMissionAdvance]) -> Option<Vec<u8>> {
        let mission_ids: Vec<&str> = missions
            .iter()
            .filter(|mission| mission.value >= mission.target)
            .map(|mission| mission.mission_id.as_str())
            .collect();
        if mission_ids.is_empty() {
            return None;
        }
        Some(
            serde_json::json!([{
                "path": "equipmentMission",
                "payload": { "idList": mission_ids },
            }])
            .to_string()
            .into_bytes(),
        )
    }

    /// 与旧 syncData 记录分离，初始化/跨周只在有实际变化时追加日志。
    fn refresh_retro(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let mut prepared = player.player.fork();
        let outcome = dtnext_rules::retro_refresh::refresh(&mut prepared, &package, now)
            .map_err(ShardError::from)?;
        if !outcome.changed {
            return Ok(());
        }
        let partitions = persist::changed_partitions(&mut player.player, &mut prepared);
        let payload =
            serde_json::to_vec(&serde_json::json!({"retroVersion": 1, "partitions": partitions}))
                .map_err(|error| ShardError::internal(error.to_string()))?;
        self.store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("回溯持久化不可用"))?
            .append_checked(now, uid, persist::OP_RETRO_REFRESH, &payload)
            .map_err(anyhow_to_shard)?;
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.publish_state(prepared);
        Ok(())
    }

    fn refresh_story_collections(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if self.resources.package.as_deref().is_some_and(|package| {
            dtnext_rules::story_collection::has_open_rewards(package, now)
        }) {
            self.commit_user_request_checked(uid, now, persist::OP_STORY_COLLECTION, |player, package| {
                if let Some(package) = package {
                    dtnext_rules::story_collection::refresh(&mut player.player, package, now)?;
                }
                Self::tower_bytes(Vec::new())
            })?;
        }
        Ok(())
    }

    fn sync_data(&mut self, uid: &str, ts: i64, accept_gzip: bool) -> ShardResult {
        // 先确保状态已物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        self.refresh_backflow(uid, ts, true)?;
        self.refresh_retro(uid, ts)?;
        self.refresh_sandbox_v2(uid, ts)?;
        self.refresh_sandbox_v3(uid, ts)?;
        self.refresh_crisis_v2(uid, ts)?;
        self.refresh_wolumonde(uid, ts)?;
        self.refresh_act5d0(uid, ts)?;
        self.refresh_act5d1(uid, ts)?;
        self.refresh_act12side(uid, ts)?;
        self.refresh_act24side(uid, ts)?;
        self.refresh_act25side(uid, ts)?;
        self.refresh_act27side(uid, ts)?;
        self.refresh_act13d5(uid, ts)?;
        self.refresh_act13side(uid, ts)?;
        self.refresh_act17side(uid, ts)?;
        self.refresh_act19side(uid, ts)?;
        self.refresh_act20side(uid, ts)?;
        self.refresh_act29side(uid, ts)?;
        self.refresh_act32side(uid, ts)?;
        self.refresh_act9d0(uid, ts)?;
        self.refresh_default_activity(uid, ts)?;
        self.refresh_act21side(uid, ts)?;
        self.refresh_act3d0(uid, ts)?;
        self.refresh_act35side(uid, ts)?;
        self.refresh_act36side(uid, ts)?;
        self.refresh_act38side(uid, ts)?;
        self.refresh_act42side(uid, ts)?;
        self.refresh_act44side(uid, ts)?;
        self.refresh_act45side(uid, ts)?;
        self.refresh_act46side(uid, ts)?;
        self.refresh_act54side(uid, ts)?;
        self.refresh_story_collections(uid, ts)?;
        self.refresh_arcade(uid, ts)?;
        self.refresh_football(uid, ts)?;
        self.refresh_halfidle(uid, ts)?;
        self.refresh_mainline_bp(uid, ts)?;
        self.refresh_main_buff(uid, ts)?;
        self.refresh_mainss(uid, ts)?;
        self.refresh_fifth_anniv(uid, ts)?;
        self.refresh_vec_break(uid, ts)?;
        self.refresh_boss_rush(uid, ts)?;
        self.refresh_act_dp(uid, ts)?;
        self.refresh_act42d0(uid, ts)?;
        self.refresh_act12d6(uid, ts)?;
        self.refresh_multiplay(uid, ts)?;
        self.refresh_multiplay_v3(uid, ts)?;
        self.refresh_multiplay_verify2(uid, ts)?;
        self.refresh_team_quest(uid, ts)?;
        self.refresh_interlock(uid, ts)?;
        self.refresh_arkodc(uid, ts)?;
        self.refresh_autochess(uid, ts)?;
        self.refresh_autochess_verify1(uid, ts)?;
        self.refresh_enemy_duel(uid, ts)?;
        self.refresh_mission_only(uid, ts)?;
        self.refresh_collection(uid, ts)?;
        self.refresh_recruit_only(uid, ts)?;
        self.refresh_float_parade(uid, ts)?;
        let resources = self.resources.clone();
        self.commit_user_request_checked(uid, ts, OP_ACTIVITY_CHECKIN, |player, package| {
            if let Some(package) = package {
                dtnext_rules::activity_checkin::refresh(
                    &mut player.player,
                    package,
                    ts,
                    |id| resources.checkin_totals.totals(id),
                    &resources.switch_releases,
                )
                .map_err(ShardError::from)?;
            }
            Ok(ShardReply { bytes: Bytes::new(), gzip: false })
        })?;
        let newspaper_push = self.refresh_act55side(uid, ts)?;
        let building_push = self.refresh_building_push(uid, ts)?;
        let tower_push = self.refresh_tower_push(uid, ts)?;
        let system_push = self.refresh_system_push(uid, ts)?;
        let should_send_notice = self.players.get(uid).is_some_and(|player| !player.sent_server_notice);
        let notice = should_send_notice.then(|| self.resources.server_notice.clone());
        let sync_push = merge_account_push([notice, newspaper_push, system_push, building_push, tower_push])?;
        self.log_record(ts, uid, OP_SYNC_DATA, &[]);
        let package = self.resources.package.clone();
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
        }
        let reply = player.sync_data_response(ts, accept_gzip, &finished_medals, sync_push.as_deref());
        if should_send_notice {
            player.sent_server_notice = true;
        }
        Ok(reply)
    }

    fn sync_status(&mut self, uid: &str, ts: i64) -> ShardResult {
        self.refresh_backflow(uid, ts, false)?;
        self.refresh_campaign_return_training(uid, ts)?;
        self.refresh_autochess_verify1(uid, ts)?;
        self.refresh_crisis_v2(uid, ts)?;
        self.refresh_wolumonde(uid, ts)?;
        self.refresh_act5d0(uid, ts)?;
        self.refresh_act5d1(uid, ts)?;
        self.refresh_act12side(uid, ts)?;
        self.refresh_act24side(uid, ts)?;
        self.refresh_act25side(uid, ts)?;
        self.refresh_act27side(uid, ts)?;
        self.refresh_act13d5(uid, ts)?;
        self.refresh_act13side(uid, ts)?;
        self.refresh_act17side(uid, ts)?;
        self.refresh_act19side(uid, ts)?;
        self.refresh_act20side(uid, ts)?;
        self.refresh_act29side(uid, ts)?;
        self.refresh_act32side(uid, ts)?;
        self.refresh_act9d0(uid, ts)?;
        self.refresh_default_activity(uid, ts)?;
        self.refresh_act21side(uid, ts)?;
        self.refresh_act3d0(uid, ts)?;
        self.refresh_act35side(uid, ts)?;
        self.refresh_act36side(uid, ts)?;
        self.refresh_act38side(uid, ts)?;
        self.refresh_act42side(uid, ts)?;
        self.refresh_act44side(uid, ts)?;
        self.refresh_act45side(uid, ts)?;
        self.refresh_act46side(uid, ts)?;
        self.refresh_act54side(uid, ts)?;
        self.refresh_story_collections(uid, ts)?;
        self.refresh_arcade(uid, ts)?;
        self.refresh_football(uid, ts)?;
        self.refresh_halfidle(uid, ts)?;
        self.refresh_mainline_bp(uid, ts)?;
        self.refresh_main_buff(uid, ts)?;
        self.refresh_mainss(uid, ts)?;
        self.refresh_vec_break(uid, ts)?;
        self.refresh_boss_rush(uid, ts)?;
        self.refresh_act_dp(uid, ts)?;
        self.refresh_act42d0(uid, ts)?;
        self.refresh_act12d6(uid, ts)?;
        self.refresh_multiplay(uid, ts)?;
        self.refresh_multiplay_v3(uid, ts)?;
        self.refresh_multiplay_verify2(uid, ts)?;
        self.refresh_team_quest(uid, ts)?;
        self.refresh_interlock(uid, ts)?;
        self.refresh_arkodc(uid, ts)?;
        self.refresh_enemy_duel(uid, ts)?;
        self.refresh_recruit_only(uid, ts)?;
        self.refresh_float_parade(uid, ts)?;
        let newspaper_push = self.refresh_act55side(uid, ts)?;
        let resources = self.resources.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if let Some(package) = resources.package.as_deref().filter(|package| {
            dtnext_rules::activity_checkin::needs_status_refresh(
                &mut player.player,
                package,
                ts,
                &resources.switch_releases,
            )
        }) {
            return self.commit_user_request_checked(uid, ts, OP_ACTIVITY_CHECKIN, |player, _| {
                dtnext_rules::activity_checkin::refresh_status(
                    &mut player.player,
                    package,
                    ts,
                    &resources.switch_releases,
                )?;
                Ok(player.sync_status_reply(ts, newspaper_push.as_deref()))
            });
        }
        Ok(player.sync_status_reply(ts, newspaper_push.as_deref()))
    }

    fn refresh_backflow(&mut self, uid: &str, now: i64, login: bool) -> Result<(), ShardError> {
        if self.resources.package.is_none() { return Ok(()); }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !login && !dtnext_rules::backflow::needs_status_refresh(&mut player.player, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_BACKFLOW, |worker, package| {
            let Some(package) = package else { return Self::tower_bytes(Vec::new()); };
            let before = worker.player.version();
            dtnext_rules::backflow::refresh_online(&mut worker.player, package, now, login)?;
            if before != worker.player.version() && dtnext_rules::backflow::projects_campaign(&mut worker.player) {
                dtnext_rules::campaign::refresh(&mut worker.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    fn backflow_claim(
        &mut self,
        uid: &str,
        now: i64,
        apply: impl FnOnce(&mut PlayerState, &Package) -> Result<dtnext_rules::backflow::GrantOutcome, dtnext_rules::RuleError>,
        response_body: fn(i64, &[u8], &[u8]) -> Vec<u8>,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_BACKFLOW, |worker, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
            let out = apply(&mut worker.player, package)?;
            let result = i64::from(out.reward_items.is_empty());
            let reward = serde_json::to_vec(&out.reward_items).map_err(|err| ShardError::internal(err.to_string()))?;
            let delta = worker.take_delta_part();
            Self::tower_bytes(response_body(result, &reward, delta.as_bytes()))
        })
    }

    fn refresh_campaign_return_training(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if dtnext_rules::campaign::needs_return_training_refresh(&mut player.player, &package, now) {
            self.commit_user_request_checked(
                uid,
                now,
                persist::OP_CAMPAIGN_RETURN_TRAINING,
                |player, _| {
                    dtnext_rules::campaign::refresh(&mut player.player, &package, now)?;
                    Self::tower_bytes(Vec::new())
                },
            )?;
        }
        Ok(())
    }

    fn refresh_mainss(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_MAINSS, |player, package| {
            if let Some(package) = package {
                dtnext_rules::mainss::refresh(&mut player.player, package, now)?;
            }
            Ok(ShardReply { bytes: Bytes::new(), gzip: false })
        })?;
        Ok(())
    }

    fn refresh_act32side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if !self.resources.package.as_deref()
            .is_some_and(|package| dtnext_rules::act32side::rewarding(package, now))
        {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_ACT32SIDE, |player, package| {
            if let Some(package) = package {
                dtnext_rules::act32side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    fn refresh_act5d0(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if dtnext_rules::act5d0::edition_at(&package, now, true).is_some()
            || dtnext_rules::act5d0::retro_open(state)
        {
            self.commit_user_request_checked(uid, now, persist::OP_ACT5D0, |player, _| {
                dtnext_rules::act5d0::refresh(&mut player.player, &package, now)?;
                Self::tower_bytes(Vec::new())
            })?;
        }
        Ok(())
    }

    fn refresh_wolumonde(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        if !self.resources.package.as_deref().is_some_and(|package| {
            dtnext_rules::act11d0::missions_available(package, now)
        }) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_WOLUMONDE_REFRESH, |player, package| {
            if let Some(package) = package {
                dtnext_rules::mission::refresh_wolumonde(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    fn refresh_system_push(&mut self, uid: &str, ts: i64) -> Result<Option<Bytes>, ShardError> {
        let resources = self.resources.clone();
        let reply = self.commit_user_request_checked(uid, ts, persist::OP_SYSTEM_PUSH_REFRESH, |player, package| {
            let messages = dtnext_rules::system_push::refresh(
                &mut player.player, package, resources.crisis.as_deref(), resources.shop.as_deref(),
                resources.system_marquee.as_ref(), ts,
            )?;
            Self::tower_bytes(if messages.is_empty() { Vec::new() } else {
                serde_json::to_vec(&messages).map_err(|err| ShardError::internal(err.to_string()))?
            })
        })?;
        Ok((!reply.bytes.is_empty()).then_some(reply.bytes))
    }

    fn sync_push_message(&mut self, uid: &str, ts: i64) -> ShardResult {
        self.refresh_crisis_v2(uid, ts)?;
        let newspaper_push = self.refresh_act55side(uid, ts)?;
        let building_push = self.refresh_building_push(uid, ts)?;
        let tower_push = self.refresh_tower_push(uid, ts)?;
        let system_push = self.refresh_system_push(uid, ts)?;
        let sync_push = merge_account_push([newspaper_push, system_push, building_push, tower_push])?;
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        Ok(player.sync_push_message_reply(ts, sync_push.as_deref()))
    }

    /// 模块 #2：/building/sync（时间线 tick + 完整 building + 独立缓存）。
    fn building_sync(&mut self, uid: &str, ts: i64, accept_gzip: bool) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let mut prepared = player.player.fork();
        let resources = &self.resources;
        let changed = building::tick_elapsed(
            &mut prepared,
            building::BuildingTickResources {
                formulas: &resources.manufact_formulas,
                constants: &resources.building_constants,
                trading: &resources.trading,
                clue: &resources.clue,
                package: resources.package.as_deref(),
            },
            ts,
            persist::BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE,
        )
        .map_err(anyhow_to_shard)?;
        if changed {
            if let Some(store) = self.store.as_mut() {
                store
                    .append_checked(
                        ts,
                        uid,
                        persist::OP_BUILDING_ELAPSED_RECYCLE,
                        &[persist::BUILDING_ELAPSED_CONSTRUCTION_WAREHOUSE],
                    )
                    .map_err(anyhow_to_shard)?;
            }
            self.players
                .get_mut(uid)
                .expect("prepared building player")
                .publish_state(prepared);
        }
        let player = self.players.get_mut(uid).expect("prepared building player");
        Ok(player.building_sync_response(ts, accept_gzip))
    }

    fn settle_recycle_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_ids: &[String],
    ) -> ShardResult {
        self.commit_recycle_request(
            uid,
            now,
            persist::OP_SETTLE_RECYCLE_ROOM,
            serde_json::json!({"roomSlotIdList": room_slot_ids}),
            |player, package| player.settle_recycle_room_response(package, now, room_slot_ids),
        )
    }

    fn boost_recycle_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        costs: &[dtnext_rules::grant::RewardBundle],
    ) -> ShardResult {
        let cost_items: Vec<_> = costs
            .iter()
            .map(|cost| serde_json::json!({"id": cost.id, "count": cost.count, "type": cost.item_type}))
            .collect();
        self.commit_recycle_request(
            uid,
            now,
            persist::OP_BOOST_RECYCLE_ROOM,
            serde_json::json!({"roomSlotId": room_slot_id, "costItemList": cost_items}),
            |player, package| player.boost_recycle_room_response(package, now, room_slot_id, costs),
        )
    }

    /// 模块 #2：/building/settleManufacture（先写 WAL，再结算，响应带 delta）。
    fn settle_manufacture(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_ids: &[String],
        supplement: i64,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::SettleManufacture { room_slot_ids: room_slot_ids.into(), supplement })
    }

    /// 模块 #2：/building/assignChar（先写 WAL，再改房间槽位，响应带 delta）。
    fn assign_char(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        char_inst_ids: &[i64],
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_ASSIGN_CHAR,
            serde_json::json!({
                "roomSlotId": room_slot_id,
                "charInstIdList": char_inst_ids,
            }),
            None,
            |player, package| {
                player
                    .assign_char_response(now, room_slot_id, char_inst_ids, package)
                    .map_err(ShardError::from)
            },
        )
    }

    /// 模块 #2：/building/batchChangeWorkChar（先写 WAL，再批量换班，响应带 delta）。
    fn batch_change_work_char(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: Option<&str>,
        char_inst_ids: Option<&[i64]>,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_BATCH_CHANGE_WORK_CHAR,
            serde_json::json!({
                "roomSlotId": room_slot_id,
                "charInstIdList": char_inst_ids,
            }),
            None,
            |player, package| {
                player
                    .batch_change_work_char_response(now, room_slot_id, char_inst_ids, package)
                    .map_err(ShardError::from)
            },
        )
    }

    /// 模块 #2：/building/batchRestChar（先写 WAL，再清岗/补宿舍，响应带 delta）。
    fn batch_rest_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_ids: Option<&[i64]>,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_BATCH_REST_CHAR,
            serde_json::json!({ "charInstIdList": char_inst_ids }),
            None,
            |player, package| {
                player
                    .batch_rest_char_response(now, char_inst_ids, package)
                    .map_err(ShardError::from)
            },
        )
    }

    /// 模块 #2：/building/useOnePresetQueue（先写 WAL，再应用预设队列，响应带 delta）。
    fn use_one_preset_queue(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        index: Option<i64>,
    ) -> ShardResult {
        self.commit_building_scope_request(
            uid,
            now,
            OP_USE_ONE_PRESET_QUEUE,
            serde_json::json!({ "slotId": room_slot_id, "index": index }),
            None,
            |player, package| {
                player
                    .use_one_preset_queue_response(now, room_slot_id, index, package)
                    .map_err(ShardError::from)
            },
        )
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

    /// 模块 #2：/building/changeManufactureSolution（结算旧配方并切换产线）。
    fn change_manufacture_solution(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        target_formula_id: &str,
        solution_count: i64,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::ChangeManufactureSolution { room_slot_id, target_formula_id, solution_count })
    }

    /// 模块 #2：/building/buildRoom（建造房间并扣除成本）。
    fn build_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        room_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_BUILD_ROOM, |player, package| {
            player.build_room_response(now, room_slot_id, room_id, package).map_err(ShardError::from)
        })
    }

    /// 模块 #2：/building/upgradeRoom（升级房间并扣除成本）。
    fn upgrade_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_UPGRADE_ROOM, |player, package| {
            player.upgrade_room_response(now, room_slot_id, target_level, package).map_err(ShardError::from)
        })
    }

    /// 模块 #2：/building/completeUpgradeRoom（先写 WAL，再完成结算，响应 202 + delta）。
    fn complete_upgrade_room(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        target_level: i64,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_COMPLETE_UPGRADE_ROOM, |player, package| {
            player.complete_upgrade_room_response(now, room_slot_id, target_level, package).map_err(ShardError::from)
        })
    }

    /// 模块 #2：/building/degradeRoom（先写 WAL，再降级，响应带 delta）。
    fn degrade_room(&mut self, uid: &str, now: i64, room_slot_id: &str, target_level: Option<i64>) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_DEGRADE_ROOM, |player, package| {
            player.degrade_room_response(now, room_slot_id, target_level, package)
        })
    }

    /// 模块 #2：/building/changeBGM（先写 WAL，再校验音乐表并写 selected/inUse；未知音乐 → 400）。
    fn change_bgm(&mut self, uid: &str, now: i64, music_id: &str) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "musicId": music_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_CHANGE_BGM, &payload);
        let package = self.resources.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.change_bgm_response(music_id, package.as_deref())
    }

    /// /building/setBuildingAssist：候选态先结算旧副手，再持久化实际变更分区。
    fn set_building_assist(
        &mut self,
        uid: &str,
        now: i64,
        slot_type: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        let constants = self.resources.building_constants;
        self.commit_user_request_checked(uid, now, OP_SET_BUILDING_ASSIST, |player, package| {
            player.set_building_assist_response(package, &constants, now, slot_type, char_inst_id)
        })
    }

    /// /building/buyLabor：兑换前结算已有无人机充能。
    fn buy_labor(
        &mut self,
        uid: &str,
        now: i64,
        buy_count: Option<i64>,
        cost_ap: Option<i64>,
    ) -> ShardResult {
        self.commit_timed_building_request(uid, now, OP_BUY_LABOR, serde_json::json!({}), |player| {
            player.buy_labor_response(now, buy_count, cost_ap)
        })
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
        let payload =
            serde_json::json!({ "version": 2, "slotId": slot_id, "charInstId": char_inst_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_PRIVATE_DORM_OWNER, &payload);
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_private_dorm_owner_response(slot_id, char_inst_id)
    }

    fn clean_room_slot(&mut self, uid: &str, now: i64, room_slot_id: &str) -> ShardResult {
        self.commit_prepared_request_checked(
            uid,
            now,
            OP_CLEAR_CONSTRUCTION_SLOT,
            serde_json::json!({ "roomSlotId": room_slot_id }),
            |player, package| player.clean_room_slot_response(now, room_slot_id, package),
        )
    }

    /// 模块 #2：/building/settleSale（结算每个房间的全部贸易订单）。
    fn settle_sale(&mut self, uid: &str, now: i64, room_slot_ids: &[String]) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::SettleSale { room_slot_ids: room_slot_ids.into() })
    }

    /// 模块 #2：/building/deliveryOrder（交付单笔贸易订单）。
    fn delivery_order(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        order_id: Option<i64>,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::DeliveryOrder { slot_id, order_id })
    }

    /// 模块 #2：/building/deliveryBatchOrder（批量交付贸易订单）。
    fn delivery_batch_order(&mut self, uid: &str, now: i64, slot_list: &[String]) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::DeliveryBatchOrder { slot_list: slot_list.into() })
    }

    /// 模块 #2：/building/accelerateOrder（用无人机推进订单生产）。
    fn accelerate_order(
        &mut self,
        uid: &str,
        now: i64,
        slot_id: &str,
        order_id: Option<i64>,
        cost: Option<i64>,
    ) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::AccelerateOrder { slot_id, order_id, cost })
    }

    /// 会客室请求先结算时间，再处理库存及线索板变化。
    fn clue(&mut self, uid: &str, now: i64, op: &ClueOp) -> ShardResult {
        let clue = self.resources.clue.clone();
        self.commit_timed_building_request(uid, now, OP_CLUE, op.to_payload(), |player| {
            player.clue_response(now, op, &clue)
        })
    }

    /// 模块 #2：/building/gainIntimacy（先写 WAL，再给单名干员加信赖）。
    fn gain_intimacy(&mut self, uid: &str, now: i64, char_inst_id: i64) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "version":2,"maxFavor":self.resources.max_favor,"charInstId": char_inst_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_GAIN_INTIMACY, &payload);
        let basic = self.resources.max_favor;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.gain_intimacy_response(now, basic, char_inst_id)
    }

    /// 模块 #2：/building/gainAllIntimacy（在岗 + 助战各加一次）。
    fn gain_all_intimacy(&mut self, uid: &str, now: i64) -> ShardResult {
        let max_favor = self.resources.max_favor;
        self.commit_prepared_request_checked(
            uid, now, OP_GAIN_ALL_INTIMACY,
            serde_json::json!({"version":2,"maxFavor":max_favor}),
            |player, _| player.gain_all_intimacy_response(now, max_favor),
        )
    }

    /// 模块 #2：/building/gainAssistIntimacy（只领取指定干员的 assist 气泡）。
    fn gain_assist_intimacy(&mut self, uid: &str, now: i64, char_inst_id: i64) -> ShardResult {
        let max_favor = self.resources.max_favor;
        self.commit_prepared_request_checked(
            uid, now, OP_GAIN_ASSIST_INTIMACY,
            serde_json::json!({"version":3,"maxFavor":max_favor,"charInstId":char_inst_id}),
            |player, _| player.gain_assist_intimacy_response(now, max_favor, char_inst_id),
        )
    }

    /// 模块 #2：/building/confirmPrivateDormIntimacy（直接抬到信赖上限）。
    fn confirm_private_dorm_intimacy(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let max_favor = self.resources.max_favor;
        let payload =
            serde_json::json!({ "version":2,"charInstId": char_inst_id, "maxFavor": max_favor });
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
    fn get_thumbnail_url(&mut self, uid: &str, solution_ids: &[i64]) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.get_thumbnail_url_response(solution_ids)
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
        self.commit_timed_action(uid, now, building::timed::TimedAction::ChangeStrategy { slot_id, strategy })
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
        self.commit_timed_action(uid, now, building::timed::TimedAction::ChangeSaleSolution { slot_id, strategy, stock_limit })
    }

    /// 模块 #2：/building/deleteOrder（按 instId 从订单队列删除）。
    fn delete_order(&mut self, uid: &str, now: i64, slot_id: &str, order_id: i64) -> ShardResult {
        self.commit_timed_action(uid, now, building::timed::TimedAction::DeleteOrder { slot_id, order_id })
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
        let furniture = self.resources.furniture.clone();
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
        payload: &serde_json::Value,
    ) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let bytes = serde_json::to_vec(payload).unwrap_or_default();
        self.log_record(now, uid, OP_SAVE_DIY_PRESET_SOLUTION, &bytes);
        let furniture = self.resources.furniture.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.save_diy_preset_solution_response(payload, &furniture)
    }

    /// /building/changeDiySolution：普通宿舍氛围变化时先结算旧基建时钟。
    fn change_diy_solution(
        &mut self,
        uid: &str,
        now: i64,
        room_slot_id: &str,
        solution: &serde_json::Value,
    ) -> ShardResult {
        let furniture = self.resources.furniture.clone();
        self.commit_timed_building_request(
            uid,
            now,
            OP_CHANGE_DIY_SOLUTION,
            serde_json::json!({ "roomSlotId": room_slot_id, "solution": solution }),
            |player| player.change_diy_solution_response(now, room_slot_id, solution, &furniture),
        )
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
        self.commit_timed_action(uid, now, building::timed::TimedAction::AccelerateSolution { slot_id, cost })
    }

    /// 模块 #2：/building/upgradeSpecialization（开始或即时完成专精训练）。
    fn upgrade_specialization(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: Option<i64>,
        skill_index: Option<i64>,
        target_level: Option<i64>,
    ) -> ShardResult {
        let instant = self.specialization_time_zero;
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "skillIndex": skill_index,
            "targetLevel": target_level,
            "instant": instant,
        });
        self.commit_prepared_request_checked(
            uid,
            now,
            OP_UPGRADE_SPECIALIZATION,
            payload,
            |player, package| {
                player.upgrade_specialization_response(
                    now,
                    char_inst_id,
                    skill_index,
                    target_level,
                    instant,
                    package,
                )
            },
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
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "targetSkill": target_skill,
        });
        self.commit_prepared_request_checked(
            uid,
            now,
            OP_COMPLETE_UPGRADE_SPECIALIZATION,
            payload,
            |player, package| {
                player.complete_upgrade_specialization_response(now, char_inst_id, target_skill, package)
            },
        )
    }

    /// 社交：读好友名片（只读）。
    ///
    /// 详情模式恢复已有账号的状态库/WAL，不伪造陌生玩家资料。兼容列表/搜索模式仍对
    /// 非驻留账号使用种子投影，避免任意列表批量物化账号；该列表模式尚不保证冷账号实时性。

    /// 社交：写 pushFlags[key]（好友申请红点；WAL op=44）。

    /// 会客室：读一个账号的留言板内容（只读；玩家不在内存时用种子存档拼）。
    ///
    /// 返回 JSON：weeklyVisit / lastWeekVisit / lastWeekSpReward / lastShowTs，
    /// 由 reactor 拼进 getOthersMessageBoardContent 响应体（不修改对方状态）。

    /// 模块 #2：/building/visitBuilding（先写 WAL，再给访问方计访客信用）。

    /// 任务领奖在准备态完成，成功追加 WAL 后发布。
    fn confirm_mission(&mut self, uid: &str, now: i64, mission_id: &str) -> ShardResult {
        if dtnext_rules::mission::main_buff::is_mission_id(mission_id) {
            return self.commit_current_mission_request(
                uid,
                now,
                persist::OP_MAIN_BUFF,
                |player, package| player.confirm_mission_response(now, mission_id, package, false),
            );
        }
        self.commit_current_mission_request(
            uid,
            now,
            OP_CONFIRM_MISSION,
            |player, package| player.confirm_mission_response(now, mission_id, package, false),
        )
    }

    fn confirm_mission_list(&mut self, uid: &str, now: i64, mission_ids: &[String]) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_CONFIRM_MISSION_LIST,
            |player, package| player.confirm_mission_list_response(now, mission_ids, package),
        )
    }

    fn auto_confirm_missions(&mut self, uid: &str, now: i64, mission_type: &str) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_AUTO_CONFIRM_MISSIONS,
            |player, package| player.auto_confirm_missions_response(now, mission_type, package),
        )
    }

    fn confirm_mission_group(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_CONFIRM_MISSION_GROUP,
            |player, package| player.confirm_mission_group_response(now, group_id, package),
        )
    }

    /// 原生字段为 missionIds；保留 missionGroupIds 兼容旧请求。
    fn confirm_multi_group_mission_list(
        &mut self,
        uid: &str,
        now: i64,
        mission_ids: &[String],
        group_ids: &[String],
    ) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_CONFIRM_MULTI_GROUP_MISSION_LIST,
            |player, package| {
                player.confirm_multi_group_mission_list_response(
                    now,
                    mission_ids,
                    group_ids,
                    package,
                )
            },
        )
    }

    fn exchange_mission_rewards(&mut self, uid: &str, now: i64, reward_id: &str) -> ShardResult {
        self.commit_current_mission_request(
            uid,
            now,
            OP_EXCHANGE_MISSION_REWARDS,
            |player, package| player.exchange_mission_rewards_response(now, reward_id, package),
        )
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

    /// 模块 #5：/charBuild/upgradeSkill（按技能表扣费升级）。
    fn upgrade_skill(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        target_level: i64,
    ) -> ShardResult {
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "targetLevel": target_level,
        });
        self.commit_prepared_request_checked(uid, now, OP_UPGRADE_SKILL, payload, |player, package| {
            player.upgrade_skill_response(now, char_inst_id, target_level, package)
        })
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
        let package = self.resources.package.clone();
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
        self.commit_building_scope_request(
            uid,
            now,
            OP_CHANGE_CHAR_TEMPLATE,
            serde_json::json!({ "charInstId": char_inst_id, "templateId": template_id }),
            Some(char_inst_id),
            |player, package| {
                player.change_char_template_response(char_inst_id, template_id, package)
            },
        )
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
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.boost_potential_response(now, char_inst_id, item_id, target_rank, package.as_deref())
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
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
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

    /// 模块 #6：/charBuild/upgradeChar（结算旧基建技能，再喂经验卡升级）。
    fn upgrade_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        exp_mats: &[(String, i64)],
    ) -> ShardResult {
        self.commit_operator_growth_request(
            uid,
            now,
            OP_UPGRADE_CHAR,
            char_inst_id,
            |player, package| player.upgrade_char_response(now, char_inst_id, exp_mats, package),
        )
    }

    /// 模块 #6：/charBuild/evolveChar（精英化与基建技能切档一并提交）。
    fn evolve_char(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        dest_evolve_phase: i64,
    ) -> ShardResult {
        self.commit_operator_growth_request(
            uid,
            now,
            OP_EVOLVE_CHAR,
            char_inst_id,
            |player, package| {
                player.evolve_char_response(now, char_inst_id, dest_evolve_phase, package)
            },
        )
    }

    /// 模块 #6：/charBuild/evolveCharUseItem（精二直升券）。
    fn evolve_char_use_item(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
    ) -> ShardResult {
        self.commit_operator_growth_request(
            uid,
            now,
            OP_EVOLVE_CHAR_USE_ITEM,
            char_inst_id,
            |player, package| {
                player.evolve_char_use_item_response(char_inst_id, item_id, inst_id, now, package)
            },
        )
    }

    /// 模块 #6：/charBuild/upgradeCharLevelMaxUseItem（满级直升券）。
    fn upgrade_char_level_max_use_item(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        item_id: &str,
        inst_id: &str,
    ) -> ShardResult {
        self.commit_operator_growth_request(
            uid,
            now,
            OP_UPGRADE_CHAR_LEVEL_MAX_USE_ITEM,
            char_inst_id,
            |player, package| {
                player.upgrade_char_level_max_use_item_response(
                    char_inst_id,
                    item_id,
                    inst_id,
                    now,
                    package,
                )
            },
        )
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
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_equipment_response(char_inst_id, template_id, equip_id, package.as_deref())
    }

    /// 模块 #6：/charBuild/unlockEquipment（扣费并解锁模组）。
    fn unlock_equipment(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
    ) -> ShardResult {
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "equipId": equip_id,
            "templateId": template_id,
        });
        self.commit_prepared_request_checked(
            uid,
            now,
            OP_UNLOCK_EQUIPMENT,
            payload,
            |player, package| {
                player.unlock_equipment_response(now, char_inst_id, template_id, equip_id, package)
            },
        )
    }

    /// 模块 #6：/charBuild/upgradeEquipment（扣费并提升模组等级）。
    fn upgrade_equipment(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        template_id: Option<&str>,
        equip_id: &str,
        target_level: i64,
    ) -> ShardResult {
        let payload = serde_json::json!({
            "charInstId": char_inst_id,
            "equipId": equip_id,
            "targetLevel": target_level,
            "templateId": template_id,
        });
        self.commit_prepared_request_checked(
            uid,
            now,
            OP_UPGRADE_EQUIPMENT,
            payload,
            |player, package| {
                player.upgrade_equipment_response(
                    now,
                    char_inst_id,
                    template_id,
                    equip_id,
                    target_level,
                    package,
                )
            },
        )
    }
    /// 模块 #7：/homeTheme/change（先写 WAL，再校验主题白名单）。
    fn set_home_theme(&mut self, uid: &str, now: i64, theme_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let payload = serde_json::json!({ "themeId": theme_id });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        self.log_record(now, uid, OP_SET_HOME_THEME, &payload);
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.set_background_response(bg_id, package.as_deref())
    }

    /// 模块 #7：/setting/perf/setLowPower（先写 WAL，再写低电量开关）。
    fn bind_birthday(&mut self, uid: &str, now: i64, month: i64, day: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_BIND_BIRTHDAY, |player, _| {
            dtnext_rules::birthday::bind_birthday(&mut player.player, month, day)?;
            let part = player.take_delta_part();
            Self::tower_bytes(response::bind_birthday_body(part.as_bytes()))
        })
    }

    fn confirm_share_mission(&mut self, uid: &str, now: i64, share_mission_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_CONFIRM_SHARE_MISSION, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("分享任务数据未加载"))?;
            let items = dtnext_rules::share::confirm_share_mission(
                &mut player.player, package, now, share_mission_id,
            )?;
            let items = serde_json::to_vec(&items).map_err(|err| ShardError::internal(err.to_string()))?;
            let part = player.take_delta_part();
            Self::tower_bytes(response::confirm_share_mission_body(&items, part.as_bytes()))
        })
    }

    fn set_friend_private(&mut self, uid: &str, now: i64, enabled: bool) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_SET_FRIEND_PRIVATE, |player, _| {
            dtnext_rules::social_profile::set_friend_private(&mut player.player, enabled)?;
            let part = player.take_delta_part();
            Self::tower_bytes(response::set_friend_private_body(part.as_bytes()))
        })
    }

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
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.char_rotation_update_preset_response(preset_id, flag, data, package.as_deref())
    }

    /// 模块 #8：/quest/squadFormation（准备成功并写 WAL 后覆盖编队槽位；WAL op=89）。
    fn squad_formation(
        &mut self,
        uid: &str,
        now: i64,
        squad_id: i64,
        slots: &serde_json::Value,
    ) -> ShardResult {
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
        self.commit_quest_request(uid, now, OP_UNLOCK_HIDE_STAGE, |player, package| {
            player.unlock_hide_stage_response(stage_id, package, now)
        })
    }

    fn refresh_act19side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ACT19SIDE, |player, package| {
            if let Some(package) = package {
                dtnext_rules::act19side::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    /// 模块 #8：/quest/editStageSixStarTag（词条保存；WAL op=275）。
    fn edit_stage_six_star_tag(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        selected: &[String],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_EDIT_SIX_STAR_TAG, |player, package| {
            player.edit_stage_six_star_tag_response(stage_id, selected, package)
        })
    }

    /// 模块 #8：/quest/confirmSixStarReward（里程碑领奖；WAL op=276）。
    fn confirm_six_star_reward(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CONFIRM_SIX_STAR_REWARD, |player, package| {
            player.confirm_six_star_reward_response(now, group_id, reward_ids, package)
        })
    }

    /// /quest/finishStoryStage。参与全服签到计数的首通和分片统计一起提交。
    fn finish_story_stage(&mut self, uid: &str, now: i64, stage_id: &str) -> ShardResult {
        self.commit_checkin_story_stage(uid, now, stage_id)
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
        self.commit_mission_medal_request(
            uid,
            now,
            OP_MEDAL_REWARD,
            serde_json::json!({ "medalId": medal_id, "group": group }),
            |player, package| player.medal_reward_response(now, medal_id, group, package),
        )
    }

    fn medal_set_custom_data(
        &mut self,
        uid: &str,
        index: Option<&str>,
        data: &serde_json::Value,
    ) -> ShardResult {
        self.commit_mission_medal_request(
            uid,
            0,
            OP_MEDAL_SET_CUSTOM,
            serde_json::json!({ "index": index, "data": data }),
            |player, _| player.medal_set_custom_data_response(index, data),
        )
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
        let package = self.resources.package.clone();
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.edit_name_card_response(flag, content, package.as_deref())
    }

    /// 签到和团队领奖使用相同的准备、WAL、提交顺序。
    fn check_in(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_CHECK_IN, |player, package| {
            player.check_in_response(now, package)
        })
    }

    fn long_term_check_in_reward(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_LONG_TERM_CHECK_IN_REWARD, |player, package| {
            player.long_term_check_in_reward_response(now, group_id, package)
        })
    }

    fn activity_checkin(
        &mut self,
        uid: &str,
        now: i64,
        path: &str,
        body: &serde_json::Value,
    ) -> ShardResult {
        let resources = self.resources.clone();
        let vote = matches!(path, "/actcheckinvs/sign" | "/activity/actCheckinvs/sign");
        let id = body.get(if vote { "actId" } else { "activityId" }).and_then(serde_json::Value::as_str);
        let totals = id.and_then(|id| self.checkin_totals(id));
        let switch_releases = id.and_then(|id| resources.switch_releases.get(id));
        let seed = rand::random::<u64>();
        let action = |player: &mut PlayerWorker, package: Option<&Package>| {
            player.activity_checkin_response(
                now,
                path,
                body,
                package,
                switch_releases,
                totals.as_ref(),
                seed,
            )
        };
        if let Some(id) = id.filter(|_| vote) {
            let taste_choice = body.get("tasteChoice").and_then(serde_json::Value::as_i64).unwrap_or(0);
            self.commit_activity_vote_request(uid, now, id, taste_choice, action)
        } else {
            let operation = match path {
                "/activity/floatParade/raffle" => persist::OP_FLOAT_PARADE,
                _ => OP_ACTIVITY_CHECKIN,
            };
            self.commit_user_request_checked(uid, now, operation, action)
        }
    }

    fn cg_get_collection(&mut self, uid: &str) -> ShardResult {
        let list = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::cg_collection(&mut player.player)
        };
        let cg_list =
            serde_json::to_vec(&list).map_err(|err| ShardError::internal(err.to_string()))?;
        let part = self.tower_part(uid);
        Ok(ShardReply {
            bytes: Bytes::from(response::cg_get_collection_body(&cg_list, part.as_bytes())),
            gzip: false,
        })
    }

    fn cg_add_collection(&mut self, uid: &str, now: i64, cg_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_CG_COLLECTION, |player, package| {
            let package =
                package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验 CG"))?;
            let list = dtnext_rules::add_cg_collection(&mut player.player, package, cg_id)
                .map_err(ShardError::from)?;
            let cg_list =
                serde_json::to_vec(&list).map_err(|err| ShardError::internal(err.to_string()))?;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::cg_add_collection_body(&cg_list, part.as_bytes())),
                gzip: false,
            })
        })
    }

    fn cg_remove_collection(&mut self, uid: &str, now: i64, cg_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_CG_COLLECTION, |player, _package| {
            let list = dtnext_rules::remove_cg_collection(&mut player.player, cg_id)
                .map_err(ShardError::from)?;
            let cg_list =
                serde_json::to_vec(&list).map_err(|err| ShardError::internal(err.to_string()))?;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::cg_remove_collection_body(
                    &cg_list,
                    part.as_bytes(),
                )),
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
        self.commit_user_request_checked(uid, now, OP_MAINLINE_CLUE, move |player, package| {
            let package =
                package.ok_or_else(|| ShardError::internal("内容包未加载，无法校验主线线索"))?;
            if read {
                dtnext_rules::mark_mainline_clue_read(&mut player.player, package, clue_id)
            } else {
                dtnext_rules::mainline_clue::unlock_mainline_clue(&mut player.player, package, clue_id)
            }
            .map_err(ShardError::from)?;
            let part = player.take_delta_part();
            let body = if read {
                response::mainline_clue_read_body(part.as_bytes())
            } else {
                response::mainline_clue_unlock_body(part.as_bytes())
            };
            let body = activity_push::attach(&mut player.player, body, |path| path.starts_with("mainlineClue"))?;
            Ok(ShardReply {
                bytes: Bytes::from(body),
                gzip: false,
            })
        })
    }

    fn mainline_clue_rewards(&mut self, uid: &str, now: i64, ids: &[String]) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_MAINLINE_CLUE, |player, package| {
            let package = package
                .ok_or_else(|| ShardError::internal("内容包未加载，无法结算主线线索奖励"))?;
            let items =
                dtnext_rules::claim_mainline_clue_rewards(&mut player.player, package, now, ids)
                    .map_err(ShardError::from)?;
            let items = PlayerWorker::granted_items_json(&items)?;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::mainline_clue_rewards_body(
                    &items,
                    part.as_bytes(),
                )),
                gzip: false,
            })
        })
    }

    fn unlock_special_operator_node(
        &mut self,
        uid: &str,
        now: i64,
        inst_id: &str,
        node_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_UNLOCK_SPECIAL_OPERATOR_NODE,
            |player, package| {
                let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
                dtnext_rules::special_operator::unlock_training_node(
                    &mut player.player,
                    package,
                    now,
                    inst_id,
                    node_id,
                )
                .map_err(ShardError::from)?;
                let part = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::troop_unlock_special_operator_node_body(
                        part.as_bytes(),
                    )),
                    gzip: false,
                })
            },
        )
    }

    fn pin_special_operator(&mut self, uid: &str, now: i64, inst_id: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_PIN_SPECIAL_OPERATOR, |player, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包未加载"))?;
            let changed = dtnext_rules::special_operator::pin(&mut player.player, package, inst_id)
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
        self.commit_user_request(uid, now, OP_TEAM_COLLECTION_REWARD, |player, package| {
            player.team_collection_reward_response(now, reward_id, package)
        })
    }

    /// 模块 #10：/storyreview/markStoryAcceKnown（WAL op=102）。
    fn story_review_mark_acce_known(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_story_request(
            uid,
            now,
            OP_STORY_REVIEW_MARK_ACCE_KNOWN,
            serde_json::json!({}),
            |player, _| player.story_review_mark_acce_known_response(),
        )
    }

    /// 模块 #10：/storyreview/readStory（先写 WAL，再累加 rc / 事件驱动补建条目；WAL op=103）。
    fn story_review_read(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        self.commit_story_request(
            uid,
            now,
            OP_STORY_REVIEW_READ,
            serde_json::json!({ "storyId": story_id }),
            |player, package| player.story_review_read_response(now, story_id, package),
        )
    }

    /// 模块 #10：/storyreview/unlockStoryByCoin（先写 WAL，再扣碎片解锁；WAL op=104）。
    fn story_review_unlock(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        self.commit_story_request(
            uid,
            now,
            OP_STORY_REVIEW_UNLOCK_BY_COIN,
            serde_json::json!({ "storyId": story_id }),
            |player, package| player.story_review_unlock_response(now, story_id, package),
        )
    }

    /// 模块 #10：/storyreview/rewardGroup（先写 WAL，再发组奖励；WAL op=105）。
    fn story_review_reward_group(&mut self, uid: &str, now: i64, group_id: &str) -> ShardResult {
        self.commit_story_request(
            uid,
            now,
            OP_STORY_REVIEW_REWARD_GROUP,
            serde_json::json!({ "groupId": group_id }),
            |player, package| player.story_review_reward_group_response(now, group_id, package),
        )
    }

    /// 模块 #10：/storyreview/trailReward（先写 WAL，再发试玩奖励；WAL op=106）。
    fn story_review_trail_reward(
        &mut self,
        uid: &str,
        now: i64,
        group_id: &str,
        reward_ids: &[String],
    ) -> ShardResult {
        self.commit_story_request(
            uid,
            now,
            OP_STORY_REVIEW_TRAIL_REWARD,
            serde_json::json!({ "groupId": group_id, "rewardIdList": reward_ids }),
            |player, package| {
                player.story_review_trail_reward_response(now, group_id, reward_ids, package)
            },
        )
    }

    /// 模块 #10：/story/finishStory（先写 WAL，再写 status.flags；WAL op=107）。
    fn finish_story(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        if story_id == dtnext_rules::arkodc::GUIDE_STORY_ID {
            return self.commit_user_request_checked(
                uid,
                now,
                persist::OP_ARKODC,
                |player, package| {
                    let package =
                        package.ok_or_else(|| ShardError::unavailable("旅行小记内容包不可用"))?;
                    dtnext_rules::arkodc::finish_guide(&mut player.player, package, now)?;
                    player.finish_story_response(now, story_id, Some(package))
                },
            );
        }
        self.commit_prepared_request_checked(
            uid,
            now,
            OP_FINISH_STORY,
            serde_json::json!({ "storyId": story_id, "storyReviewVersion": 2 }),
            |player, package| player.finish_story_response(now, story_id, package),
        )
    }

    /// 模块 #12：/gacha/syncNormalGacha（WAL op=110）。
    fn recruit_sync(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_gacha_request(uid, now, OP_RECRUIT_SYNC, |staged, wal_payload| {
            let changed = {
                let player = &mut *staged;
                dtnext_rules::sync_normal_gacha(&mut player.player, now)
                    .map_err(ShardError::from)?
            };
            if changed {
                *wal_payload = Some(serde_json::json!({ "gachaVersion": 3 }));
            }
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
        let package = self.resources.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_CANCEL, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let tags = {
                let player = &mut *staged;
                dtnext_rules::cancel_normal_gacha(
                    &mut player.player,
                    &package,
                    now,
                    slot_id,
                    seed,
                    None,
                )
                .map_err(ShardError::from)?
            };
            let payload = serde_json::to_vec(
                &serde_json::json!({ "gachaVersion": 3, "slotId": slot_id, "tags": tags }),
            )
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
        let package = self.resources.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_BUY_SLOT, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let tags = {
                let player = &mut *staged;
                dtnext_rules::buy_recruit_slot(&mut player.player, &package, slot_id, seed, None)
                    .map_err(ShardError::from)?
            };
            let payload = serde_json::to_vec(
                &serde_json::json!({ "gachaVersion": 3, "slotId": slot_id, "tags": tags }),
            )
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
        let package = self.resources.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_NORMAL, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let start_record = {
                let player = &mut *staged;
                dtnext_rules::normal_gacha(
                    &mut player.player,
                    &package,
                    now,
                    slot_id,
                    tag_list,
                    duration,
                    seed,
                    None,
                )
                .map_err(ShardError::from)?
            };
            let payload = serde_json::to_vec(&serde_json::json!({
                "gachaVersion": 3,
                "slotId": slot_id,
                "tagList": tag_list,
                "duration": duration,
                "tags": start_record.tags,
                "selection": start_record.selection,
            }))
            .unwrap_or_default();
            *wal_payload = Some(
                serde_json::from_slice(&payload)
                    .map_err(|error| ShardError::internal(error.to_string()))?,
            );
            tracing::info!(slot_id, duration, tags = start_record.tags.len(), "normalGacha");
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
        self.commit_gacha_request(uid, now, OP_RECRUIT_BOOST, |staged, wal_payload| {
            {
                let player = &mut *staged;
                dtnext_rules::boost_normal_gacha(&mut player.player, now, slot_id)
                    .map_err(ShardError::from)?;
            }
            let payload =
                serde_json::to_vec(&serde_json::json!({ "gachaVersion": 3, "slotId": slot_id }))
                    .unwrap_or_default();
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
        let package = self.resources.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_FINISH, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::finish_normal_gacha(
                    &mut player.player,
                    &package,
                    now,
                    slot_id,
                    seed,
                    None,
                )
                .map_err(ShardError::from)?
            };
            let payload = serde_json::to_vec(&serde_json::json!({
                "gachaVersion": 3,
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

    fn refresh_recruit_only(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        if !dtnext_rules::recruit::recruit_only_entry_open(&package, now) {
            return Ok(());
        }
        self.commit_user_request_checked(uid, now, persist::OP_RECRUIT_ONLY, |player, _| {
            dtnext_rules::recruit::refresh_recruit_only(&mut player.player, &package, now)?;
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    /// 模块 #12：/gacha/refreshTags（WAL op=116）。
    fn recruit_refresh_tags(&mut self, uid: &str, now: i64, slot_id: i64) -> ShardResult {
        let package = self.resources.package.clone();
        self.commit_gacha_request(uid, now, OP_RECRUIT_REFRESH_TAGS, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理招募请求"))?;
            let seed = rand::random::<u64>();
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::recruit::refresh_normal_tags_at(
                    &mut player.player,
                    &package,
                    slot_id,
                    now,
                    seed,
                    None,
                )
                .map_err(ShardError::from)?
            };
            let mut payload = serde_json::to_value(&outcome)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            payload["gachaVersion"] = serde_json::json!(3);
            payload["slotId"] = serde_json::json!(slot_id);
            *wal_payload = Some(payload);
            let push = outcome.guaranteed_tag().map(|tag| {
                serde_json::json!([{
                    "path": "recruitOnlyChangeTag",
                    "payload": { "tagId": tag.to_string() }
                }])
                .to_string()
            });
            tracing::info!(slot_id, consumed = outcome.stock.is_some(), "refreshTags");
            let player = &mut *staged;
            let part = player.take_delta_part();
            Ok(ShardReply {
                bytes: Bytes::from(response::refresh_tags_body(
                    push.as_deref().map(str::as_bytes),
                    part.as_bytes(),
                )),
                gzip: false,
            })
        })
    }

    /// 开服连签奖励以已验证分区写入当前 WAL 镜像。
    fn chain_login_reward(&mut self, uid: &str, now: i64, index: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_ACTIVITY_CHECKIN, |player, package| {
            player.chain_login_reward_response(now, index, package)
        })
    }

    /// 开服连签终奖以已验证分区写入当前 WAL 镜像。
    fn chain_login_final_rewards(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_ACTIVITY_CHECKIN, |player, package| {
            player.chain_login_final_rewards_response(now, package)
        })
    }

    /// 开服累计签到奖励以已验证分区写入当前 WAL 镜像。
    fn open_server_checkin_reward(&mut self, uid: &str, now: i64, index: i64) -> ShardResult {
        self.commit_user_request_checked(uid, now, OP_ACTIVITY_CHECKIN, |player, package| {
            player.open_server_checkin_reward_response(now, index, package)
        })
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

    fn template_trap_set_trap_squad(
        &mut self,
        uid: &str,
        now: i64,
        trap_domain_id: Option<&str>,
        trap_squad: Option<&[String]>,
    ) -> ShardResult {
        self.commit_staged_request(uid, |player, package| {
            let outcome = dtnext_rules::template_trap::submit_trap_squad(
                &mut player.player, package, now, trap_domain_id, trap_squad,
            )?;
            let part = player.take_delta_part();
            let mut response = Vec::new();
            let echo = if outcome.applied {
                let payload = serde_json::to_vec(&serde_json::json!({
                    "trapDomainId": trap_domain_id.unwrap_or_default(),
                    "trapSquad": trap_squad.unwrap_or_default(),
                })).map_err(|error| ShardError::internal(error.to_string()))?;
                response.extend_from_slice(&payload[..payload.len() - 1]);
                Some(payload)
            } else {
                response.extend_from_slice(b"{\"result\":1");
                None
            };
            response.extend_from_slice(b",\"playerDataDelta\":{");
            response.extend_from_slice(part.as_bytes());
            response.extend_from_slice(b"}}");
            tracing::info!(?trap_domain_id, applied = outcome.applied, changed = outcome.changed, "setTrapSquad");
            Ok((Self::tower_bytes(response)?, echo.filter(|_| outcome.changed)))
        }, |worker, _, (reply, payload)| {
            if let (Some(payload), Some(store)) = (payload, worker.store.as_mut()) {
                store.append_checked(now, uid, OP_TEMPLATE_TRAP_SET_SQUAD, &payload)
                    .map_err(anyhow_to_shard)?;
            }
            Ok(reply)
        })
    }

    /// 模块 #16：/performanceStory/startStory（WAL op=128）。
    fn performance_story_start(&mut self, uid: &str, now: i64, story_id: &str) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.resources.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let changed = dtnext_rules::start_story(&mut staged.player, package.as_deref(), story_id)
            .map_err(ShardError::from)?;
        let part = staged.take_delta_part();
        let reply = ShardReply {
            bytes: Bytes::from(response::performance_story_start_story_body(
                part.as_bytes(),
            )),
            gzip: false,
        };
        if changed {
            let payload = serde_json::to_vec(&serde_json::json!({ "storyId": story_id }))
                .map_err(|error| ShardError::internal(error.to_string()))?;
            if let Some(store) = self.store.as_mut() {
                store
                    .append_checked(now, uid, OP_PERFORMANCE_STORY_START, &payload)
                    .map_err(anyhow_to_shard)?;
            }
        }
        let player = self.players.get_mut(uid).expect("player was prepared");
        player.player = staged.player;
        if changed {
            player.invalidate_responses();
        }
        tracing::info!(story_id, changed, "startPerformanceStory");
        Ok(reply)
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

    /// 取玩家 delta 内层（无脏分区时空增量）。
    fn tower_part(&mut self, uid: &str) -> String {
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.take_delta_part()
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
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
        let gacha = self.resources.gacha.clone();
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
        if matches!(kind, dtnext_rules::ShopListKind::High | dtnext_rules::ShopListKind::Classic) {
            rotated |= dtnext_rules::template_shop::refresh_firework_exchange(&mut prepared)?;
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
        let tables = self.resources.shop.clone().unwrap_or_default();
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

    fn purchase_restrictions(&self, uid: &str) -> impl Iterator<Item = &dtnext_core::config::PurchaseRestrictions> {
        self.purchase_restrictions.get("*").into_iter()
            .chain(self.purchase_restrictions.get(uid).filter(|_| uid != "*"))
    }

    fn require_purchase_allowed(&self, uid: &str, id: &str, gacha: bool) -> Result<(), ShardError> {
        let blocked = self.purchase_restrictions(uid).any(|rules| if gacha {
            rules.gacha.contains(id)
        } else if id.starts_with("CS_") {
            let canonical = dtnext_rules::shop_buy::strip_revision_suffix(id);
            rules.shop.iter().any(|banned| dtnext_rules::shop_buy::strip_revision_suffix(banned) == canonical)
        } else {
            rules.shop.contains(id)
        });
        if blocked {
            return Err(RuleError::bad_request(if gacha { "该寻访池已停用" } else { "该商品已暂停销售" }).into());
        }
        Ok(())
    }

    fn shop_check_forbidden(&mut self, uid: &str) -> ShardResult {
        use std::collections::BTreeSet;
        let mut gacha = BTreeSet::new();
        let mut shop = BTreeSet::new();
        for restrictions in self.purchase_restrictions(uid) {
            gacha.extend(restrictions.gacha.iter());
            shop.extend(restrictions.shop.iter());
        }
        Self::tower_bytes(serde_json::to_vec(&serde_json::json!({"gacha":gacha,"shop":shop}))
            .map_err(|err| ShardError::internal(err.to_string()))?)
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
        player.publish_state(prepared);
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
        self.require_purchase_allowed(uid, good_id, false)?;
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
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
        let gacha = self.resources.gacha.clone();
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

    /// 源石档位领取已付款收据，开发模式例外。
    fn shop_buy_cash_good(&mut self, uid: &str, now: i64, good_id: &str) -> ShardResult {
        if !self.shop_free_cash {
            return self.shop_claim_paid_good(uid, now, good_id, true);
        }
        self.require_purchase_allowed(uid, good_id, false)?;
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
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
        Self::tower_bytes(response::shop_buy_cash_good_body(&items, part.as_bytes()))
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
        self.require_purchase_allowed(uid, good_id, false)?;
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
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
        for id in goods.as_array().into_iter().flatten().filter_map(|row| row["id"].as_str()) {
            self.require_purchase_allowed(uid, id, false)?;
        }
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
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
        self.require_purchase_allowed(uid, good_id, false)?;
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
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

    /// /shop/buyGachaSkinGood：提交实际抽中的奖励，WAL 不重新抽样。
    fn shop_buy_gacha_skin_good(&mut self, uid: &str, now: i64, good_id: &str) -> ShardResult {
        self.require_purchase_allowed(uid, good_id, false)?;
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
        let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let outcome = dtnext_rules::buy_gacha_skin_good(
            &mut prepared, package.as_deref(), &tables, now, good_id, rand::random(),
        )?;
        let skin_id = serde_json::to_vec(&outcome.skin_id)
            .map_err(|err| ShardError::internal(err.to_string()))?;
        let items = Self::granted_items_json(&outcome.items)?;
        self.commit_shop_result(uid, now, OP_SHOP_BUY_GACHA_SKIN_GOOD, &outcome, prepared,
            serde_json::json!({"goodId":good_id,"skinId":outcome.skin_id}))?;
        let delta = self.tower_part(uid);
        Self::tower_bytes(response::shop_buy_gacha_skin_good_body(&skin_id, &items, delta.as_bytes()))
    }

    /// 付费组合包领取订单收据，显式零价组合包可直接领取。
    fn shop_buy_gp_good(&mut self, uid: &str, now: i64, good_id: &str) -> ShardResult {
        if !self.shop_free_cash && !self.resources.shop.as_deref()
            .is_some_and(|tables| dtnext_rules::shop_buy::gp_good_is_free(tables, good_id))
        {
            return self.shop_claim_paid_good(uid, now, good_id, false);
        }
        self.require_purchase_allowed(uid, good_id, false)?;
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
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
        Self::tower_bytes(response::shop_buy_gp_good_body(&items, part.as_bytes()))
    }

    /// 模块 #19：/shop/buyGPGoodWithTicket（组合包票券按 Usage 里的价格抵扣）。
    fn shop_buy_gp_good_with_ticket(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        ticket_id: &str,
    ) -> ShardResult {
        self.require_purchase_allowed(uid, good_id, false)?;
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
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
        let Some(package) = self.resources.package.clone() else {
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
        self.require_purchase_allowed(uid, good_id, false)?;
        let package = self.resources.package.clone();
        let tables = self.resources.shop.clone().unwrap_or_default();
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
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(&mut PlayerWorker, Option<&Package>) -> ShardResult,
    ) -> ShardResult {
        let initial = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let package = self.resources.package.clone();
        let mut staged = PlayerWorker::new(initial, package.clone());
        let reply = action(&mut staged, package.as_deref())?;
        let player = self.players.get_mut(uid).expect("crisis player prepared");
        let receipt =
            shop_wal::receipt(&mut player.player, &mut staged.player).map_err(anyhow_to_shard)?;
        let changed = receipt
            .get("ops")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|ops| !ops.is_empty());
        if changed {
            let payload =
                serde_json::to_vec(&serde_json::json!({"crisisVersion":1,"receipt":receipt}))
                    .map_err(|e| ShardError::internal(e.to_string()))?;
            if let Some(store) = self.store.as_mut() {
                store
                    .append_checked(now, uid, op, &payload)
                    .map_err(anyhow_to_shard)?;
            }
        }
        let player = self.players.get_mut(uid).expect("crisis player prepared");
        player.publish_state(staged.player);
        Ok(reply)
    }

    fn crisis_get_info(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_GET_INFO, |player, package| {
            let out = dtnext_rules::crisis::v1_get_info(&mut player.player, package, &tables, now)
                .map_err(ShardError::from)?;
            let data =
                serde_json::to_vec(&out.data).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_get_info_body(
                out.ts,
                &data,
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: &str,
        rune: Vec<String>,
        used_assist: bool,
        stage_type: Option<i64>,
        start_ts: Option<i64>,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        let battle_id = random_battle_id();
        self.crisis_transaction(uid, now, OP_CRISIS_BATTLE_START, |player, _| {
            dtnext_rules::crisis::v1_battle_start_live(
                &mut player.player,
                &tables,
                now,
                stage_id,
                &rune,
                used_assist,
                &battle_id,
                stage_type,
                start_ts,
            )
            .map_err(ShardError::from)?;
            let id =
                serde_json::to_vec(&battle_id).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_battle_start_body(
                0,
                &id,
                br#""""#,
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_battle_finish(&mut self, uid: &str, now: i64, data: &str) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        let season_id = tables.v1_season_id();
        self.crisis_transaction(uid, now, OP_CRISIS_BATTLE_FINISH, |player, package| {
            let out = dtnext_rules::crisis::v1_battle_finish_live(
                &mut player.player,
                &tables,
                now,
                data,
            )
            .map_err(ShardError::from)?;
            if let Some(package) = package.filter(|_| out.cleared) {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(&mut player.player, package, now, &season_id)
                    .map_err(ShardError::from)?;
            }
            let update = serde_json::to_vec(
                &serde_json::json!({
                    "point": {"before": out.before, "after": out.after},
                    "completeness": {"before": out.completeness_before, "after": out.completeness_after},
                    "unlocked": out.unlocked,
                }),
            )
            .map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_battle_finish_body(
                0,
                out.score,
                &update,
                out.ts,
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_challenge_reward(
        &mut self,
        uid: &str,
        now: i64,
        season_id: &str,
        task_id: Option<&str>,
        point_id: Option<i64>,
        claim_all: bool,
        stage_type: i64,
    ) -> ShardResult {
        use dtnext_rules::crisis::{StageKind, V1Claim};

        let tables = self.resources.crisis.clone().unwrap_or_default();
        let kind = StageKind::try_from(stage_type).map_err(ShardError::from)?;
        let (op, claim) = match (claim_all, point_id, task_id) {
            (true, _, _) => (OP_CRISIS_CHALLENGE_REWARD_ALL, V1Claim::All),
            (_, Some(point), _) => (OP_CRISIS_CHALLENGE_REWARD_POINT, V1Claim::Point(point)),
            (_, _, Some(task)) => (OP_CRISIS_CHALLENGE_REWARD_TASK, V1Claim::Task(task)),
            _ => return Err(ShardError::from(dtnext_rules::RuleError::bad_request("缺少危机合约 V1 挑战标识"))),
        };
        self.crisis_transaction(uid, now, op, |player, package| {
            let out = dtnext_rules::crisis::v1_claim_live(
                &mut player.player, package, &tables, now, season_id, kind, claim,
            )
            .map_err(ShardError::from)?;
            if let Some(package) = package.filter(|_| !out.is_empty()) {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(
                    &mut player.player, package, now, &tables.v1_season_id(),
                ).map_err(ShardError::from)?;
            }
            let items = Self::granted_items_json(&out)?;
            let part = player.take_delta_part();
            Self::tower_bytes(match op {
                OP_CRISIS_CHALLENGE_REWARD_ALL => {
                    response::crisis_challenge_reward_all_body(&items, part.as_bytes())
                }
                OP_CRISIS_CHALLENGE_REWARD_POINT => {
                    response::crisis_challenge_reward_point_body(
                        point_id.expect("point claim"), &items, part.as_bytes(),
                    )
                }
                _ => {
                    let task = serde_json::to_vec(task_id.expect("task claim"))
                        .map_err(|e| ShardError::internal(e.to_string()))?;
                    response::crisis_challenge_reward_task_body(&task, &items, part.as_bytes())
                }
            })
        })
    }

    fn crisis_get_good_list(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        let package = self.resources.package.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::crisis::shop::list(
            &mut player.player,
            package.as_deref(),
            &tables,
            now,
            false,
        )
        .map_err(ShardError::from)?;
        Self::crisis_good_list_bytes(&body, &player.take_delta_part(), false)
    }

    fn crisis_buy_goods(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        count: i64,
        perm: Option<i64>,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_BUY_GOODS, |player, package| {
            let out = dtnext_rules::crisis::shop::buy(
                &mut player.player,
                package,
                &tables,
                now,
                false,
                good_id,
                count,
                perm,
            )
            .map_err(ShardError::from)?;
            Self::tower_bytes(response::crisis_buy_goods_body(
                &Self::granted_items_json(&out.items)?,
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_get_all_items(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_GET_ALL_ITEMS, |player, package| {
            let (items, shop, boxes) = dtnext_rules::crisis::v1_get_all_items_live(
                &mut player.player, package, &tables, now,
            ).map_err(ShardError::from)?;
            let shop = serde_json::to_vec(&shop).map_err(|e| ShardError::internal(e.to_string()))?;
            let boxes = serde_json::to_vec(&boxes).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_get_all_items_body(
                &Self::granted_items_json(&items)?, &shop, &boxes, player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_unlock_map_rank(&mut self, uid: &str, now: i64, map_id: &str, level: Option<i64>) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_UNLOCK_MAP_RANK, |player, package| {
            let items = dtnext_rules::crisis::v1_unlock_map_rank_live(
                &mut player.player, package, &tables, now, map_id, level,
            ).map_err(ShardError::from)?;
            Self::tower_bytes(response::crisis_unlock_map_rank_body(
                &Self::granted_items_json(&items)?,
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_unlock_rune(
        &mut self,
        uid: &str,
        now: i64,
        season_id: &str,
        stage_id: Option<&str>,
        rune_ids: &[String],
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_UNLOCK_RUNE, |player, package| {
            dtnext_rules::crisis::v1_unlock_rune_live(
                &mut player.player,
                &tables,
                now,
                season_id,
                stage_id,
                rune_ids,
            )
            .map_err(ShardError::from)?;
            if let Some(package) = package {
                dtnext_rules::medal_progress::settle_crisis_v1_medals(
                    &mut player.player, package, now, &tables.v1_season_id(),
                ).map_err(ShardError::from)?;
            }
            Self::tower_bytes(response::crisis_unlock_rune_body(
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_good_list_bytes(body: &serde_json::Value, part: &str, v2: bool) -> ShardResult {
        let permanent = serde_json::to_vec(&body["permanent"])
            .map_err(|e| ShardError::internal(e.to_string()))?;
        let season =
            serde_json::to_vec(&body["season"]).map_err(|e| ShardError::internal(e.to_string()))?;
        let progress = serde_json::to_vec(&body["progressGoodList"])
            .map_err(|e| ShardError::internal(e.to_string()))?;
        Self::tower_bytes(if v2 {
            response::crisis_v2_get_good_list_body(&permanent, &season, &progress, part.as_bytes())
        } else {
            response::crisis_get_good_list_body(&permanent, &season, &progress, part.as_bytes())
        })
    }

    fn refresh_crisis_v2(&mut self, uid: &str, now: i64) -> std::result::Result<(), ShardError> {
        let Some(tables) = self.resources.crisis.clone() else {
            return Ok(());
        };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        if !dtnext_rules::crisis::v2_needs_refresh(&mut player.player, &tables, now) {
            return Ok(());
        }
        self.crisis_transaction(uid, now, OP_CRISIS_V2_GET_INFO, |player, _| {
            dtnext_rules::crisis::v2_refresh(&mut player.player, &tables, now)
                .map_err(ShardError::from)?;
            Ok(ShardReply { bytes: Bytes::new(), gzip: false })
        })?;
        Ok(())
    }

    fn crisis_v2_get_info(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_GET_INFO, |player, _| {
            let info = dtnext_rules::crisis::v2_get_info(&mut player.player, &tables, now)
                .map_err(ShardError::from)?;
            let info = serde_json::to_vec(&info).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_v2_get_info_body(
                now,
                &info,
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_v2_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        map_id: &str,
        rune_slots: &[String],
        squad: &serde_json::Value,
        assist: &serde_json::Value,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        let battle_id = random_battle_id();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_BATTLE_START, |player, _| {
            dtnext_rules::crisis::v2_battle_start_live(
                &mut player.player, &tables, now, map_id, rune_slots, squad, assist, &battle_id,
            )
            .map_err(ShardError::from)?;
            let id =
                serde_json::to_vec(&battle_id).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_v2_battle_start_body(
                0,
                &id,
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_v2_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        encrypted: &str,
        battle_data: &serde_json::Value,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_BATTLE_FINISH, |player, package| {
            let out = dtnext_rules::crisis::v2_battle_finish(
                &mut player.player, package, &tables, now, encrypted, Some(battle_data),
            )
            .map_err(ShardError::from)?;
            let map = serde_json::to_vec(&out.map_id).unwrap();
            let runes = serde_json::to_vec(&out.rune_ids).unwrap();
            let record = serde_json::to_vec(&out.score_record).unwrap();
            let current = serde_json::to_vec(&out.score_current).unwrap();
            let count = serde_json::to_vec(&out.rune_count).unwrap();
            let comment_new = serde_json::to_vec(&out.comment_new).unwrap();
            let comment_old = serde_json::to_vec(&out.comment_old).unwrap();
            Self::tower_bytes(response::crisis_v2_battle_finish_body(
                0, &map, &runes, out.is_new_record, &record, &current, &count,
                &comment_new, &comment_old, out.ts, player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_v2_get_snapshot(&mut self, uid: &str) -> ShardResult {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let body = dtnext_rules::crisis::v2_get_snapshot(&mut player.player);
        let simple = serde_json::to_vec(&body["simple"]).unwrap();
        let detail = serde_json::to_vec(&body["detail"]).unwrap();
        Self::tower_bytes(response::crisis_v2_get_snapshot_body(
            &simple,
            &detail,
            player.take_delta_part().as_bytes(),
        ))
    }

    fn crisis_v2_get_good_list(&mut self, uid: &str, now: i64) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_GET_GOOD_LIST, |player, package| {
            dtnext_rules::crisis::v2_check_entry(&mut player.player).map_err(ShardError::from)?;
            dtnext_rules::crisis::shop::refresh_v2_progress(&mut player.player, &tables, now)
                .map_err(ShardError::from)?;
            let body = dtnext_rules::crisis::shop::list(
                &mut player.player, package, &tables, now, true,
            )
            .map_err(ShardError::from)?;
            Self::crisis_good_list_bytes(&body, &player.take_delta_part(), true)
        })
    }

    fn crisis_v2_buy_good(
        &mut self,
        uid: &str,
        now: i64,
        good_id: &str,
        count: i64,
        perm: Option<i64>,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(uid, now, OP_CRISIS_V2_BUY_GOOD, |player, package| {
            dtnext_rules::crisis::v2_check_entry(&mut player.player).map_err(ShardError::from)?;
            let items = dtnext_rules::crisis::shop::buy_v2(
                &mut player.player, package, &tables, now, good_id, count, perm,
            )
            .map_err(ShardError::from)?;
            let items = serde_json::to_vec(&items).map_err(|e| ShardError::internal(e.to_string()))?;
            Self::tower_bytes(response::crisis_v2_buy_good_body(
                &items,
                player.take_delta_part().as_bytes(),
            ))
        })
    }

    fn crisis_v2_confirm_missions(
        &mut self,
        uid: &str,
        now: i64,
        map_id: Option<&str>,
        missions: serde_json::Value,
    ) -> ShardResult {
        let tables = self.resources.crisis.clone().unwrap_or_default();
        self.crisis_transaction(
            uid,
            now,
            OP_CRISIS_V2_CONFIRM_MISSIONS,
            |player, package| {
                let out = dtnext_rules::crisis::v2_confirm_missions(
                    &mut player.player,
                    package,
                    &tables,
                    now,
                    map_id,
                    &missions,
                )
                .map_err(ShardError::from)?;
                let rewards = Self::granted_items_json(&out.items)?;
                Self::tower_bytes(response::crisis_v2_confirm_missions_body(
                    &rewards,
                    player.take_delta_part().as_bytes(),
                ))
            },
        )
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
        self.require_purchase_allowed(uid, pool_id, true)?;
        let package = self.resources.package.clone();
        let gacha = self.resources.gacha.clone();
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
        self.require_purchase_allowed(uid, pool_id, true)?;
        let package = self.resources.package.clone();
        let gacha = self.resources.gacha.clone();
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
        let gacha = self.resources.gacha.clone();
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let detail = dtnext_rules::pool_detail(gacha.as_deref(), &mut player.player, pool_id)
            .map_err(ShardError::from)?;
        let has_rate_up =
            dtnext_rules::gacha::pool_has_rate_up(gacha.as_deref(), &mut player.player, pool_id)
                .map_err(ShardError::from)?;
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
        let package = self.resources.package.clone();
        let gacha = self.resources.gacha.clone();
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
                    now,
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
        self.require_purchase_allowed(uid, pool_id, true)?;
        let package = self.resources.package.clone();
        let gacha = self.resources.gacha.clone();
        self.commit_gacha_request(uid, now, OP_GACHA_FREE_CHAR, |staged, wal_payload| {
            let package = package
                .clone()
                .ok_or_else(|| ShardError::internal("内容包未加载，无法处理寻访请求"))?;
            let gacha = gacha.clone();
            let outcome = {
                let player = &mut *staged;
                dtnext_rules::gacha::claim_free_char_v4(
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
                let payload = serde_json::to_vec(
                    &serde_json::json!({ "poolId": pool_id, "gachaVersion": 4 }),
                )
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

    fn template_shop_get_good_list(&mut self, uid: &str, now: i64, shop_id: &str) -> ShardResult {
        if shop_id == "shop_act38side" {
            self.refresh_act38side(uid, now)?;
        }
        let tables = self
            .resources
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
        self.require_purchase_allowed(uid, good_id, false)?;
        let tables = self
            .resources
            .template_shop
            .clone()
            .ok_or_else(|| ShardError::unavailable("模板商店目录未加载"))?;
        let package = self.resources.package.clone();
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
        player.publish_state(staged.player);
        tracing::info!(
            shop_id,
            good_id,
            count,
            price = outcome.price,
            "templateShop buyGood"
        );
        Ok(reply)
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
        let package = self.resources.package.clone();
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
                    is_retro: false,
                },
                squad,
                &battle_id,
            )
            .map_err(ShardError::from)?;
            if outcome.result == 0 {
                if let Some(provider) =
                    provider_uid.filter(|value| !value.is_empty() && *value != uid)
                {
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "providerUid"],
                        serde_json::json!(provider),
                    )
                    .map_err(ShardError::from)?;
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "providerIsFriend"],
                        serde_json::json!(provider_is_friend),
                    )
                    .map_err(ShardError::from)?;
                }
            }
            (outcome, prepared)
        };
        if outcome.result == 0 {
            let campaign_kind =
                prepared.get_i64(&["dnExt", "battle", "pendingBattle", "campaignKind"]);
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
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_CAMPAIGN_V2_BATTLE_START, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.publish_state(prepared);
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
        let package = self.resources.package.clone();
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
            if outcome.applied
                && outcome.complete_state >= 2
                && outcome.assist_friend
                && !outcome.is_practice
                && !outcome.is_replay
            {
                if let (Some(package), Some(battle_id)) = (
                    package.as_deref(),
                    pending
                        .as_ref()
                        .and_then(|value| value.get("battleId"))
                        .and_then(serde_json::Value::as_str)
                        .filter(|value| !value.is_empty()),
                ) {
                    let provider = pending
                        .as_ref()
                        .filter(|value| {
                            value
                                .get("providerIsFriend")
                                .and_then(serde_json::Value::as_bool)
                                == Some(true)
                        })
                        .and_then(|value| value.get("providerUid"))
                        .and_then(serde_json::Value::as_str)
                        .filter(|value| !value.is_empty() && *value != uid);
                    dtnext_rules::social_events::apply(
                        &mut prepared,
                        package,
                        uid,
                        now,
                        "assist",
                        &serde_json::json!({"event": battle_id, "target": provider}),
                    )
                    .map_err(ShardError::from)?;
                    let paths: [(&str, &[&str]); 3] = [
                        ("credit", &["dnExt", "socialCredit"]),
                        ("outbox", &["dnExt", "socialOutbox"]),
                        ("yesterdayReward", &["social", "yesterdayReward"]),
                    ];
                    for (key, path) in paths {
                        if let Some(value) = prepared.get(path) {
                            social_patch.insert(key.to_string(), value);
                        }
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
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_CAMPAIGN_V2_BATTLE_FINISH, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.publish_state(prepared);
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
            }]))
            .unwrap_or_default()
        } else {
            b"[]".to_vec()
        };
        tracing::info!(
            stage_id = outcome.stage_id.as_deref().unwrap_or(""),
            applied = outcome.applied,
            result = outcome.result,
            complete_state = outcome.complete_state,
            "campaignV2 battleFinish"
        );
        let push_message = Self::equipment_mission_push(&outcome.equip_missions);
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
            push_message.as_deref(),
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
            None,
            part.as_bytes(),
        ))
    }

    /// /quest/battleStart 成功后提交开战凭证和已扣除的费用。
    fn quest_battle_start(
        &mut self,
        uid: &str,
        now: i64,
        stage_id: Option<&str>,
        start_ts: Option<i64>,
        use_practice_ticket: bool,
        squad: &serde_json::Value,
        assist_friend: Option<&str>,
        provider_uid: Option<&str>,
        provider_is_friend: bool,
        native_assist: Option<&NativeQuestAssist>,
        is_replay: bool,
        is_retro: bool,
        six_star_tags: Option<&[String]>,
        act24_id: Option<&str>,
        auto_deploy: Option<dtnext_rules::battle::continuous::AutoDeploy>,
    ) -> ShardResult {
        let package = self.resources.package.clone();
        let battle_id = training_battle_id(now, uid);
        let stage = stage_id.unwrap_or("").trim();
        let start_ts = start_ts.filter(|ts| *ts > 0);
        let start_key = (auto_deploy.is_none() && act24_id.is_none()).then(|| serde_json::json!([
            start_ts, stage, use_practice_ticket, squad, assist_friend, provider_uid,
            is_replay, is_retro, six_star_tags,
        ]));
        let stale_assist = native_assist.is_some_and(|assist| assist.stale);
        if act24_id.is_none() {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let login_time = dtnext_rules::tower::login_time_of(&mut player.player);
            if let Some(pending) = dtnext_rules::ext::ext_get(&mut player.player, &["battle", "pendingBattle"])
                .filter(|pending| pending["entry"].as_str() == Some("quest")
                    && pending.pointer("/act24side/activityId").is_none()
                    && pending["loginTime"].as_i64() == Some(login_time))
            {
                let settled = pending["settled"].as_i64() == Some(1);
                let same_start = start_key.as_ref().is_some_and(|key| pending.get("startKey") == Some(key))
                    && match pending["startAssistKey"].as_str() {
                        Some(key) => native_assist.is_some_and(|assist| assist.request_key == key),
                        // Pre-upgrade receipts can never authorize bypassing live validation.
                        None => !stale_assist,
                    };
                if !settled && same_start {
                    let outcome: dtnext_rules::StandardBattleStartOutcome = serde_json::from_value(pending["startOutcome"].clone())
                        .map_err(|err| ShardError::internal(err.to_string()))?;
                    let delta = pending["startDelta"].as_str().filter(|delta| {
                        serde_json::from_str::<serde_json::Value>(delta).is_ok_and(|body| {
                            quest_cached_delta_current(&mut player.player, &body["playerDataDelta"])
                        })
                    });
                    return self.quest_battle_start_receipt(uid, &outcome, false, delta);
                }
                if !stale_assist && (!settled || (same_start && start_ts.is_some())) {
                    let rejected = dtnext_rules::StandardBattleStartOutcome { result: 1, ..Default::default() };
                    return self.quest_battle_start_receipt(uid, &rejected, false, None);
                }
            }
        }
        if stale_assist {
            return Err(RuleError::bad_request("助战已失效，请刷新助战列表").into());
        }
        let (outcome, mut prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            if let Some(id) = act24_id {
                let package = package
                    .as_deref()
                    .ok_or_else(|| ShardError::unavailable("狩猎活动内容包不可用"))?;
                dtnext_rules::act24side::check_battle_start(
                    &mut prepared, package, now, id, stage, is_replay,
                )?;
            } else if dtnext_rules::act24side::is_stage(stage) {
                return Err(RuleError::bad_request("请使用狩猎活动战斗入口").into());
            }
            let options = dtnext_rules::BattleStartOptions {
                use_practice_ticket,
                assist_friend,
                is_replay,
                is_retro,
            };
            let outcome = if let Some(mode) = auto_deploy {
                dtnext_rules::battle::continuous::start(
                    &mut prepared, package.as_deref(), now, stage, &options, squad, &battle_id, mode,
                )?
            } else {
                dtnext_rules::standard_battle_start(
                    &mut prepared, package.as_deref(), now, stage, &options, squad, &battle_id,
                )?
            };
            if outcome.result == 0 {
                if let (Some(id), Some(package)) = (act24_id, package.as_deref()) {
                    dtnext_rules::act24side::prepare_battle(
                        &mut prepared, package, id, &outcome.stage_id, is_replay,
                    )?;
                }
                dtnext_rules::ext::ext_set(
                    &mut prepared,
                    &["battle", "pendingBattle", "entry"],
                    serde_json::json!("quest"),
                )
                .map_err(ShardError::from)?;
                if let Some(provider) =
                    provider_uid.filter(|value| !value.is_empty() && *value != uid)
                {
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "providerUid"],
                        serde_json::json!(provider),
                    )
                    .map_err(ShardError::from)?;
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "providerIsFriend"],
                        serde_json::json!(provider_is_friend),
                    )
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
            if let Some(key) = start_key {
                let delta = prepared.fork().take_delta_json();
                for (name, value) in [
                    ("startKey", key),
                    ("startOutcome", serde_json::json!(&outcome)),
                    ("startDelta", serde_json::json!(delta)),
                ] {
                    dtnext_rules::ext::ext_set(&mut prepared, &["battle", "pendingBattle", name], value)?;
                }
                if let Some(assist) = native_assist {
                    dtnext_rules::ext::ext_set(
                        &mut prepared,
                        &["battle", "pendingBattle", "startAssistKey"],
                        serde_json::json!(&assist.request_key),
                    )?;
                }
            }
            if auto_deploy.is_some() {
                self.append_activity_battle(uid, now, OP_QUEST_BATTLE_START, &mut prepared)?;
            } else if act24_id.is_some() {
                self.append_activity_battle(uid, now, persist::OP_ACT24SIDE, &mut prepared)?;
            } else if dtnext_rules::interlock::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_INTERLOCK, &mut prepared)?;
            } else if dtnext_rules::act12side::is_stage(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ACT12SIDE, &mut prepared)?;
            } else if dtnext_rules::act19side::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ACT19SIDE, &mut prepared)?;
            } else if dtnext_rules::act25side::content::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ACT25SIDE, &mut prepared)?;
            } else if dtnext_rules::act32side::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ACT32SIDE, &mut prepared)?;
            } else if !is_retro && package.as_deref().is_some_and(|package| {
                dtnext_rules::default_activity::stage_open(package, &outcome.stage_id, now) == Some(true)
            }) {
                self.append_activity_battle(uid, now, persist::OP_DEFAULT_ACTIVITY, &mut prepared)?;
            } else if package.as_deref().is_some_and(|package| {
                dtnext_rules::act9d0::stage_belongs(package, &outcome.stage_id)
            }) {
                self.append_activity_battle(uid, now, persist::OP_ACT9D0, &mut prepared)?;
            } else if dtnext_rules::act42side::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ACT42SIDE, &mut prepared)?;
            } else if dtnext_rules::act44side::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ACT44SIDE, &mut prepared)?;
            } else if dtnext_rules::act45side::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ACT45SIDE, &mut prepared)?;
            } else if dtnext_rules::arkodc::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ARKODC, &mut prepared)?;
            } else if dtnext_rules::act55side::stage_belongs(&outcome.stage_id) {
                self.append_activity_battle(uid, now, persist::OP_ACT55SIDE, &mut prepared)?;
            } else if package.as_deref().is_some_and(|package| {
                dtnext_rules::mainss::is_stage(package, &outcome.stage_id)
            }) {
                self.append_activity_battle(uid, now, persist::OP_MAINSS, &mut prepared)?;
            } else {
                self.append_activity_battle(uid, now, OP_QUEST_BATTLE_START, &mut prepared)?;
            }
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.publish_state(prepared);
        }
        tracing::info!(stage_id = stage, result = outcome.result, "quest battleStart");
        self.quest_battle_start_receipt(uid, &outcome, act24_id.is_some(), None)
    }

    fn quest_battle_start_receipt(
        &mut self,
        uid: &str,
        outcome: &dtnext_rules::StandardBattleStartOutcome,
        act24: bool,
        cached_delta: Option<&str>,
    ) -> ShardResult {
        let part = self.quest_continuous_delta(uid, cached_delta);
        let battle_id = serde_json::to_vec(&outcome.battle_id).unwrap_or_default();
        if act24 {
            return Self::tower_bytes(response::act24side_battle_start_body(
                outcome.result,
                &battle_id,
                outcome.ap_fail_return,
                outcome.is_ap_protect != 0,
                outcome.in_ap_protect_period,
                outcome.notify_power_score_not_enough_if_failed,
                part.as_bytes(),
            ));
        }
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

    fn append_activity_battle(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        prepared: &mut dtnext_state::PlayerState,
    ) -> Result<(), ShardError> {
        let current = &mut self
            .players
            .get_mut(uid)
            .expect("prepared battle player")
            .player;
        let partitions = persist::changed_partitions(current, prepared);
        let payload = serde_json::to_vec(&serde_json::json!({
            "operation": operation,
            "partitions": partitions,
        }))
        .map_err(|error| ShardError::internal(error.to_string()))?;
        self.store
            .as_mut()
            .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
            .append_checked(now, uid, persist::OP_USER_COMMIT_V2, &payload)
            .map_err(anyhow_to_shard)?;
        Ok(())
    }

    /// 单场与连续代理共用战斗结算，续战在同一次提交里开启下一场。
    fn quest_battle_finish(
        &mut self,
        uid: &str,
        now: i64,
        data: Option<&str>,
        act24_id: Option<&str>,
        battle_data: Option<&serde_json::Value>,
        lone_trail_entry: bool,
        continuing: bool,
    ) -> ShardResult {
        use dtnext_rules::battle::continuous::{self, Submission};

        let Some(data) = data.map(str::trim).filter(|value| !value.is_empty()) else {
            return if continuing {
                self.quest_continue_reply(uid, "", 0, None)
            } else {
                self.quest_battle_finish_shell(uid, 1, act24_id.is_some())
            };
        };
        use sha2::{Digest, Sha256};

        let receipt_key = (!continuing && act24_id.is_none()).then(|| {
            format!("{:x}", Sha256::digest(data.as_bytes()))
        });
        if let Some(key) = &receipt_key {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            if let Some(cached) = dtnext_rules::ext::ext_get(
                &mut player.player, &["battle", "pendingBattle", "finishReceipt"],
            ).filter(|cached| cached["key"].as_str() == Some(key.as_str())
                && cached["loneTrail"].as_bool() == Some(lone_trail_entry))
            {
                let reply = cached["body"].as_str()
                    .ok_or_else(|| ShardError::internal("战斗结算回执无效"))?;
                let mut body: serde_json::Value = serde_json::from_str(reply)
                    .map_err(|error| ShardError::internal(error.to_string()))?;
                if quest_cached_delta_current(&mut player.player, &body["playerDataDelta"]) {
                    return Self::tower_bytes(reply.as_bytes().to_vec());
                }
                // 奖励回执仍有效，绝对值增量不再覆盖更新的本地状态。
                body["playerDataDelta"] = serde_json::from_str(&format!("{{{}}}", player.take_delta_part()))
                    .map_err(|error| ShardError::internal(error.to_string()))?;
                return Self::tower_bytes(serde_json::to_vec(&body)
                    .map_err(|error| ShardError::internal(error.to_string()))?);
            }
        }
        let wrong_entry = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::ext::ext_get(&mut player.player, &["battle", "pendingBattle"])
                .is_some_and(|pending| {
                    pending
                        .get("entry")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|entry| entry != "quest")
                        || (continuing && pending.get("multipleTimes").is_some())
                        || pending
                            .pointer("/act24side/activityId")
                            .and_then(serde_json::Value::as_str)
                            != act24_id
                        || pending
                            .get("stageId")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(|stage| stage.starts_with("mem_"))
                        || (lone_trail_entry && !pending.get("stageId")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(dtnext_rules::act25side::content::stage_belongs))
                })
        };
        if wrong_entry {
            return if continuing {
                self.quest_continue_reply(uid, "", 0, None)
            } else {
                self.quest_battle_finish_shell(uid, 1, act24_id.is_some())
            };
        }
        let submission = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            continuous::submission(&mut player.player, data, continuing)?
        };
        let round = match submission {
            Submission::Standard => None,
            Submission::Current(round) => Some(round),
            Submission::RetryContinue(receipt, delta) => {
                return self.quest_continue_reply(uid, &receipt.battle_id, receipt.ap_fail_return, delta.as_deref());
            }
            Submission::RetryFinish(outcome, delta) => {
                return self.quest_finish_receipt(uid, &outcome, None, delta.as_deref());
            }
            Submission::Rejected if continuing => return self.quest_continue_reply(uid, "", 0, None),
            Submission::Rejected => return self.quest_battle_finish_shell(uid, 1, act24_id.is_some()),
        };
        let was_continuous = round.is_some();
        let next_battle_id = continuing.then(|| training_battle_id(now, uid));
        let resources = self.resources.clone();
        let package = resources.package.clone();
        let persist_team_quest_unlock = self.store.is_some();
        let (
            mut outcome,
            mut prepared,
            checkin_counter,
            volcano,
            volcano_unlocks,
            outer_open,
            entry_operation,
            continued,
            default_activity_finished,
            was_multiple,
        ) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let pending = dtnext_rules::ext::ext_get(&mut prepared, &["battle", "pendingBattle"]);
            let mut outcome = dtnext_rules::battle::battle_finish_with_patterns(
                &mut prepared, package.as_deref(), now, data, battle_data,
                resources.stage_drop_patterns.as_ref(),
            )?;
            let default_activity_finished = outcome.stage_id.as_deref().is_some_and(|stage| {
                let started_at = pending.as_ref()
                    .and_then(|row| row["ts"].as_i64())
                    .unwrap_or(now);
                package.as_deref().is_some_and(|package| {
                    dtnext_rules::default_activity::stage_open(package, stage, started_at) == Some(true)
                })
            });
            let mut entry_operation = None;
            if let Some(package) = package.as_deref().filter(|_| {
                outcome.applied && !outcome.is_practice && outcome.complete_state >= 2
            }) {
                let stage = outcome.stage_id.as_deref();
                if stage == Some(dtnext_rules::default_activity::MAIN_ENTRY)
                    && dtnext_rules::default_activity::rewarding(package, now)
                {
                    entry_operation = Some(persist::OP_DEFAULT_ACTIVITY);
                }
                if stage == Some(dtnext_rules::boss_rush::MAIN_ENTRY) {
                    let version = prepared.version();
                    outcome.unlock_stages.extend(dtnext_rules::boss_rush::refresh(
                        &mut prepared, package, now,
                    )?);
                    if prepared.version() != version {
                        entry_operation = Some(persist::OP_BOSS_RUSH);
                    }
                }
                if stage == Some(dtnext_rules::act_dp::MAIN_ENTRY) {
                    let version = prepared.version();
                    outcome.unlock_stages.extend(dtnext_rules::act_dp::refresh(
                        &mut prepared, package, now,
                    )?);
                    if prepared.version() != version {
                        entry_operation = Some(persist::OP_ACT_DP);
                    }
                }
                if stage == Some(dtnext_rules::football::MAIN_ENTRY) {
                    let version = prepared.version();
                    outcome.unlock_stages.extend(dtnext_rules::football::refresh(
                        &mut prepared, package, now,
                    )?);
                    if prepared.version() != version {
                        entry_operation = Some(persist::OP_ACT_FOOTBALL);
                    }
                }
                if stage == Some(dtnext_rules::halfidle::MAIN_ENTRY) {
                    let version = prepared.version();
                    outcome.unlock_stages.extend(dtnext_rules::halfidle::refresh(
                        &mut prepared, package, now,
                    )?);
                    if prepared.version() != version {
                        entry_operation = Some(persist::OP_HALFIDLE);
                    }
                }
                if stage == Some(dtnext_rules::act42d0::MAIN_ENTRY) {
                    let version = prepared.version();
                    dtnext_rules::act42d0::refresh(&mut prepared, package, now)?;
                    if prepared.version() != version {
                        entry_operation = Some(persist::OP_ACT42D0);
                    }
                }
                if matches!(stage, Some("main_03-08" | "act12d0_01")) {
                    let version = prepared.version();
                    dtnext_rules::act12d6::refresh(&mut prepared, package, now)?;
                    if prepared.version() != version {
                        entry_operation = Some(persist::OP_ACT12D6);
                    }
                }
                if stage == Some(dtnext_rules::team_quest::MAIN_ENTRY) {
                    let version = prepared.version();
                    team_quest::refresh_player(&mut prepared, &resources, uid, now)?;
                    if persist_team_quest_unlock && prepared.version() != version {
                        entry_operation = Some(persist::OP_TEAM_QUEST);
                    }
                }
                if stage == Some(dtnext_rules::interlock::MAIN_ENTRY)
                    && dtnext_rules::interlock::needs_refresh(&mut prepared, package, now)
                {
                    let version = prepared.version();
                    dtnext_rules::interlock::refresh(&mut prepared, package, now)?;
                    if prepared.version() != version {
                        entry_operation = Some(persist::OP_INTERLOCK);
                    }
                }
            }
            let volcano = outcome.stage_id.as_deref().is_some_and(|stage| {
                dtnext_rules::act27side::stage_belongs(stage)
                    || (stage == dtnext_rules::act27side::MAIN_ENTRY
                        && package.as_deref().and_then(|package| {
                            dtnext_rules::act27side::reward_edition(package, now)
                        }).is_some())
            });
            let volcano_unlocks = match (package.as_deref(), outcome.stage_id.as_deref()) {
                (Some(package), Some(stage)) if volcano && outcome.applied
                    && !outcome.is_practice && outcome.complete_state >= 2 =>
                {
                    dtnext_rules::act27side::refresh(&mut prepared, package, now, Some(stage))?
                }
                _ => Vec::new(),
            };
            let outer_open = match (package.as_deref(), outcome.stage_id.as_deref()) {
                (Some(package), Some(stage))
                    if (stage == dtnext_rules::act46side::MAIN_ENTRY
                        || dtnext_rules::act46side::stage_belongs(stage))
                        && outcome.applied && !outcome.is_practice && outcome.complete_state >= 2 =>
                {
                    dtnext_rules::act46side::refresh(&mut prepared, package, now, Some(stage))?
                }
                _ => None,
            };
            let checkin_counter = match (package.as_deref(), outcome.stage_id.as_deref()) {
                (Some(package), Some(stage_id))
                    if outcome.applied && !outcome.is_practice && outcome.complete_times_delta > 0 =>
                {
                    dtnext_rules::activity_checkin::all_player::record_stage_clear(
                        &mut prepared,
                        package,
                        now,
                        stage_id,
                        outcome.assist_friend && !outcome.is_replay,
                    )
                    .map_err(ShardError::from)?
                }
                _ => None,
            };
            if outcome.applied
                && outcome.complete_state >= 2
                && outcome.assist_friend
                && !outcome.is_practice
                && !outcome.is_replay
            {
                if let (Some(package), Some(battle_id)) = (
                    package.as_deref(),
                    pending
                        .as_ref()
                        .and_then(|value| value.get("battleId"))
                        .and_then(serde_json::Value::as_str)
                        .filter(|value| !value.is_empty()),
                ) {
                    let provider = pending
                        .as_ref()
                        .filter(|value| {
                            value
                                .get("providerIsFriend")
                                .and_then(serde_json::Value::as_bool)
                                == Some(true)
                        })
                        .and_then(|value| value.get("providerUid"))
                        .and_then(serde_json::Value::as_str)
                        .filter(|value| !value.is_empty() && *value != uid);
                    dtnext_rules::social_events::apply(
                        &mut prepared,
                        package,
                        uid,
                        now,
                        "assist",
                        &serde_json::json!({"event": battle_id, "target": provider}),
                    )
                    .map_err(ShardError::from)?;
                }
            }
            let continued = match (round, package.as_deref()) {
                (Some(round), Some(package)) if outcome.applied => Some(continuous::advance(
                    round,
                    &mut prepared,
                    package,
                    now,
                    &mut outcome,
                    next_battle_id.as_deref().unwrap_or(""),
                )?),
                _ => None,
            };
            if continued.is_some() {
                continuous::remember_delta(&mut prepared)?;
            }
            (
                outcome,
                prepared,
                checkin_counter,
                volcano,
                volcano_unlocks,
                outer_open,
                entry_operation,
                continued,
                default_activity_finished,
                pending.as_ref().is_some_and(|row| row.get("multipleTimes").is_some()),
            )
        };
        let activity_notices = if outcome.applied && !continuing {
            dtnext_rules::system_push::take_activity(&mut prepared, |path| {
                path.starts_with("act1halfidle")
                    || path.starts_with("siracusaMap")
                    || path.starts_with("mainlineClue")
                    || matches!(path, "exploreUnlock" | "exploreUnlockNewStage"
                        | "act24sideUnlockHuntInfoBook" | "act29sideUnlockToken"
                        | "unlockCarFactory")
            })?
        } else {
            Vec::new()
        };
        let stage_id = outcome.stage_id.as_deref();
        let activity_operation = if was_continuous || was_multiple {
            Some(OP_QUEST_BATTLE_FINISH)
        } else if act24_id.is_some() {
            Some(persist::OP_ACT24SIDE)
        } else if default_activity_finished {
            Some(persist::OP_DEFAULT_ACTIVITY)
        } else if stage_id.is_some_and(dtnext_rules::interlock::stage_belongs) {
            Some(persist::OP_INTERLOCK)
        } else if outcome.act36side_entered || stage_id.is_some_and(dtnext_rules::act36side::is_stage)
        {
            Some(persist::OP_ACT36SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act12side::is_stage) {
            Some(persist::OP_ACT12SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act5d0::stage_belongs)
            || (stage_id == Some(dtnext_rules::act5d0::MAIN_ENTRY)
                && !outcome.is_practice
                && outcome.complete_state >= 2
                && package.as_deref().is_some_and(|package| {
                    dtnext_rules::act5d0::edition_at(package, now, true).is_some()
                }))
        {
            Some(persist::OP_ACT5D0)
        } else if stage_id.is_some_and(|stage| {
            dtnext_rules::act19side::stage_belongs(stage)
                || (stage == dtnext_rules::act19side::MAIN_ENTRY
                    && !outcome.is_practice
                    && outcome.complete_state >= 2
                    && package.as_deref().is_some_and(|package| dtnext_rules::act19side::has_activity(package, now)))
        }) {
            Some(persist::OP_ACT19SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act25side::content::stage_belongs) {
            Some(persist::OP_ACT25SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act29side::stage_belongs) {
            Some(persist::OP_ACT29SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act32side::stage_belongs)
            || (stage_id == Some(dtnext_rules::act32side::MAIN_ENTRY)
                && !outcome.is_practice && outcome.complete_state >= 2
                && package.as_deref().is_some_and(|package| dtnext_rules::act32side::rewarding(package, now)))
        {
            Some(persist::OP_ACT32SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act38side::stage_belongs)
            || stage_id == Some(dtnext_rules::act38side::MAIN_ENTRY)
        {
            Some(persist::OP_ACT38SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act42side::stage_belongs) {
            Some(persist::OP_ACT42SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act44side::stage_belongs) {
            Some(persist::OP_ACT44SIDE)
        } else if outer_open.is_some() || stage_id.is_some_and(dtnext_rules::act46side::stage_belongs) {
            Some(persist::OP_ACT46SIDE)
        } else if stage_id.is_some_and(dtnext_rules::act45side::stage_belongs)
            || (stage_id == Some(dtnext_rules::act45side::MAIN_ENTRY)
                && outcome.complete_state >= 2
                && !outcome.is_practice
                && package.as_deref().is_some_and(|package| dtnext_rules::act45side::active(package, now, true)))
        {
            Some(persist::OP_ACT45SIDE)
        } else if outcome.tarot.changed || stage_id.is_some_and(dtnext_rules::act54side::stage_belongs) {
            Some(persist::OP_ACT54SIDE)
        } else if stage_id.is_some_and(dtnext_rules::arkodc::stage_belongs)
            || (stage_id == Some(dtnext_rules::arkodc::MAIN_STAGE)
                && !outcome.is_practice && outcome.complete_state >= 2
                && package.as_deref().is_some_and(|package| dtnext_rules::arkodc::rewarding(package, now)))
        {
            Some(persist::OP_ARKODC)
        } else if stage_id.is_some_and(dtnext_rules::act55side::stage_belongs) {
            Some(persist::OP_ACT55SIDE)
        } else if stage_id.is_some_and(|stage| package.as_deref().is_some_and(|package| {
            dtnext_rules::act9d0::stage_belongs(package, stage)
                || (!outcome.is_practice && outcome.complete_state >= 2
                    && dtnext_rules::act9d0::entry_clear(package, stage, now))
        })) {
            Some(persist::OP_ACT9D0)
        } else if outcome.fifth_anniv_settled {
            Some(persist::OP_FIFTH_ANNIV)
        } else if outcome.year5_settled || stage_id.is_some_and(dtnext_rules::act21side::stage_belongs) {
            Some(OP_QUEST_BATTLE_FINISH)
        } else if volcano {
            Some(persist::OP_ACT27SIDE)
        } else if outcome.story_collection || stage_id.is_some_and(|stage| {
            package.as_deref().is_some_and(|package| {
                dtnext_rules::story_collection::stage_belongs(package, stage)
            })
        }) {
            Some(persist::OP_STORY_COLLECTION)
        } else if let Some(operation) = entry_operation {
            Some(operation)
        } else if outcome.mainss && self.store.is_some() {
            Some(persist::OP_MAINSS)
        } else if outcome.mainline_bp && self.store.is_some() {
            Some(persist::OP_MAINLINE_BP)
        } else if outcome.main_buff {
            Some(persist::OP_MAIN_BUFF)
        } else if !activity_notices.is_empty() {
            Some(OP_QUEST_BATTLE_FINISH)
        } else {
            None
        };
        let wolumonde = stage_id.is_some_and(dtnext_rules::act11d0::stage_belongs);
        if let Some(key) = receipt_key.filter(|_| outcome.applied && !was_continuous) {
            let delta = prepared.fork().take_delta_json()
                .as_deref().and_then(player::delta_part)
                .unwrap_or_else(|| r#""modified":{},"deleted":{}"#.to_owned());
            let body = Self::quest_finish_receipt_bytes(&outcome, None, &delta)?;
            let body = String::from_utf8(body)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            dtnext_rules::ext::ext_set(
                &mut prepared, &["battle", "pendingBattle", "finishReceipt"],
                serde_json::json!({ "key": key, "body": body, "loneTrail": lone_trail_entry }),
            )?;
        }
        if let Some(counter) = checkin_counter {
            self.commit_checkin_counter(
                uid,
                &mut prepared,
                dtnext_rules::activity_checkin::all_player::ACTIVITY_ID,
                counter,
                1,
            )?;
        } else if outcome.applied {
            let operation = activity_operation.unwrap_or(OP_QUEST_BATTLE_FINISH);
            self.append_activity_battle(uid, now, operation, &mut prepared)?;
        }
        if checkin_counter.is_some() || outcome.applied {
            let player = self.players.get_mut(uid).expect("prepared battle player");
            player.publish_state(prepared);
            if checkin_counter.is_none() && activity_operation.is_none() {
                if !wolumonde {
                    self.log_battle_medals(
                        now,
                        uid,
                        &outcome.medals,
                        &outcome.medal_counters,
                        &outcome.medal_vals,
                    );
                }
                self.log_equip_missions(now, uid, &outcome.equip_missions);
            }
        }
        if outcome.applied && !outcome.is_practice && outcome.complete_state >= 2 {
            if outcome.stage_id.as_deref() == Some(dtnext_rules::act24side::MAIN_ENTRY) {
                if let Err(error) = self.refresh_act24side(uid, now) {
                    tracing::warn!(uid, ?error, "refresh monster hunt activity after quest battle failed");
                }
            }
            if outcome.stage_id.as_deref() == Some(dtnext_rules::arcade::MAIN_ENTRY) {
                if let Err(error) = self.refresh_arcade(uid, now) {
                    tracing::warn!(uid, ?error, "refresh arcade after quest battle failed");
                }
            }
        }
        if continuing {
            return match continued {
                Some(receipt) => self.quest_continue_reply(uid, &receipt.battle_id, receipt.ap_fail_return, None),
                None => self.quest_continue_reply(uid, "", 0, None),
            };
        }
        tracing::info!(
            stage_id = outcome.stage_id.as_deref().unwrap_or(""),
            applied = outcome.applied,
            result = outcome.result,
            complete_state = outcome.complete_state,
            "quest battleFinish"
        );
        let push_message = act46side::with_outer_open_push(
            Self::equipment_mission_push(&outcome.equip_missions),
            outer_open.as_deref(),
        )?;
        let push_message =
            act35side::with_unlock_push(push_message, outcome.carving_unlock.as_deref())?;
        let push_message = act55side::with_unlock_push(push_message, &outcome.newspaper_unlocks)?;
        let push_message = act27side::with_unlock_push(push_message, volcano_unlocks)?;
        let push_message = act38side::with_unlock_push(push_message, &outcome.firework_unlocks)?;
        let push_message =
            act44side::with_unlock_push(push_message, outcome.informant_unlock.as_deref())?;
        let mut activity_push = activity_notices;
        activity_push.extend(std::mem::take(&mut outcome.tarot.push));
        activity_push.extend(std::mem::take(&mut outcome.lone_trail_push));
        activity_push.extend(std::mem::take(&mut outcome.gunsmith_push));
        activity_push.extend(std::mem::take(&mut outcome.act45side_push));
        activity_push.extend(outcome.arkodc_push.take());
        activity_push.extend(outcome.trap_unlocks.iter().map(|trap| serde_json::json!({
            "path": "templateTrapUnlock",
            "payload": {"domainId": dtnext_rules::act32side::ID, "trapId": &trap.id, "isFirst": trap.is_first},
        })));
        activity_push.extend(outcome.snow_trap_unlocks.iter().map(|trap| serde_json::json!({
            "path": "templateTrapUnlock",
            "payload": {"domainId": dtnext_rules::act46side::TRAP_DOMAIN, "trapId": &trap.id, "isFirst": trap.is_first},
        })));
        let push_message = act54side::with_push(push_message, activity_push)?;
        let push_message =
            act29side::with_unlock_push(push_message, outcome.tuning_unlock.as_deref())?;
        let push_message = act36side::with_unlock_push(push_message, &outcome.act36side_unlock)?;
        if let Some(id) = act24_id {
            let part = self.tower_part(uid);
            let push_message =
                act24side::with_unlock_push(push_message, id, &outcome.act24side.unlocked_tools)?;
            let regular = Self::granted_items_json(&outcome.act24side.regular)?;
            let first = Self::granted_items_json(&outcome.act24side.first)?;
            let meal = Self::granted_items_json(&outcome.act24side.meal)?;
            let ticket_refund = outcome.item_return.as_ref()
                .map(|item| serde_json::to_vec(&[item.to_json()]))
                .transpose()
                .map_err(|error| ShardError::internal(error.to_string()))?;
            return Self::tower_bytes(response::act24side_battle_finish_body(
                outcome.result,
                outcome.ap_fail_return,
                ticket_refund.as_deref(),
                &serde_json::to_vec(&outcome.exp_scale).unwrap_or_default(),
                &serde_json::to_vec(&outcome.gold_scale).unwrap_or_default(),
                &Self::granted_items_json(&outcome.rewards)?,
                &Self::granted_items_json(&outcome.first_rewards)?,
                &serde_json::to_vec(&outcome.unlock_stages).unwrap_or_default(),
                &Self::granted_items_json(&outcome.unusual_rewards)?,
                &Self::granted_items_json(&outcome.additional_rewards)?,
                &Self::granted_items_json(&outcome.furniture_rewards)?,
                b"[]",
                false,
                b"[]",
                push_message.as_deref(),
                &regular,
                &first,
                &meal,
                part.as_bytes(),
            ));
        }
        self.quest_finish_receipt(uid, &outcome, push_message.as_deref(), None)
    }

    fn quest_continuous_delta(&mut self, uid: &str, cached: Option<&str>) -> String {
        cached.and_then(player::delta_part)
            .unwrap_or_else(|| self.tower_part(uid))
    }

    fn quest_continue_reply(
        &mut self,
        uid: &str,
        battle_id: &str,
        ap_fail_return: i64,
        cached_delta: Option<&str>,
    ) -> ShardResult {
        let part = self.quest_continuous_delta(uid, cached_delta);
        let id = serde_json::to_vec(battle_id)
            .map_err(|error| ShardError::internal(error.to_string()))?;
        Self::tower_bytes(response::quest_battle_continue_body(
            i64::from(!battle_id.is_empty()),
            &id,
            ap_fail_return,
            part.as_bytes(),
        ))
    }

    fn quest_finish_receipt(
        &mut self,
        uid: &str,
        outcome: &dtnext_rules::StandardBattleFinishOutcome,
        push_message: Option<&[u8]>,
        cached_delta: Option<&str>,
    ) -> ShardResult {
        let part = self.quest_continuous_delta(uid, cached_delta);
        Self::tower_bytes(Self::quest_finish_receipt_bytes(outcome, push_message, &part)?)
    }

    fn quest_finish_receipt_bytes(
        outcome: &dtnext_rules::StandardBattleFinishOutcome,
        push_message: Option<&[u8]>,
        part: &str,
    ) -> Result<Vec<u8>, ShardError> {
        let exp_scale = serde_json::to_vec(&outcome.exp_scale).unwrap_or_default();
        let gold_scale = serde_json::to_vec(&outcome.gold_scale).unwrap_or_default();
        let unlock_stages = serde_json::to_vec(&outcome.unlock_stages).unwrap_or_default();
        let ticket_refund = outcome.item_return.as_ref()
            .map(|item| serde_json::to_vec(&[item.to_json()]))
            .transpose()
            .map_err(|error| ShardError::internal(error.to_string()))?;
        Ok(response::quest_battle_finish_body(
            outcome.result,
            outcome.ap_fail_return,
            ticket_refund.as_deref(),
            &exp_scale,
            &gold_scale,
            &Self::granted_items_json(&outcome.rewards)?,
            &Self::granted_items_json(&outcome.first_rewards)?,
            &unlock_stages,
            &Self::granted_items_json(&outcome.unusual_rewards)?,
            &Self::granted_items_json(&outcome.additional_rewards)?,
            &Self::granted_items_json(&outcome.furniture_rewards)?,
            b"[]",
            false,
            b"[]",
            push_message,
            part.as_bytes(),
        ))
    }

    /// /quest/battleFinish 的空壳响应（缺 data / 无凭证 / 重复结算）。
    fn quest_battle_finish_shell(&mut self, uid: &str, result: i64, act24: bool) -> ShardResult {
        let part = self.tower_part(uid);
        if act24 {
            return Self::tower_bytes(response::act24side_battle_finish_body(
                result, 0, None, b"0", b"0", b"[]", b"[]", b"[]", b"[]", b"[]", b"[]", b"[]",
                false, b"[]", None, b"[]", b"[]", b"[]", part.as_bytes(),
            ));
        }
        Self::tower_bytes(response::quest_battle_finish_body(
            result,
            0,
            None,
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
            None,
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
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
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
        let push_message = Self::equipment_mission_push(&outcome.equip_missions);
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
            push_message.as_deref(),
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
            None,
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
    fn quest_save_battle_replay(
        &mut self,
        uid: &str,
        now: i64,
        battle_id: &str,
        battle_replay: &str,
    ) -> ShardResult {
        self.commit_quest_request(uid, now, OP_QUEST_SAVE_REPLAY, |player, _| {
            let stage_id = dtnext_rules::quest_save_battle_replay(
                &mut player.player,
                battle_id,
                battle_replay,
            )
            .map_err(ShardError::from)?;
            if stage_id.is_none() {
                return Err(ShardError::from(dtnext_rules::RuleError::bad_request(
                    "无法保存回放：未找到战斗的关卡记录",
                )));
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
        let tables = self.resources.training_ground.clone();
        let battle_id = training_battle_id(now, uid);
        let (started, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let started = dtnext_rules::training_ground_battle_start(
                &mut prepared,
                &tables,
                now,
                stage_id,
                &battle_id,
            )
            .map_err(ShardError::from)?;
            (started, prepared)
        };
        if started.result == 0 {
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": stage_id.unwrap_or("").trim(),
                "battleId": &started.battle_id,
                "loginTime": started.login_time,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_TRAINING_GROUND_BATTLE_START, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared training player");
            player.player = prepared;
            player.invalidate_user_response();
        }
        let part = self.tower_part(uid);
        let battle_id = serde_json::to_vec(&started.battle_id).unwrap_or_default();
        Self::tower_bytes(response::training_ground_battle_start_body(
            started.result,
            &battle_id,
            0,
            0,
            false,
            false,
            part.as_bytes(),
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
        let tables = self.resources.training_ground.clone();
        let (outcome, prepared) = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let mut prepared = player.player.fork();
            let outcome = dtnext_rules::training_ground_battle_finish(
                &mut prepared,
                &tables,
                data,
                is_cheat,
                now,
            )
            .map_err(ShardError::from)?;
            (outcome, prepared)
        };
        if outcome.applied {
            let items: Vec<serde_json::Value> =
                outcome.items.iter().map(|item| item.to_json()).collect();
            let payload = serde_json::to_vec(&serde_json::json!({
                "stageId": outcome.stage_id.clone().unwrap_or_default(),
                "first": outcome.first,
                "items": items,
            }))
            .map_err(|err| ShardError::internal(err.to_string()))?;
            self.store
                .as_mut()
                .ok_or_else(|| ShardError::unavailable("战斗持久化不可用"))?
                .append_checked(now, uid, OP_TRAINING_GROUND_BATTLE_FINISH, &payload)
                .map_err(anyhow_to_shard)?;
            let player = self.players.get_mut(uid).expect("prepared training player");
            player.player = prepared;
            player.invalidate_user_response();
        }
        let part = self.tower_part(uid);
        let items = Self::granted_items_json(&outcome.items)?;
        Self::tower_bytes(response::training_ground_battle_finish_body(
            outcome.result,
            &items,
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
        let tables = self.resources.recal_rune.clone();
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
        let tables = self.resources.recal_rune.clone();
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
        let tables = self.resources.recal_rune.clone();
        let package = self.resources.package.clone();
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
    fn depot_voucher_detail(&mut self, uid: &str, now: i64, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        if item_id == dtnext_rules::shop_buy::REVIEW_SKIN_VOUCHER {
            let detail = self.resources.shop.as_ref().and_then(|tables| {
                dtnext_rules::shop_buy::review_skin_voucher_detail(
                    self.resources.package.as_deref(), tables, now,
                )
            }).unwrap_or_else(|| serde_json::json!({}));
            return Self::depot_plain_body(detail);
        }
        let body = dtnext_rules::voucher_info(
            self.resources.package.as_deref(),
            self.resources.voucher.as_deref(),
            item_id,
        )
        .map(|info| dtnext_rules::detail_json(&info))
        .unwrap_or_else(|| serde_json::json!({}));
        Self::depot_plain_body(body)
    }

    fn depot_char_gacha_info(&mut self, uid: &str, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = dtnext_rules::char_info_json(
            self.resources.package.as_deref(),
            self.resources.voucher.as_deref(),
            item_id,
        )
        .unwrap_or(serde_json::Value::Null);
        Self::depot_plain_body(serde_json::json!({ "info": info }))
    }

    fn depot_material_info(&mut self, uid: &str, item_id: &str) -> ShardResult {
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let info = dtnext_rules::depot::material_info_json_with_table(
            self.resources.package.as_deref(),
            self.resources.voucher.as_deref(),
            item_id,
        )
        .unwrap_or(serde_json::Value::Null);
        Self::depot_plain_body(serde_json::json!({ "info": info }))
    }

    fn depot_plain_body(body: serde_json::Value) -> ShardResult {
        let bytes =
            serde_json::to_vec(&body).map_err(|error| ShardError::internal(error.to_string()))?;
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    /// 在独立状态上完成规则和响应编码；成功发生变更后才记 WAL、提交。
    fn commit_depot_request(
        &mut self,
        uid: &str,
        now: i64,
        op: u16,
        action: impl FnOnce(
            &mut dtnext_state::PlayerState,
            Option<&Package>,
        ) -> Result<(serde_json::Value, serde_json::Value), ShardError>,
    ) -> ShardResult {
        let prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let version = prepared.version();
        let package = self.resources.package.clone();
        let mut staged = PlayerWorker::new(prepared, package.clone());
        let (body, mut payload) = action(&mut staged.player, package.as_deref())?;
        let changed = staged.player.version() != version;
        let part = staged.take_delta_part();
        let bytes = Self::depot_merged_body(body, &part)?;
        if changed {
            payload["depotVersion"] = serde_json::json!(2);
            let payload = serde_json::to_vec(&payload)
                .map_err(|error| ShardError::internal(error.to_string()))?;
            if let Some(store) = self.store.as_mut() {
                store
                    .append_checked(now, uid, op, &payload)
                    .map_err(anyhow_to_shard)?;
            } else {
                self.synthesis_seq = self.synthesis_seq.wrapping_add(1);
            }
            let player = self.players.get_mut(uid).expect("player was prepared");
            player.publish_state(staged.player);
        }
        Ok(ShardReply {
            bytes: Bytes::from(bytes),
            gzip: false,
        })
    }

    fn depot_voucher_gacha(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        char_id: &str,
    ) -> ShardResult {
        let voucher = self.resources.voucher.clone();
        self.commit_depot_request(uid, now, OP_DEPOT_VOUCHER_GACHA, |state, package| {
            let outcome = dtnext_rules::depot::voucher_gacha_with_items(
                state,
                package,
                voucher.as_deref(),
                now,
                item_id,
                inst_id,
                char_id,
            )
            .map_err(ShardError::from)?
            .unwrap_or_default();
            Ok((
                serde_json::json!({ "items": outcome.reward_items }),
                serde_json::json!({ "itemId": item_id, "instId": inst_id, "charId": char_id }),
            ))
        })
    }

    fn depot_use_char_voucher(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
    ) -> ShardResult {
        let voucher = self.resources.voucher.clone();
        let seq = self
            .store
            .as_ref()
            .map(ShardStore::next_seq)
            .unwrap_or(self.synthesis_seq.wrapping_add(1));
        self.commit_depot_request(uid, now, OP_DEPOT_USE_CHAR_VOUCHER, |state, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包缺失"))?;
            let mut rng = dtnext_rules::VoucherRng::new(dtnext_rules::voucher_seed(
                uid, seq, now, item_id, 1,
            ));
            let picked = dtnext_rules::plan_char_voucher(
                Some(package),
                voucher.as_deref(),
                item_id,
                &mut rng,
            )
            .map_err(ShardError::from)?;
            let mut char_get = Vec::<serde_json::Value>::new();
            if let Some(picked) = &picked {
                if let Some(outcome) = dtnext_rules::depot::apply_char_voucher_with_table(
                    state,
                    package,
                    voucher.as_deref(),
                    now,
                    item_id,
                    inst_id,
                    picked,
                )
                .map_err(ShardError::from)?
                {
                    char_get.push(
                        serde_json::from_slice(&Self::char_get_json(&outcome)?)
                            .map_err(|error| ShardError::internal(error.to_string()))?,
                    );
                }
            }
            Ok((
                serde_json::json!({ "charGet": char_get }),
                serde_json::json!({
                    "itemId": item_id, "instId": inst_id, "charId": picked.map(|item| item.id),
                }),
            ))
        })
    }

    fn depot_use_material_voucher(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: Option<i64>,
    ) -> ShardResult {
        let voucher = self.resources.voucher.clone();
        let seq = self
            .store
            .as_ref()
            .map(ShardStore::next_seq)
            .unwrap_or(self.synthesis_seq.wrapping_add(1));
        self.commit_depot_request(uid, now, OP_DEPOT_USE_MATERIAL_VOUCHER, |state, package| {
            let package = package.ok_or_else(|| ShardError::internal("内容包缺失"))?;
            let use_count = count.unwrap_or(1);
            let mut rng = dtnext_rules::VoucherRng::new(dtnext_rules::voucher_seed(
                uid, seq, now, item_id, use_count,
            ));
            let picks = dtnext_rules::depot::prepare_material_voucher_with_table(
                state,
                Some(package),
                voucher.as_deref(),
                now,
                item_id,
                inst_id,
                use_count,
                &mut rng,
            )
            .map_err(ShardError::from)?
            .unwrap_or_default();
            let outcome = dtnext_rules::depot::apply_material_voucher_with_table(
                state,
                package,
                voucher.as_deref(),
                now,
                item_id,
                inst_id,
                &picks,
            )
            .map_err(ShardError::from)?
            .unwrap_or_default();
            Ok((
                serde_json::json!({ "itemGet": outcome.reward_items }),
                serde_json::json!({
                    "itemId": item_id, "instId": inst_id, "count": use_count,
                    "picks": picks.iter().map(|item| serde_json::json!({
                        "id": item.id, "count": item.count, "type": item.ty,
                    })).collect::<Vec<_>>(),
                }),
            ))
        })
    }

    fn depot_use_full_potential(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        char_inst_id: Option<i64>,
    ) -> ShardResult {
        self.commit_depot_request(uid, now, OP_DEPOT_USE_FULL_POTENTIAL, |state, package| {
            dtnext_rules::use_full_potential(state, package, now, item_id, char_inst_id)
                .map_err(ShardError::from)?;
            Ok((
                serde_json::json!({}),
                serde_json::json!({
                    "itemId": item_id, "charInstId": char_inst_id,
                }),
            ))
        })
    }

    fn depot_use_option_voucher(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        voucher_count: Option<i64>,
        choices: &serde_json::Value,
    ) -> ShardResult {
        if item_id == dtnext_rules::shop_buy::REVIEW_SKIN_VOUCHER {
            let selected = choices.as_array()
                .filter(|items| items.len() == 1 && items[0]["count"].as_i64() == Some(1))
                .and_then(|items| items[0]["id"].as_str());
            let Some(skin) = selected.filter(|_| voucher_count.unwrap_or(1) == 1) else {
                return Err(ShardError::from(RuleError::bad_request("必须选择一件回顾时装")));
            };
            let package = self.resources.package.clone();
            let shop = self.resources.shop.clone().unwrap_or_default();
            let mut prepared = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
            let outcome = dtnext_rules::shop_buy::redeem_review_skin(
                &mut prepared, package.as_deref(), &shop, now, skin,
                inst_id.and_then(|id| id.parse::<i64>().ok()),
            )?;
            let items: Vec<_> = outcome.items.iter().map(|item| item.to_json()).collect();
            self.commit_shop_result(uid, now, OP_SHOP_USE_VOUCHER_SKIN, &outcome, prepared,
                serde_json::json!({"itemId":item_id,"instId":inst_id,"skinId":skin}))?;
            let part = self.tower_part(uid);
            let body = Self::depot_merged_body(serde_json::json!({"itemGet":items}), &part)?;
            return Self::tower_bytes(body);
        }
        let voucher = self.resources.voucher.clone();
        self.commit_depot_request(uid, now, OP_DEPOT_USE_OPTION_VOUCHER, |state, package| {
            let outcome = dtnext_rules::depot::use_option_voucher_with_items(
                state, package, voucher.as_deref(), now, item_id, inst_id, voucher_count, choices,
            ).map_err(ShardError::from)?.unwrap_or_default();
            Ok((serde_json::json!({ "itemGet": outcome.reward_items }), serde_json::json!({
                "itemId": item_id, "instId": inst_id, "voucherCount": voucher_count, "choices": choices,
            })))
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
    fn retro_pass_reward(
        &mut self,
        uid: &str,
        now: i64,
        retro_id: &str,
        activity_id: &str,
    ) -> ShardResult {
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_RETRO_PASS_REWARD,
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯补领"))?;
                let items = dtnext_rules::retro_pass_reward(
                    &mut player.player,
                    package,
                    now,
                    retro_id,
                    activity_id,
                )
                .map_err(ShardError::from)?;
                let items = PlayerWorker::granted_items_json(&items)?;
                let part = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::retro_pass_reward_body(&items, part.as_bytes())),
                    gzip: false,
                })
            },
        )
    }

    fn retro_unlock_block(&mut self, uid: &str, now: i64, retro_id: &str) -> ShardResult {
        self.commit_prepared_request(
            uid,
            now,
            OP_RETRO_UNLOCK_BLOCK,
            serde_json::json!({ "retroId": retro_id, "retroVersion": 2 }),
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
                let outcome =
                    dtnext_rules::unlock_retro_block(&mut player.player, package, now, retro_id)
                        .map_err(ShardError::from)?;
                tracing::info!(
                    retro_id,
                    unlocked = outcome.unlocked,
                    coin = outcome.coin,
                    "unlockRetroBlock"
                );
                let result = if outcome.unlocked { 0 } else { 1 };
                let part = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::retro_unlock_block_body(result, part.as_bytes())),
                    gzip: false,
                })
            },
        )
    }

    /// 模块 #13：/retro/getRetroTrailReward（准备态校验、版本化 WAL 与原子发奖；WAL op=118）。
    fn retro_trail_reward(
        &mut self,
        uid: &str,
        now: i64,
        retro_id: &str,
        reward_id: &str,
    ) -> ShardResult {
        self.commit_prepared_request(
            uid,
            now,
            OP_RETRO_TRAIL_REWARD,
            serde_json::json!({ "retroId": retro_id, "rewardId": reward_id, "retroVersion": 2 }),
            |player, package| {
                let package = package
                    .ok_or_else(|| ShardError::internal("内容包未加载，无法处理回溯请求"))?;
                let items = dtnext_rules::retro_trail_reward(
                    &mut player.player,
                    package,
                    now,
                    retro_id,
                    reward_id,
                )
                .map_err(ShardError::from)?;
                tracing::info!(
                    retro_id,
                    reward_id,
                    items = items.len(),
                    "getRetroTrailReward"
                );
                let js = Self::granted_items_json(&items)?;
                let part = player.take_delta_part();
                Ok(ShardReply {
                    bytes: Bytes::from(response::retro_trail_reward_body(&js, part.as_bytes())),
                    gzip: false,
                })
            },
        )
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
            .resources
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
            .resources
            .package
            .clone()
            .ok_or_else(|| ShardError::internal("内容包未加载，无法处理剿灭委托请求"))?;
        let fee_add = {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            dtnext_rules::ex_mission_reward(&mut player.player, &package, now, mission_id)
                .map_err(ShardError::from)?
        };
        let payload = serde_json::to_vec(
            &serde_json::json!({ "missionId": mission_id, "campaignVersion": 2 }),
        )
        .unwrap_or_default();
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
            .resources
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
        if outcome.result == 0 {
            self.log_record(now, uid, OP_CAMPAIGN_BATTLE_SWEEP, &payload);
        }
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
        let package = self.resources.package.clone();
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
        let package = self.resources.package.clone();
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
        self.commit_quest_request(uid, now, OP_GET_COW_LEVEL_REWARD, |player, package| {
            player.get_cow_level_reward_response(now, stage_id, package)
        })
    }

    /// 模块 #8：/quest/getMainlineRecordRewards（准备成功并写 WAL 后发节点奖励；WAL op=95）。
    fn get_mainline_record_rewards(
        &mut self,
        uid: &str,
        now: i64,
        stage_ids: &[String],
    ) -> ShardResult {
        self.commit_quest_request(
            uid,
            now,
            OP_GET_MAINLINE_RECORD_REWARDS,
            |player, package| player.get_mainline_record_rewards_response(now, stage_ids, package),
        )
    }

    fn quest_assist_context(&mut self, uid: &str, squad_id: Option<&str>) -> ShardResult {
        let player = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        let excluded = dtnext_rules::quest::squad_operator_ids(player, squad_id)?;
        let last_battle = player.get(&["dnExt", "socialAssistLastBattle"]);
        let bytes = serde_json::to_vec(&(excluded, last_battle))
            .map_err(|err| ShardError::internal(err.to_string()))?;
        Ok(ShardReply { bytes: Bytes::from(bytes), gzip: false })
    }

    /// 模块 #8：/quest/getAssistList 的职业查询（只读；缺内容包时逐项 null）。
    fn quest_char_professions(&mut self, char_ids: &[String]) -> ShardResult {
        let professions: Vec<Option<String>> = match self.resources.package.as_deref() {
            Some(package) => char_ids
                .iter()
                .map(|char_id| dtnext_rules::char_profession(package, char_id))
                .collect(),
            None => vec![None; char_ids.len()],
        };
        let display_limit = self
            .resources
            .package
            .as_deref()
            .and_then(|package| package.root_record("gamedata_const", "clz_Torappu_GameDataConsts"))
            .and_then(|root| root.i64("MaxSquadAssistDisplayNum"))
            .and_then(|limit| usize::try_from(limit).ok())
            .unwrap_or(0);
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
        let package = self.resources.package.clone();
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
    fn change_secretary(
        &mut self,
        uid: &str,
        now: i64,
        char_inst_id: i64,
        skin_id: Option<&str>,
    ) -> ShardResult {
        self.commit_user_request(uid, now, OP_CHANGE_SECRETARY, |player, _| {
            player.change_secretary_response(char_inst_id, skin_id)
        })
    }

    fn change_avatar(
        &mut self,
        uid: &str,
        now: i64,
        avatar_type: &str,
        avatar_id: &str,
    ) -> ShardResult {
        self.commit_user_request(uid, now, OP_CHANGE_AVATAR, |player, package| {
            player.change_avatar_response(avatar_type, avatar_id, package)
        })
    }

    fn change_resume(&mut self, uid: &str, now: i64, resume: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_CHANGE_RESUME, |player, _| {
            player.change_resume_response(resume)
        })
    }

    fn bind_nick_name(&mut self, uid: &str, now: i64, nick_name: &str) -> ShardResult {
        self.commit_user_request(uid, now, OP_BIND_NICK_NAME, |player, _| {
            player.bind_nick_name_response(nick_name)
        })
    }

    fn use_rename_card(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<i64>,
        nick_name: &str,
    ) -> ShardResult {
        let inst = inst_id.map(|value| value.to_string());
        self.commit_user_request(uid, now, OP_USE_RENAME_CARD, |player, package| {
            player.use_rename_card_response(now, item_id, inst.as_deref(), nick_name, package)
        })
    }

    fn buy_ap(&mut self, uid: &str, now: i64) -> ShardResult {
        self.commit_user_request(uid, now, OP_BUY_AP, |player, package| {
            player.buy_ap_response(now, package)
        })
    }

    fn exchange_diamond_shard(&mut self, uid: &str, now: i64, count: i64) -> ShardResult {
        self.commit_user_request(uid, now, OP_EXCHANGE_DIAMOND_SHARD, |player, package| {
            player.exchange_diamond_shard_response(count, package)
        })
    }

    fn use_items(&mut self, uid: &str, now: i64, items: &serde_json::Value) -> ShardResult {
        self.commit_user_request(uid, now, OP_USE_ITEMS, |player, package| {
            player.use_items_response(items, now, package)
        })
    }

    fn use_item(
        &mut self,
        uid: &str,
        now: i64,
        item_id: &str,
        inst_id: Option<&str>,
        count: i64,
    ) -> ShardResult {
        self.commit_user_request(uid, now, OP_USE_ITEM, |player, _| {
            player.use_item_response(now, item_id, inst_id, count)
        })
    }

    /// /building/workshopSynthesis：推进并合成于候选状态，种子由 WAL 序号与请求推导。
    fn workshop_synthesis(
        &mut self,
        uid: &str,
        now: i64,
        formula_id: &str,
        times: i64,
    ) -> ShardResult {
        // 先物化（恢复失败时不要写一条无法重放的 WAL 记录）。
        self.player_mut(uid).map_err(anyhow_to_shard)?;
        let Some(package) = self.resources.package.clone() else {
            // 没有内容包就没有配方表，按 no-op 返回（保持客户端交互不报错）。
            let player = self
                .players
                .get_mut(uid)
                .expect("player entry was just ensured");
            return Ok(player.workshop_synthesis_reply(None));
        };
        let seq = match self.store.as_ref() {
            Some(store) => store.next_seq(),
            None => {
                self.synthesis_seq += 1;
                self.synthesis_seq
            }
        };
        let mut prepared = self
            .players
            .get(uid)
            .expect("prepared player")
            .player
            .fork();
        let seed = dtnext_rules::synthesis_seed(uid, seq, now, formula_id, times);
        let mut rng = dtnext_rules::SeededRng::new(seed);
        let outcome = building::apply_workshop(
            &mut prepared,
            &self.resources.workshop_formulas,
            &self.resources.workshop_bonus,
            &self.resources.item_catalog,
            &self.resources.char_names,
            &package,
            now,
            formula_id,
            times,
            &mut rng,
            5,
        )
        .map_err(ShardError::from)?;
        let payload = serde_json::json!({
            "version": 5,
            "formulaId": formula_id,
            "times": times,
        });
        let payload = serde_json::to_vec(&payload).unwrap_or_default();
        if let Some(store) = self.store.as_mut() {
            store
                .append_checked(now, uid, OP_WORKSHOP_SYNTHESIS, &payload)
                .map_err(anyhow_to_shard)?;
        }
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.publish_state(prepared);
        Ok(player.workshop_synthesis_reply(
            outcome
                .item_id
                .as_deref()
                .map(|item_id| (item_id, outcome.applied)),
        ))
    }

    /// 在所属分片执行一条管理面控制命令。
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
            ControlRequest::StrongholdAdmin { now, command, reply } => {
                if !reply.is_closed() {
                    let result = self.resources.autochess_rooms.as_ref()
                        .ok_or(dtnext_core::ops_stronghold::Error::Unavailable)
                        .and_then(|rooms| rooms.admin(command, now));
                    let _ = reply.send(result);
                }
            }
            ControlRequest::OperatorGold { uid, edit, request_id, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_operator_gold(&uid, edit, &request_id));
                }
            }
            ControlRequest::BuildingFastForward { uid, now, edit, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_building_fast_forward(&uid, now, edit));
                }
            }
            ControlRequest::OperatorBackup { uid, now, operation, request_id, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_operator_backup(&uid, now, operation, &request_id));
                }
            }
            ControlRequest::OperatorMail { uid, now, operation, request_id, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_operator_mail(&uid, now, operation, &request_id));
                }
            }
            ControlRequest::ImportSave { uid, body, mode, reply } => {
                if !reply.is_closed() {
                    let _ = reply.send(self.control_import_save(&uid, &body, mode));
                }
            }
        }
    }

    /// 分片概要：只做计数/元数据读取，不动玩家状态。
    fn control_stats(&self) -> ControlStats {
        let (store_ok, wal_bytes, log_dir) = match self.store.as_ref() {
            Some(store) => {
                let status = store.status();
                (status.usable, status.wal_bytes, Some(status.log_dir))
            }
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
        if !self.known_player(uid).map_err(|err| ControlError::new(err.to_string()))? {
            return Ok(ControlReply::PlayerMeta(None));
        }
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
        if !self.known_player(uid).map_err(|err| ControlError::new(err.to_string()))? {
            return Ok(ControlReply::Partition(None));
        }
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

    fn known_player(&self, uid: &str) -> Result<bool> {
        if self.players.contains_key(uid) {
            return Ok(true);
        }
        match self.store.as_ref() {
            Some(store) => store.has_player(uid),
            None => Ok(false),
        }
    }

    /// 取玩家；不存在则从状态库或种子物化，并重放尾部 WAL。
    fn player_mut(&mut self, uid: &str) -> Result<&mut PlayerWorker> {
        let needs_load = !self.players.contains_key(uid);
        if needs_load && self.players.len() >= self.max_players {
            self.evict_lru()?;
        }
        let promote = self.make_hot_player_room(uid);
        if needs_load {
            let mut state = match self.store.as_mut() {
                Some(store) => store
                    .materialize(
                        &self.seed,
                        &replay::Context::from_resources(&self.resources),
                        uid,
                    )
                    .with_context(|| format!("load player state for uid {uid}"))?,
                None => {
                    let mut state = self
                        .seed
                        .load()
                        .with_context(|| format!("load player state for uid {uid}"))?;
                    if matches!(self.seed, PlayerSeed::Minimal) {
                        dtnext_rules::gacha::initialize_fresh_gacha_pity(&mut state)?;
                    }
                    state
                }
            };
            if self.store.is_none() {
                let repair = dtnext_rules::save_repair::prepare(
                    &mut state,
                    self.resources.package.as_deref(),
                    uid,
                )?;
                repair.apply(&mut state)?;
                state.clear_dirty();
            }
            self.players.insert(
                uid.to_owned(),
                PlayerWorker::new(state, self.resources.package.clone()),
            );
        }
        Ok(self.touch_player(uid, promote))
    }

    /// 社交查询也可能解析槽树。只触碰已经驻留的账号，保持查询的加载边界。
    fn touch_resident_player(&mut self, uid: &str) {
        if self.max_hot_players != 0 && self.players.contains_key(uid) {
            let promote = self.make_hot_player_room(uid);
            self.touch_player(uid, promote);
        }
    }

    fn make_hot_player_room(&mut self, uid: &str) -> bool {
        if self.max_hot_players == 0 || self.hot_players.contains(uid) {
            return false;
        }
        if self.hot_players.len() >= self.max_hot_players {
            let victim = self
                .hot_players
                .iter()
                .min_by_key(|uid| self.players[uid.as_str()].last_used)
                .cloned()
                .expect("hot player limit requires a victim");
            self.hot_players.remove(&victim);
            self.players
                .get_mut(&victim)
                .expect("hot player must be resident")
                .compact_memory();
        }
        true
    }

    fn touch_player(&mut self, uid: &str, promote: bool) -> &mut PlayerWorker {
        if promote {
            self.hot_players.insert(uid.to_owned());
        }
        self.access_seq += 1;
        let player = self
            .players
            .get_mut(uid)
            .expect("player entry was just ensured");
        player.last_used = self.access_seq;
        player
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

fn merge_account_push<const N: usize>(groups: [Option<Bytes>; N]) -> Result<Option<Bytes>, ShardError> {
    let mut groups = groups.into_iter().flatten();
    let Some(first) = groups.next() else { return Ok(None) };
    let Some(second) = groups.next() else { return Ok(Some(first)) };
    let mut events = Vec::new();
    for group in [first, second].into_iter().chain(groups) {
        events.extend(serde_json::from_slice::<Vec<serde_json::Value>>(&group)
            .map_err(|err| ShardError::internal(err.to_string()))?);
    }
    let bytes = serde_json::to_vec(&events).map_err(|err| ShardError::internal(err.to_string()))?;
    Ok(Some(bytes.into()))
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

fn random_battle_id() -> String {
    let bytes = rand::random::<[u8; 16]>();
    format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        u16::from_be_bytes([bytes[4], bytes[5]]),
        u16::from_be_bytes([bytes[6] & 0xf | 0x40, bytes[7]]),
        u16::from_be_bytes([bytes[8] & 0x3f | 0x80, bytes[9]]),
        u64::from_be_bytes([
            0, 0, bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
        ]),
    )
}

// 战斗重试可以返回原奖励；只有仍吻合当前存档的绝对值补丁才能重发。
fn quest_cached_delta_current(state: &mut dtnext_state::PlayerState, delta: &serde_json::Value) -> bool {
    use serde_json::Value;

    fn matches_patch<'a>(
        state: &mut dtnext_state::PlayerState,
        path: &mut Vec<&'a str>,
        patch: &'a Value,
        deleted: bool,
    ) -> bool {
        if let Some(map) = patch.as_object() {
            return map.iter().all(|(key, value)| {
                path.push(key);
                let ok = matches_patch(state, path, value, deleted);
                path.pop();
                ok
            });
        }
        if deleted {
            return patch.as_array().is_some_and(|keys| keys.iter().all(|key| {
                let Some(key) = key.as_str() else { return false; };
                path.push(key);
                let absent = state.get(path).is_none();
                path.pop();
                absent
            }));
        }
        !path.is_empty() && state.get(path).as_ref() == Some(patch)
    }

    let mut path = Vec::new();
    delta["modified"].is_object() && delta["deleted"].is_object()
        && matches_patch(state, &mut path, &delta["modified"], false)
        && matches_patch(state, &mut path, &delta["deleted"], true)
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
