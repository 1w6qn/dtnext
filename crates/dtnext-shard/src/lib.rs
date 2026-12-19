//! 每分片线程独占本片玩家状态并按 uid 执行命令。
//! 请求循环见 `runtime`；`storage` 管理存储生命周期，`replay` 只应用已持久化的版本化结果。

mod activities;
mod advanced_gacha;
mod vec_break;
mod team_quest;
mod interlock;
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
mod building;
mod persist;
mod partition_wal;
mod response_push;
mod response_gzip;
mod player;
mod social;
use social::SocialDirectory;
use player::PlayerWorker;
mod commit;
mod control;
use control::validate_control_token;
mod resident;
mod reply;
mod combat;
mod gallery;
mod mail;
mod operator_backup;
mod operator_building;
mod base_plan_snapshot;
mod operator_squad;
mod operator_replay;
mod operator_gold;
mod operator_progress;
mod pay;
mod quest_battle;
mod player_journey;
mod crisis;
mod replay;
mod execution;
pub mod player_ops;
pub use execution::PlayerOperation;
mod resources;
mod rlv2;
mod sandbox;
mod router;
mod rune;
mod runtime;
mod save_import;
mod sync;
mod stage_fog;
mod story_collection_legacy;
mod storage;
mod tower;
mod update;
pub use persist::{
    OP_ACT38SIDE, OP_SHOP_BUY_CASH_GOOD, OP_SHOP_BUY_CLASSIC_GOOD, OP_SHOP_BUY_EPGS_GOOD,
    OP_SHOP_BUY_EXTRA_GOOD, OP_SHOP_BUY_FURNI_GOOD, OP_SHOP_BUY_FURNI_GROUP,
    OP_SHOP_BUY_GACHA_SKIN_GOOD, OP_SHOP_BUY_GP_GOOD, OP_SHOP_BUY_GP_GOOD_WITH_TICKET,
    OP_SHOP_BUY_HIGH_GOOD, OP_SHOP_BUY_LMTGS_GOOD, OP_SHOP_BUY_LOW_GOOD, OP_SHOP_BUY_REP_GOOD,
    OP_SHOP_BUY_SKIN_GOOD, OP_SHOP_BUY_SOCIAL_GOOD,
};
pub use update::{PlayerUpdate, UpdatePolicy};
pub use arkhub::{arkhub_pixel_publish_period, arkhub_pixel_shard, ARKHUB_ACTIVITY_ID, ARKHUB_PIXEL_BYTES, ARKHUB_PIXEL_PUBLISH_LIMIT};
pub use resources::import_startup_configs;
mod server_notice;
pub use router::{
    ControlError, ControlHandle, ControlPlayerMeta, ControlReply, ControlRequest,
    ControlResult, ControlRouter, ControlStats, ShardDispatchError, ShardHandle, ShardRouter,
};
pub use save_import::{SaveImport, SaveImportError, SaveImportMode};
use player_ops::building::ClueOp;
use storage::ShardStore;
use crate::persist::{
    OP_ACTIVITY_CHECKIN, OP_CAMPAIGN_V2_BATTLE_FINISH, OP_CAMPAIGN_V2_BATTLE_START,
    OP_CHAR_BUILD_ADDON_FINISH, OP_CHAR_BUILD_ADDON_START, OP_CRISIS_BATTLE_FINISH,
    OP_CRISIS_BATTLE_START, OP_CRISIS_BUY_GOODS, OP_CRISIS_CHALLENGE_REWARD_ALL,
    OP_CRISIS_CHALLENGE_REWARD_POINT, OP_CRISIS_CHALLENGE_REWARD_TASK, OP_CRISIS_GET_ALL_ITEMS,
    OP_CRISIS_GET_INFO, OP_CRISIS_UNLOCK_MAP_RANK, OP_CRISIS_UNLOCK_RUNE,
    OP_CRISIS_V2_BATTLE_FINISH, OP_CRISIS_V2_BATTLE_START, OP_CRISIS_V2_BUY_GOOD,
    OP_CRISIS_V2_CONFIRM_MISSIONS, OP_CRISIS_V2_GET_GOOD_LIST, OP_CRISIS_V2_GET_INFO,
    OP_GRANT_MAIL_ITEMS, OP_QUEST_BATTLE_FINISH, OP_QUEST_BATTLE_START, OP_QUEST_SAVE_REPLAY,
    OP_RLV2_ACTIVE_RECRUIT_TICKET, OP_RLV2_BANK_PUT, OP_RLV2_BANK_WITHDRAW, OP_RLV2_BATTLE_FINISH,
    OP_RLV2_CHOOSE_BATTLE_REWARD, OP_RLV2_CHOOSE_INITIAL_EXPLORE_TOOL,
    OP_RLV2_CHOOSE_INITIAL_RECRUIT_SET, OP_RLV2_CHOOSE_INITIAL_RELIC, OP_RLV2_CLOSE_RECRUIT_TICKET,
    OP_RLV2_CONFIRM_PREDICT, OP_RLV2_CONFIRM_TRADER_RETURN, OP_RLV2_CONFIRM_ZONE_REWARD,
    OP_RLV2_CREATE_GAME, OP_RLV2_DICE_CHOICE, OP_RLV2_FINISH_BATTLE_REWARD, OP_RLV2_FINISH_EVENT,
    OP_RLV2_GAME_SETTLE, OP_RLV2_GET_TICKET_ASSIST_LIST, OP_RLV2_GIVE_UP_GAME,
    OP_RLV2_GRID_ZONE_EMPTY_STEP, OP_RLV2_GRID_ZONE_MOVE_AND_BATTLE_START,
    OP_RLV2_GRID_ZONE_MOVE_TO, OP_RLV2_GRID_ZONE_READ_STEP_ZERO, OP_RLV2_MOVE_AND_BATTLE_START,
    OP_RLV2_MOVE_TO, OP_RLV2_READ_ENDING_CHANGE, OP_RLV2_RECRUIT_ASSIST_CHAR, OP_RLV2_RECRUIT_CHAR,
    OP_RLV2_REFRESH_SHOP, OP_RLV2_REROLL_NODE, OP_RLV2_SELECT_CHOICE, OP_RLV2_SET_PINNED,
    OP_RLV2_SHOP_ACTION, OP_RLV2_SHOP_BATTLE_START, OP_RLV2_SPECIAL_ZONE_LEAVE,
    OP_RLV2_STASH_RECRUIT_TICKET, OP_RLV2_USE_STASHED_TICKET, OP_SET_PUSH_FLAG, OP_SYNC_DATA,
    OP_TRAINING_GROUND_BATTLE_FINISH, OP_TRAINING_GROUND_BATTLE_START, OP_VISIT_BUILDING,
};


