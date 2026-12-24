//! 每分片线程独占本片玩家状态并按 uid 执行命令。

mod activities;
mod advanced_gacha;
mod april_fool;
mod arcade;
mod arkhub;
mod arkodc;
mod autochess;
mod autochess_verify1;
mod boss_rush;
mod building;
mod enemy_duel;
mod fifth_anniv;
mod football;
mod halfidle;
mod interlock;
mod mainline_bp;
mod multiplay;
mod multiplay_v3;
mod multiplay_verify2;
mod partition_wal;
mod persist;
mod player;
mod response_gzip;
mod response_push;
mod social;
mod team_quest;
mod vec_break;
use player::PlayerWorker;
use social::SocialDirectory;
mod commit;
mod control;
use control::validate_control_token;
mod combat;
mod gallery;
mod mail;
mod reply;
mod resident;
include!("operator_recovery.rs");
mod base_plan_snapshot;
mod operator_building;
mod operator_squad;
include!("operator_grants.rs");
mod execution;
mod operator_save;
mod pay;
mod player_journey;
pub mod player_ops;
mod quest_battle;
pub use execution::PlayerOperation;
mod resources;
mod rlv2;
mod router;
mod rune;
mod runtime;
mod sandbox;
mod save_import;
mod stage_fog;
mod storage;
mod story_collection_legacy;
mod sync;
mod update;
pub use arkhub::{
    arkhub_pixel_publish_period, arkhub_pixel_shard, ARKHUB_ACTIVITY_ID, ARKHUB_PIXEL_BYTES,
    ARKHUB_PIXEL_PUBLISH_LIMIT,
};
pub use persist::{
    OP_ACT38SIDE, OP_SHOP_BUY_CASH_GOOD, OP_SHOP_BUY_CLASSIC_GOOD, OP_SHOP_BUY_EPGS_GOOD,
    OP_SHOP_BUY_EXTRA_GOOD, OP_SHOP_BUY_FURNI_GOOD, OP_SHOP_BUY_FURNI_GROUP,
    OP_SHOP_BUY_GACHA_SKIN_GOOD, OP_SHOP_BUY_GP_GOOD, OP_SHOP_BUY_GP_GOOD_WITH_TICKET,
    OP_SHOP_BUY_HIGH_GOOD, OP_SHOP_BUY_LMTGS_GOOD, OP_SHOP_BUY_LOW_GOOD, OP_SHOP_BUY_REP_GOOD,
    OP_SHOP_BUY_SKIN_GOOD, OP_SHOP_BUY_SOCIAL_GOOD,
};
pub use resources::{import_startup_configs, load_standalone_content_configs, RuleCatalogs};
pub use update::{PlayerUpdate, UpdatePolicy};
mod server_notice;
use crate::persist::{
    OP_ACTIVITY_CHECKIN, OP_CAMPAIGN_V2_BATTLE_FINISH, OP_CAMPAIGN_V2_BATTLE_START,
    OP_CHAR_BUILD_ADDON_FINISH, OP_CHAR_BUILD_ADDON_START, OP_CRISIS_BATTLE_FINISH,
    OP_CRISIS_BATTLE_START, OP_CRISIS_BUY_GOODS, OP_CRISIS_CHALLENGE_REWARD_ALL,
    OP_CRISIS_CHALLENGE_REWARD_POINT, OP_CRISIS_CHALLENGE_REWARD_TASK, OP_CRISIS_GET_ALL_ITEMS,
    OP_CRISIS_GET_INFO, OP_CRISIS_UNLOCK_MAP_RANK, OP_CRISIS_UNLOCK_RUNE,
    OP_CRISIS_V2_BATTLE_FINISH, OP_CRISIS_V2_BATTLE_START, OP_CRISIS_V2_BUY_GOOD,
    OP_CRISIS_V2_CONFIRM_MISSIONS, OP_CRISIS_V2_GET_GOOD_LIST, OP_CRISIS_V2_GET_INFO,
    OP_QUEST_SAVE_REPLAY, OP_SET_PUSH_FLAG, OP_SYNC_DATA, OP_TRAINING_GROUND_BATTLE_FINISH,
    OP_TRAINING_GROUND_BATTLE_START,
};
pub use router::{
    ControlError, ControlHandle, ControlRequest, ControlResult, ControlRouter, ShardDispatchError,
    ShardHandle, ShardRouter,
};
pub use save_import::{preview_new_import, SaveImportError};
use storage::ShardStore;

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

