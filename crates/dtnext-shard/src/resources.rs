//! 启动时加载的共享只读资源与各分片的运行设置。

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context;
use dtnext_data::Package;
use dtnext_rules::mail::MailTemplate;
use dtnext_rules::{
    BlobSource, BuildingConstants, ClueConstants, FurnitureIndex, ManufactFormula,
    TradingConstants, WorkshopFormula,
};
use dtnext_rules::activity_checkin::SwitchReleases;
use sha2::{Digest, Sha256};

use super::ShardOptions;

const SWITCH_RELEASES_KEY: &str = "activity/switch-releases.json";

fn parse_switch_releases(bytes: &[u8]) -> anyhow::Result<SwitchReleases> {
    let releases: SwitchReleases = serde_json::from_slice(bytes)?;
    anyhow::ensure!(
        releases.iter().all(|(id, rows)| !id.trim().is_empty()
            && rows.iter().all(|(id, ts)| !id.trim().is_empty() && *ts > 0)),
        "开关签到须配置有效的活动 ID、奖励 ID 和 Unix 秒"
    );
    Ok(releases)
}

pub fn import_switch_releases(store: &dtnext_store::Store, path: &Path) -> anyhow::Result<bool> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error).with_context(|| format!("读取开关签到配置：{}", path.display())),
    };
    parse_switch_releases(&bytes)
        .with_context(|| format!("解析开关签到配置：{}", path.display()))?;
    if store.config_get(SWITCH_RELEASES_KEY)?.as_deref() == Some(bytes.as_slice()) {
        return Ok(false);
    }
    store.config_set(SWITCH_RELEASES_KEY, &bytes)?;
    Ok(true)
}

/// 跑马灯文件存在时覆盖旧配置；缺失不影响现有库配置。
pub fn import_system_marquee(store: &dtnext_store::Store, path: &std::path::Path) -> anyhow::Result<bool> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err).context("读取系统跑马灯"),
    };
    let _: dtnext_rules::system_push::Marquee = serde_json::from_slice(&bytes)
        .context("解析系统跑马灯")?;
    let key = "system/marquee.json";
    if store.config_get(key)?.as_deref() == Some(bytes.as_slice()) {
        return Ok(false);
    }
    store.config_set(key, &bytes)?;
    Ok(true)
}

/// 同一次启动共享规则数据和奇象交换提交记录。玩家状态仍由各分片独占。
pub(super) struct ShardResources {
    pub(super) package: Option<Arc<Package>>,
    pub(super) stage_drop_patterns: Option<dtnext_rules::battle::drop_patterns::DropPatterns>,
    pub(super) switch_releases: SwitchReleases,
    pub(super) checkin_totals: super::activity_checkin::CheckinTotals,
    pub(super) team_quest_contents: BTreeMap<String, dtnext_rules::team_quest::Content>,
    pub(super) team_quest_journal: Option<super::team_quest::Journal>,
    pub(super) arkhub_exchanges: Option<Arc<super::arkhub::ExchangeJournal>>,
    pub(super) autochess: Option<Arc<dtnext_rules::autochess::AutoChessData>>,
    pub(super) autochess_season: Option<Arc<dtnext_rules::autochess::AutoChessData>>,
    pub(super) autochess_rooms: Option<Arc<super::autochess::rooms::RoomJournal>>,
    pub(super) sandbox_v2: Option<dtnext_rules::sandbox_v2::Content>,
    pub(super) sandbox_v3: Option<dtnext_rules::sandbox_v3::Content>,
    pub(super) rlv2_map: dtnext_rules::rlv2_map::MapConfig,
    pub(super) rlv2_pools: dtnext_rules::rlv2_pools::PoolConfig,
    /// 缺失时禁用干员凭证池，其余凭证照常。
    pub(super) voucher: Option<Arc<dtnext_rules::VoucherTable>>,
    pub(super) shop: Option<Arc<dtnext_rules::ShopTables>>,
    pub(super) template_shop: Option<Arc<dtnext_rules::TemplateShopTables>>,
    pub(super) crisis: Option<Arc<dtnext_rules::CrisisTables>>,
    pub(super) server_notice: bytes::Bytes,
    pub(super) system_marquee: Option<dtnext_rules::system_push::Marquee>,
    pub(super) rune_archive: Arc<dtnext_rules::rune::Tables>,
    pub(super) gacha: Option<Arc<dtnext_rules::GachaTables>>,
    pub(super) pay: Option<Arc<dtnext_rules::PayTables>>,
    /// 配置库里的种子邮件模板；空表示不生成种子邮件。
    pub(super) mail_seed: Vec<MailTemplate>,
    pub(super) recal_rune: Arc<dtnext_rules::RecalRuneTables>,
    pub(super) training_ground: Arc<dtnext_rules::TrainingGroundTables>,
    /// 内容包缺失时保留原有的空表和常量默认值。
    pub(super) manufact_formulas: HashMap<String, ManufactFormula>,
    pub(super) manufact_input_capacity: i64,
    pub(super) workshop_formulas: HashMap<String, WorkshopFormula>,
    pub(super) workshop_bonus: HashMap<String, Vec<String>>,
    pub(super) item_catalog: dtnext_rules::ItemCatalog,
    pub(super) char_names: dtnext_rules::CharNameIndex,
    pub(super) building_constants: BuildingConstants,
    pub(super) trading: TradingConstants,
    pub(super) clue: ClueConstants,
    pub(super) furniture: Arc<FurnitureIndex>,
    pub(super) max_favor: i64,
}