use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result};
use bytes::Bytes;
use dtnext_contract::encode::EMPTY_DELTA;
use dtnext_contract::{errors, response};
use dtnext_data::Package;
use dtnext_ops::read_timing::{self, PartitionTiming, Phase as ReadPhase};
use dtnext_rules::RuleError;
use dtnext_state::PlayerState;
use tokio::sync::oneshot;

/// 训练场战斗号在同一进程内递增，保证冻结时钟下多次开战不撞号。
static TRAINING_BATTLE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// 每分片常驻玩家上限；超出时按 LRU 淘汰并持久化脏分区。
pub const DEFAULT_MAX_PLAYERS_PER_SHARD: usize = 512;

/// 默认快照间隔（毫秒）；0 表示禁用自动快照（仅关停/显式触发时写）。
pub const DEFAULT_SNAPSHOT_INTERVAL_MS: u64 = 60_000;

/// 玩家初始状态来源：每个玩家独立加载，分片内不共享可变状态。
#[derive(Clone)]
pub enum PlayerSeed {
    /// 无存档时使用的最小状态。
    Minimal,
    /// 存档 JSON 模板（user 全量对象），只共享不可变字节。
    Json(Arc<Vec<u8>>),
}

impl PlayerSeed {
    /// 加载一个全新的玩家状态。
    pub fn load(&self) -> Result<PlayerState> {
        match self {
            PlayerSeed::Minimal => Ok(dtnext_rules::save_template(dtnext_rules::SaveTemplate::NewPlayer, None, 0)?),
            // 分区字节与种子缓冲共享（零拷贝）：每个玩家只解析自己碰到的分区。
            PlayerSeed::Json(bytes) => PlayerState::from_save_shared(Arc::clone(bytes)),
        }
    }
}