pub const DEFAULT_MAX_PLAYERS_PER_SHARD: usize = 512;

pub const DEFAULT_SNAPSHOT_INTERVAL_MS: u64 = 60_000;

#[derive(Clone)]
pub struct PlayerSeed(Arc<PlayerState>);

impl PlayerSeed {
    pub fn starter() -> Result<Self> {
        let state = dtnext_rules::save_template(dtnext_rules::SaveTemplate::NewPlayer, None, 0)?;
        Ok(Self(Arc::new(state)))
    }

    pub fn from_save_json(bytes: &[u8]) -> Result<Self> {
        Ok(Self(Arc::new(PlayerState::from_save_json(bytes)?)))
    }

    pub fn instantiate(&self) -> PlayerState {
        self.0.fork()
    }
}

type PurchaseRestrictions = std::collections::BTreeMap<String, dtnext_config::PurchaseRestrictions>;

pub struct ShardOptions {
    /// 命令日志/快照根目录；None 表示不做持久化（进程内易失）。
    pub log_dir: Option<PathBuf>,
    pub cache_mib: Option<usize>,
    pub require_storage_on_start: bool,
    pub shard_database: dtnext_config::ShardDatabase,
    pub autochess_hidden_boss: Option<serde_json::Value>,
    pub autochess_season_path: Option<PathBuf>,
    pub autochess_regulation_path: Option<PathBuf>,
    pub package: Option<Arc<Package>>,
    pub rule_catalogs: Option<RuleCatalogs>,
    /// 本机系统配置库；不用于读取玩法内容。
    pub config: Option<Arc<dtnext_store::ConfigStore>>,
    pub content_configs: dtnext_rules::ConfigBlobs,
    pub custom_gameplay_inputs: bool,
    pub custom_rune_catalog_path: Option<PathBuf>,
    pub shop_free_cash: bool,
    pub purchase_restrictions: Arc<PurchaseRestrictions>,
    pub crisis_v1_season: String,
    pub crisis_v2_season: String,
    pub crisis_v2_start_ts: Option<i64>,
    /// 显式初代危机合约归档日；None = 禁用。
    pub rune_archive_day: Option<u8>,

    pub max_players_per_shard: usize,
    pub max_hot_players_per_shard: usize,
    pub snapshot_interval_ms: u64,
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
            rule_catalogs: None,
            config: None,
            content_configs: Default::default(),
            custom_gameplay_inputs: false,
            custom_rune_catalog_path: None,
            shop_free_cash: false,
            purchase_restrictions: Default::default(),
            crisis_v1_season: "cc1".to_string(),
            crisis_v2_season: "cc1".to_string(),
            crisis_v2_start_ts: None,
            rune_archive_day: None,
            max_players_per_shard: DEFAULT_MAX_PLAYERS_PER_SHARD,
            max_hot_players_per_shard: 0,
            snapshot_interval_ms: DEFAULT_SNAPSHOT_INTERVAL_MS,
            specialization_time_zero: false,
        }
    }
}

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
        Self {
            bytes: bytes.into(),
            gzip: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ShardError {
    pub status: u16,
    pub body: Bytes,
}

pub type ShardResult<T = ShardReply> = std::result::Result<T, ShardError>;

impl ShardError {
    pub fn dynamic(def: errors::ErrorDef, msg: impl AsRef<str>) -> Self {
        Self {
            status: def.status,
            body: Bytes::from(errors::body_with_msg(def, msg.as_ref())),
        }
    }

    pub fn unavailable(msg: impl Into<String>) -> Self {
        Self::dynamic(errors::SHARD_ERROR, msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::dynamic(errors::INTERNAL_SERVER_ERROR, msg.into())
    }
}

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
    snapshot_interval: Option<Duration>,
    specialization_time_zero: bool,
}

impl ShardWorker {
    fn new(
        shard_id: usize,
        seed: PlayerSeed,
        resources: Arc<resources::ShardResources>,
        settings: resources::ShardSettings,
        mut store: Option<ShardStore>,
        social_directory: Arc<SocialDirectory>,
    ) -> Self {
        if let Some(store) = store.as_mut() {
            store.exchange_guard = resources.arkhub_exchanges.clone();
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
        Self {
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
        }
    }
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