impl ShardResources {
    pub(super) fn load(options: &ShardOptions, shards: usize) -> anyhow::Result<Self> {
        let stage_drop_patterns = options.stage_drop_patterns_path.as_deref()
            .map(|path| -> anyhow::Result<_> {
                let bytes = std::fs::read(path)?;
                Ok(dtnext_rules::battle::drop_patterns::DropPatterns::from_json(&bytes)?)
            }).transpose().context("读取普通关逐局掉落模式")?;
        let rlv2_map = match options.rlv2_map_path.as_deref() {
            Some(path) => {
                let bytes = std::fs::read(path)
                    .with_context(|| format!("read rlv2 map config: {}", path.display()))?;
                dtnext_rules::rlv2_map::MapConfig::from_json(&bytes)
                    .with_context(|| format!("parse rlv2 map config: {}", path.display()))?
            }
            None => dtnext_rules::rlv2_map::MapConfig::default(),
        };
        let rlv2_pools = match options.rlv2_pool_path.as_deref() {
            Some(path) => {
                let bytes = std::fs::read(path)
                    .with_context(|| format!("read rlv2 pool config: {}", path.display()))?;
                dtnext_rules::rlv2_pools::PoolConfig::from_json(&bytes)
                    .with_context(|| format!("parse rlv2 pool config: {}", path.display()))?
            }
            None => dtnext_rules::rlv2_pools::PoolConfig::default(),
        };
        // 静态配置统一从配置库（data/config.redb）读取；外置 JSON 只是首次导入来源。
        let config_store = options.config.as_deref();
        let load_blobs = |prefix: &str| -> dtnext_rules::MemorySource {
            let mut source = dtnext_rules::MemorySource::new();
            let Some(store) = config_store else {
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
        let switch_releases = load_blobs("activity/")
            .blob("switch-releases.json")
            .and_then(|bytes| match parse_switch_releases(&bytes) {
                Ok(releases) => Some(releases),
                Err(error) => {
                    tracing::warn!(%error, "invalid switch reward release configuration");
                    None
                }
            })
            .unwrap_or_default();
        let system_marquee = load_blobs("system/")
            .blob("marquee.json")
            .map(|bytes| serde_json::from_slice(&bytes).context("解析 system/marquee.json"))
            .transpose()?;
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
            )
            .with_v2_start(options.crisis_v2_start_ts)
            .with_package(options.package.as_deref());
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
        let rune_archive = Arc::new(dtnext_rules::rune::Tables::bundled(
            options.rune_archive_day,
        )?);
        let gacha = match (options.package.as_deref(), config_store) {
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
            match config_store.and_then(|store| match store.config_get("mail/seed.json") {
                Ok(bytes) => bytes,
                Err(err) => {
                    tracing::warn!(error = %err, "read mail seed row failed");
                    None
                }
            }) {
                Some(bytes) => match dtnext_rules::mail::load_seed_bytes(&bytes) {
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

        let package = options.package.clone();
        let sandbox_v2 = package.as_deref().and_then(|package| {
            match dtnext_rules::sandbox_v2::Content::load(package) {
                Ok(content) => content,
                Err(error) => {
                    tracing::warn!(%error, "无法加载沙洲遗闻内容");
                    None
                }
            }
        });
        let sandbox_v3 = package.as_deref().and_then(|package| {
            match dtnext_rules::sandbox_v3::Content::load(package) {
                Ok(content) => content,
                Err(error) => {
                    tracing::warn!(%error, "无法加载重启锚点内容");
                    None
                }
            }
        });
        let autochess_gate = options.autochess_hidden_boss.clone()
            .map(serde_json::from_value).transpose()
            .context("parse autochess_hidden_boss")?;
        let autochess = package.as_deref()
            .and_then(dtnext_rules::autochess::AutoChessData::load)
            .map(|mut data| {
                if let Some(gate) = autochess_gate.clone().filter(|_| !data.is_legacy()) {
                    data.hidden_boss_gate = gate;
                }
                data
            })
            .map(Arc::new);
        let (packed_season, autochess) = if autochess.as_deref().is_some_and(|data| data.is_legacy()) {
            (autochess, None)
        } else {
            (None, autochess)
        };
        let autochess = if let Some(path) = &options.autochess_regulation_path {
            let package = package.as_ref().context("规程活动配置需要数据包")?;
            let bytes = std::fs::read(path)
                .with_context(|| format!("读取规程活动表 {}", path.display()))?;
            let mut hash = Sha256::new();
            hash.update(package.content_hash.as_bytes());
            hash.update(&bytes);
            let mut data = dtnext_rules::autochess::AutoChessData::load_regulation_json(
                format!("{:x}", hash.finalize()), &bytes,
            ).with_context(|| format!("解析规程 V3_1 活动表 {}", path.display()))?;
            if let Some(gate) = autochess_gate {
                data.hidden_boss_gate = gate;
            }
            Some(Arc::new(data))
        } else {
            autochess
        };
        let autochess_season = if let Some(path) = &options.autochess_season_path {
            let package = package.as_ref().context("历史卫戍协议需要内容包")?;
            let bytes = std::fs::read(path)
                .with_context(|| format!("读取历史卫戍协议活动表 {}", path.display()))?;
            let mut hash = Sha256::new();
            hash.update(package.content_hash.as_bytes());
            hash.update(&bytes);
            let data = dtnext_rules::autochess::AutoChessData::load_legacy_json(
                format!("{:x}", hash.finalize()),
                &bytes,
            ).with_context(|| format!("解析历史卫戍协议活动表 {}", path.display()))?;
            Some(Arc::new(data))
        } else {
            packed_season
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

        let mut team_quest_contents = BTreeMap::new();
        if let Some(package) = package.as_deref() {
            for id in dtnext_rules::team_quest::activity_ids(package) {
                match dtnext_rules::team_quest::load(package, &id) {
                    Ok(content) => {
                        team_quest_contents.insert(id, content);
                    }
                    Err(error) => tracing::warn!(activity_id = %id, %error, "共竞目标内容不可用"),
                }
            }
        }
        let team_quest_journal = (!team_quest_contents.is_empty())
            .then(|| super::team_quest::Journal::open(options.log_dir.as_deref()))
            .transpose()?;
        let arkhub_exchanges = options
            .log_dir
            .as_ref()
            .filter(|_| {
                package
                    .as_deref()
                    .and_then(dtnext_rules::arkhub::configuration)
                    .is_some()
            })
            .map(|dir| {
                super::arkhub::ExchangeJournal::open(&dir.join("arkhub-exchanges.redb"))
                    .map(Arc::new)
            })
            .transpose()?;
        let autochess_rooms = autochess.as_ref().or(autochess_season.as_ref()).and_then(|_| options.log_dir.as_deref()).and_then(|path| {
            match super::autochess::rooms::RoomJournal::open(path) {
                Ok(journal) => Some(Arc::new(journal)),
                Err(error) => {
                    tracing::warn!(%error, "AutoChess room journal unavailable");
                    None
                }
            }
        });
        Ok(Self {
            checkin_totals: super::activity_checkin::CheckinTotals::new(shards),
            team_quest_contents,
            team_quest_journal,
            switch_releases,
            package,
            stage_drop_patterns,
            arkhub_exchanges,
            autochess,
            autochess_season,
            autochess_rooms,
            sandbox_v2,
            sandbox_v3,
            rlv2_map,
            rlv2_pools,
            voucher,
            shop,
            template_shop,
            crisis,
            server_notice: super::server_notice::load(config_store)?,
            system_marquee,
            rune_archive,
            gacha,
            pay,
            mail_seed,
            recal_rune,
            training_ground,
            manufact_formulas,
            manufact_input_capacity,
            workshop_formulas,
            workshop_bonus,
            item_catalog,
            char_names,
            building_constants,
            trading,
            clue,
            furniture,
            max_favor,
        })
    }
}

/// 分片启动和运行参数，不携带规则数据或配置库连接。
#[derive(Clone)]
pub(super) struct ShardSettings {
    pub(super) log_dir: Option<PathBuf>,
    pub(super) cache_mib: usize,
    pub(super) database: dtnext_core::config::ShardDatabase,
    pub(super) pay_orders_path: Option<PathBuf>,
    pub(super) mail_legacy_path: Option<PathBuf>,
    pub(super) max_players: usize,
    pub(super) max_hot_players: usize,
    pub(super) snapshot_interval_ms: u64,
    pub(super) shop_free_cash: bool,
    pub(super) purchase_restrictions: Arc<super::PurchaseRestrictions>,
    pub(super) specialization_time_zero: bool,
}

impl From<ShardOptions> for ShardSettings {
    fn from(options: ShardOptions) -> Self {
        Self {
            log_dir: options.log_dir,
            database: options.shard_database,
            cache_mib: options.cache_mib.unwrap_or(if options.max_hot_players_per_shard == 0 { 32 } else { 8 }),
            pay_orders_path: options.pay_orders_path,
            mail_legacy_path: options.mail_legacy_path,
            max_players: options.max_players_per_shard.max(1),
            max_hot_players: options.max_hot_players_per_shard,
            snapshot_interval_ms: options.snapshot_interval_ms,
            shop_free_cash: options.shop_free_cash,
            purchase_restrictions: options.purchase_restrictions,
            specialization_time_zero: options.specialization_time_zero,
        }
    }
}