type PurchaseRestrictions = std::collections::BTreeMap<String, dtnext_config::PurchaseRestrictions>;

/// 分片运行时选项。
pub struct ShardOptions {
    /// 命令日志/快照根目录；None 表示不做持久化（进程内易失）。
    pub log_dir: Option<PathBuf>,
    pub cache_mib: Option<usize>,
    pub require_storage_on_start: bool,
    pub shard_database: dtnext_config::ShardDatabase,
    pub autochess_hidden_boss: Option<serde_json::Value>,
    pub autochess_season_path: Option<PathBuf>,
    pub autochess_regulation_path: Option<PathBuf>,
    /// 共享只读内容包（mmap + schema，Arc 计数）。
    pub package: Option<Arc<Package>>,
    pub stage_drop_patterns_path: Option<PathBuf>,
    /// 服务端配置库（`data/config.redb`）：商店/危机/凭证/寻访详情/邮件种子都从这里读；
    /// None = 静态配置全部禁用（端点退化）。
    pub config: Option<Arc<dtnext_store::ConfigStore>>,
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
            shard_database: dtnext_config::ShardDatabase::Redb,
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

impl ShardReply {
    fn json(value: &(impl serde::Serialize + ?Sized)) -> ShardResult {
        Ok(Self::plain(serde_json::to_vec(value)?))
    }

    fn plain(bytes: impl Into<Bytes>) -> Self {
        Self { bytes: bytes.into(), gzip: false }
    }
}

/// 分片回传的业务错误（已带 HTTP 状态码与响应体，reactor 直接写回）。
#[derive(Debug, Clone)]
pub struct ShardError {
    pub status: u16,
    pub body: Bytes,
}

/// 分片请求的统一结果类型。
pub type ShardResult<T = ShardReply> = std::result::Result<T, ShardError>;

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

impl From<serde_json::Error> for ShardError {
    fn from(error: serde_json::Error) -> Self {
        Self::internal(error.to_string())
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

fn anyhow_to_shard(err: anyhow::Error) -> ShardError {
    if err.is::<dtnext_store::wal::CommitOutcomeUnknown>() {
        return ShardError::unavailable("写入结果未确认，须在重启恢复后核对玩家状态，请勿重复提交");
    }
    ShardError::internal(err.to_string())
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
    social_directory: Arc<SocialDirectory>,
    evicted_deletes: HashMap<String, dtnext_state::PendingDeletes>,
    max_hot_players: usize,
    hot_players: HashSet<String>,
    hot_order: std::collections::BTreeSet<u64>,
    resident_order: std::collections::BTreeMap<u64, String>,
    /// 单调递增的访问序号，用于 LRU 淘汰。
    access_seq: u64,
    /// 无持久化的分片用这个计数器给合成随机种子提供"序号"（有 WAL 时用记录序号）。
    synthesis_seq: u64,
    /// 以启动配置为准，存储关闭或不可用时不能退回内存提交。
    memory_only: bool,
    store: Option<ShardStore>,
    /// 自动快照间隔；None = 禁用自动快照（关停时仍会写最终快照）。
    snapshot_interval: Option<Duration>,
    /// 专精训练是否即时完成。
    specialization_time_zero: bool,
}

impl ShardWorker {
    fn new(
        shard_id: usize,
        seed: PlayerSeed,
        resources: Arc<resources::ShardResources>,
        settings: resources::ShardSettings,
        store: Option<ShardStore>,
        social_directory: Arc<SocialDirectory>,
    ) -> Self {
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
            social_directory,
            evicted_deletes: HashMap::new(),
            max_hot_players: settings.max_hot_players,
            hot_players: HashSet::new(),
            hot_order: std::collections::BTreeSet::new(),
            resident_order: std::collections::BTreeMap::new(),
            access_seq: 0,
            synthesis_seq: 0,
            memory_only: settings.log_dir.is_none(),
            store,
            snapshot_interval,
            shop_free_cash: settings.shop_free_cash,
            purchase_restrictions: settings.purchase_restrictions,
            specialization_time_zero: settings.specialization_time_zero,
        };
        worker.import_legacy_mail(settings.mail_legacy_path.as_deref());
        worker.import_legacy_pay_orders(settings.pay_orders_path.as_deref());
        worker
    }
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
    Ok(ShardReply::plain(bytes))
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
