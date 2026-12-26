use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context;
use dtnext_data::Package;
use dtnext_rules::activity_checkin::SwitchReleases;
use dtnext_rules::mail::MailTemplate;
use dtnext_rules::{
    BuildingConstants, ClueConstants, ConfigBlobs, FurnitureIndex, ManufactFormula,
    TradingConstants, WorkshopFormula,
};
use sha2::{Digest, Sha256};

use super::ShardOptions;
use crate::activities::checkin::CheckinTotals;

mod config_import;
pub use config_import::{import_startup_configs, load_standalone_content_configs};

const SWITCH_RELEASES_KEY: &str = "activity/switch-releases.json";

const MARQUEE: &str = "system/marquee.json";
const VOUCHER: &str = "depot/voucher.json";
const GACHA_DETAIL: &str = "gacha/gacha_detail_table.json";
const MAIL: &str = "mail/seed.json";

fn parse_switch_releases(bytes: &[u8]) -> anyhow::Result<SwitchReleases> {
    let releases: SwitchReleases = dtnext_json::from_slice(bytes)?;
    anyhow::ensure!(
        releases.iter().all(|(id, rows)| !id.trim().is_empty()
            && rows.iter().all(|(id, ts)| !id.trim().is_empty() && *ts > 0)),
        "开关签到须配置有效的活动 ID、奖励 ID 和 Unix 秒"
    );
    Ok(releases)
}

type Drops = dtnext_rules::battle::drop_patterns::DropPatterns;
type Rlv2 = dtnext_rules::rlv2::catalog::Catalog;

#[derive(Clone)]
pub struct RuleCatalogs {
    drops: Arc<Drops>,
    pub rlv2: Arc<Rlv2>,
}

impl RuleCatalogs {
    pub fn from_bytes(drops: &[u8], rlv2: &[u8]) -> anyhow::Result<Self> {
        Ok(Self {
            drops: Arc::new(Drops::from_json(drops)?),
            rlv2: Arc::new(Rlv2::parse(rlv2)?),
        })
    }

    pub fn load_drops() -> anyhow::Result<Arc<Drops>> {
        let bytes = dtnext_data::resources::drop_catalog_bytes().context("读取 data/drop.json")?;
        Ok(Arc::new(Drops::from_json(&bytes)?))
    }

    pub fn load_rlv2() -> anyhow::Result<Arc<Rlv2>> {
        let bytes = dtnext_data::resources::rlv2_catalog_bytes().context("读取 data/rlv2.json")?;
        Ok(Arc::new(Rlv2::parse(&bytes)?))
    }

    pub fn load() -> anyhow::Result<Self> {
        Ok(Self {
            drops: Self::load_drops()?,
            rlv2: Self::load_rlv2()?,
        })
    }

    pub fn bind(&self, package: &Package) -> anyhow::Result<()> {
        package.bind_rule_inputs(vec![self.drops.clone(), self.rlv2.clone()])
    }
}

/// 同一次启动共享规则数据和奇象交换提交记录。玩家状态仍由各分片独占。
pub(super) struct ShardResources {
    pub(super) package: Option<Arc<Package>>,
    pub(super) switch_releases: SwitchReleases,
    pub(super) checkin_totals: CheckinTotals,
    pub(super) act54side: Option<dtnext_rules::act54side::Config>,
    pub(super) team_quest_contents: BTreeMap<String, dtnext_rules::team_quest::Content>,
    pub(super) team_quest_journal: Option<super::team_quest::Journal>,
    pub(super) arkhub_exchanges: Option<Arc<super::arkhub::ExchangeJournal>>,
    pub(super) autochess: Option<Arc<dtnext_rules::autochess::AutoChessData>>,
    pub(super) autochess_season: Option<Arc<dtnext_rules::autochess::AutoChessData>>,
    pub(super) autochess_rooms: Option<Arc<super::autochess::rooms::RoomJournal>>,
    pub(super) autochess_rooms_unavailable: bool,
    pub(super) autochess_edits: tokio::sync::broadcast::Sender<String>,
    pub(super) sandbox_v2: Option<dtnext_rules::sandbox_v2::Content>,
    pub(super) sandbox_v3: Option<dtnext_rules::sandbox_v3::Content>,
    /// 缺失时禁用干员凭证池，其余凭证照常。
    pub(super) voucher: Option<Arc<dtnext_rules::VoucherTable>>,
    /// 只核对配置与内容包是否来自同一发布，不代表客户端货架版本。
    pub(super) shop_release_match: Option<bool>,
    pub(super) shop: Arc<dtnext_rules::ShopTables>,
    pub(super) template_shop: Arc<dtnext_rules::TemplateShopTables>,
    pub(super) crisis: Option<Arc<dtnext_rules::CrisisTables>>,
    pub(super) server_notice: bytes::Bytes,
    pub(super) system_marquee: Option<dtnext_rules::push_refresh::Marquee>,
    pub(super) rune_archive: Option<Arc<dtnext_rules::rune::Tables>>,
    pub(super) gacha: Option<Arc<dtnext_rules::GachaTables>>,
    pub(super) pay: Option<Arc<dtnext_rules::PayTables>>,
    /// 配置库里的种子邮件模板；空表示不生成种子邮件。
    pub(super) mail_seed: Vec<MailTemplate>,
    pub(super) recal_rune: Arc<dtnext_rules::RecalRuneTables>,
    pub(super) training_ground: Arc<dtnext_rules::TrainingGroundTables>,
    /// 内容包缺失时保留原有的空表和常量默认值。
    pub(super) manufact_formulas: HashMap<String, ManufactFormula>,
    pub(super) manufact_input_capacity: Option<i64>,
    pub(super) workshop_formulas: HashMap<String, WorkshopFormula>,
    pub(super) workshop_bonus: HashMap<String, Vec<String>>,
    pub(super) item_catalog: dtnext_rules::ItemCatalog,
    pub(super) char_names: dtnext_rules::CharNameIndex,
    pub(super) building_constants: Option<BuildingConstants>,
    pub(super) trading: Option<TradingConstants>,
    pub(super) clue: Option<ClueConstants>,
    pub(super) furniture: Arc<FurnitureIndex>,
    pub(super) max_favor: Option<i64>,
}

impl ShardResources {
    pub(super) fn max_favor(&self) -> crate::ShardResult<i64> {
        self.max_favor
            .ok_or_else(|| crate::ShardError::unavailable("内容包缺少信赖上限"))
    }

    pub(super) fn building_tick(
        &self,
    ) -> dtnext_rules::building_timeline::BuildingTickResources<'_> {
        dtnext_rules::building_timeline::BuildingTickResources {
            formulas: &self.manufact_formulas,
            constants: self.building_constants.as_ref(),
            trading: self.trading.as_ref(),
            clue: self.clue.as_ref(),
            package: self.package.as_deref(),
        }
    }

    pub(super) fn trading(&self) -> crate::ShardResult<&TradingConstants> {
        self.trading
            .as_ref()
            .ok_or_else(|| crate::ShardError::unavailable("内容包缺少贸易站规则"))
    }

    pub(super) fn begin_save_replace<'a>(
        &'a self,
        uid: &'a str,
    ) -> Result<Option<super::arkhub::SaveReplacement<'a>>, &'static str> {
        self.check_room_commit_before_save_replace(uid)?;
        self.arkhub_exchanges
            .as_ref()
            .map(|journal| journal.begin_save_replace(uid))
            .transpose()
    }

    pub(super) fn load(options: &ShardOptions, shards: usize) -> anyhow::Result<Self> {
        anyhow::ensure!(
            options.custom_gameplay_inputs
                || (options.content_configs.is_empty()
                    && options.autochess_hidden_boss.is_none()
                    && options.autochess_season_path.is_none()
                    && options.autochess_regulation_path.is_none()
                    && options.custom_rune_catalog_path.is_none()
                    && options.rune_archive_day.is_none()),
            "original-package mode cannot load external gameplay inputs"
        );
        if let Some(package) = options.package.as_deref() {
            if let Some(catalogs) = &options.rule_catalogs {
                catalogs.bind(package)?;
            } else if package.rule_input::<Drops>().is_none()
                || package.rule_input::<Rlv2>().is_none()
            {
                RuleCatalogs::load()?.bind(package)?;
            }
        }
        let config_store = options.config.as_deref();
        let content = &options.content_configs;
        let load_blobs = |prefix: &str| -> ConfigBlobs {
            content
                .iter()
                .filter_map(|(key, bytes)| {
                    Some((key.strip_prefix(prefix)?.to_owned(), bytes.clone()))
                })
                .collect()
        };
        let config_row = |key: &str| -> anyhow::Result<Option<Vec<u8>>> {
            match config_store {
                Some(store) => store
                    .config_get(key)
                    .with_context(|| format!("读取配置 {key}")),
                None => Ok(None),
            }
        };
        let switch_releases = if options.custom_gameplay_inputs {
            config_row(SWITCH_RELEASES_KEY)?
                .as_deref()
                .map(parse_switch_releases)
                .transpose()
                .context("解析自定义签到奖励配置")?
                .unwrap_or_default()
        } else {
            Default::default()
        };
        let system_marquee = config_row(MARQUEE)?
            .as_deref()
            .map(dtnext_json::from_slice)
            .transpose()
            .context("解析 system/marquee.json")?;
        // Locally supplied gameplay files are never evidence of a matching original shop.
        let shop_release_match = (options.custom_gameplay_inputs
            && content.keys().any(|key| key.starts_with("shop/"))
            && options
                .package
                .as_deref()
                .is_some_and(|pkg| pkg.release.is_some()))
        .then_some(false);
        let voucher = if !options.custom_gameplay_inputs && options.package.is_some() {
            Some(dtnext_rules::VoucherTable::native_shop_choices(
                include_bytes!("../../../data/depot/voucher.json"),
            ))
        } else {
            content
                .get(VOUCHER)
                .map(Vec::as_slice)
                .map(dtnext_rules::VoucherTable::from_json)
        }
        .transpose()
        .context("解析凭证表")?
        .map(Arc::new);
        let shop_source = load_blobs("shop/");
        let mut shop = dtnext_rules::ShopTables::from_source(&shop_source)?;
        if let Some(package) = options.package.as_deref() {
            if options.custom_gameplay_inputs {
                shop.bind_skin_windows(package)?;
            } else {
                shop.load_restored_local_shelves(package)?;
            }
        }
        let shop_release_match = if shop.original_catalog()
            && options
                .package
                .as_ref()
                .is_some_and(|pkg| pkg.release.is_some())
        {
            Some(true)
        } else {
            shop_release_match
        };
        let shop = Arc::new(shop);
        let template_shop = Arc::new(match options.package.as_deref() {
            Some(pkg) if !options.custom_gameplay_inputs => {
                dtnext_rules::TemplateShopTables::original(pkg)?
            }
            pkg => dtnext_rules::TemplateShopTables::from_source(
                &shop_source,
                pkg.filter(|_| shop_release_match != Some(false)),
            )?,
        });
        let pay = dtnext_rules::PayTables::from_source(&shop_source)?.map(Arc::new);
        tracing::info!(
            loaded = shop.loaded_lists(),
            shops = template_shop.shop_count(),
            products = pay.as_ref().map(|t| t.product_count()),
            "shop tables loaded"
        );
        let v1_source = load_blobs("crisis/");
        let v2_source = load_blobs("crisisV2/");
        let crisis = if !v1_source.is_empty() || !v2_source.is_empty() {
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
                "crisis static tables loaded"
            );
            Some(Arc::new(tables))
        } else {
            None
        };
        let rune_archive = options
            .custom_rune_catalog_path
            .as_ref()
            .map(|path| -> anyhow::Result<_> {
                let bytes = std::fs::read(path)
                    .with_context(|| format!("读取自定义初代合约目录 {}", path.display()))?;
                Ok(Arc::new(dtnext_rules::rune::Tables::from_custom(
                    &bytes,
                    options.rune_archive_day,
                )?))
            })
            .transpose()?;
        let gacha = match options.package.as_deref() {
            Some(package) => {
                let detail = content
                    .get(GACHA_DETAIL)
                    .map(Vec::as_slice)
                    .map(dtnext_json::from_slice)
                    .transpose()
                    .context("解析寻访详情表")?;
                let tables = match detail.as_ref() {
                    Some(detail) => Arc::new(dtnext_rules::GachaTables::load_with_detail(
                        package,
                        Some(detail),
                    )?),
                    None => dtnext_rules::GachaTables::native(package)?,
                };
                tracing::info!(
                    pools = tables.pool_count(),
                    details = tables.detail_count(),
                    "gacha static tables loaded"
                );
                Some(tables)
            }
            _ => None,
        };
        let recal_rune = Arc::new(
            options
                .package
                .as_deref()
                .map(dtnext_rules::RecalRuneTables::load)
                .transpose()?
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
                .transpose()?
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
        let mail_seed = config_row(MAIL)?
            .as_deref()
            .map(dtnext_rules::mail::load_seed_bytes)
            .transpose()
            .context("解析种子邮件模板")?
            .unwrap_or_default();
        let package = options.package.clone();
        let act54side = package
            .as_deref()
            .and_then(dtnext_rules::act54side::compile);
        let sandbox_v2 = package
            .as_deref()
            .map(dtnext_rules::sandbox_v2::Content::load)
            .transpose()
            .context("加载沙洲遗闻内容")?
            .flatten();
        let sandbox_v3 = package
            .as_deref()
            .map(dtnext_rules::sandbox_v3::Content::load)
            .transpose()
            .context("加载重启锚点内容")?
            .flatten();
        let autochess_gate = options
            .autochess_hidden_boss
            .clone()
            .map(serde_json::from_value)
            .transpose()
            .context("parse autochess_hidden_boss")?;
        let autochess = package
            .as_deref()
            .and_then(dtnext_rules::autochess::AutoChessData::load)
            .map(|mut data| {
                if let Some(gate) = autochess_gate.clone().filter(|_| !data.is_legacy()) {
                    data.hidden_boss_gate = gate;
                }
                data
            })
            .map(Arc::new);
        let (packed_season, autochess) =
            if autochess.as_deref().is_some_and(|data| data.is_legacy()) {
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
                package,
                format!("{:x}", hash.finalize()),
                &bytes,
            )
            .with_context(|| format!("解析规程 V3_1 活动表 {}", path.display()))?;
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
            )
            .with_context(|| format!("解析历史卫戍协议活动表 {}", path.display()))?;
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
            .and_then(dtnext_rules::manufact_input_capacity);
        let building_constants = package
            .as_deref()
            .and_then(dtnext_rules::load_building_constants);
        let trading = package
            .as_deref()
            .and_then(dtnext_rules::load_trading_constants);
        let clue = package.as_deref().and_then(|package| {
            match dtnext_rules::load_clue_constants(package) {
                Ok(constants) => Some(constants),
                Err(error) => {
                    tracing::warn!(%error, content_hash = %package.content_hash, "线索功能不可用");
                    None
                }
            }
        });
        let furniture = Arc::new(
            package
                .as_deref()
                .map(dtnext_rules::load_furniture_index)
                .transpose()?
                .unwrap_or_default(),
        );
        let max_favor = package.as_deref().and_then(dtnext_rules::load_max_favor);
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
        let arkhub_exchanges = if let Some(dir) = &options.log_dir {
            let enabled = package
                .as_deref()
                .and_then(dtnext_rules::arkhub::configuration)
                .is_some();
            super::arkhub::ExchangeJournal::open(&dir.join("arkhub-exchanges.redb"), enabled)?
                .map(Arc::new)
        } else {
            None
        };
        // 换包后即使没有卫戍协议目录，已有房间库仍可能留有待发布的玩家提交。
        let (autochess_rooms, autochess_rooms_unavailable) =
            if let Some(path) = options.log_dir.as_deref() {
                let create = autochess.is_some() || autochess_season.is_some();
                match super::autochess::rooms::RoomJournal::open(path, create) {
                    Ok(journal) => (journal.map(Arc::new), false),
                    Err(error) => {
                        tracing::warn!(%error, "AutoChess room journal unavailable");
                        (None, true)
                    }
                }
            } else {
                (None, false)
            };
        Ok(Self {
            act54side,
            checkin_totals: CheckinTotals::new(shards),
            team_quest_contents,
            team_quest_journal,
            switch_releases,
            package,
            arkhub_exchanges,
            autochess,
            autochess_season,
            autochess_rooms,
            autochess_rooms_unavailable,
            autochess_edits: tokio::sync::broadcast::channel(64).0,
            sandbox_v2,
            sandbox_v3,
            voucher,
            shop_release_match,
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

#[derive(Clone)]
pub(super) struct ShardSettings {
    pub(super) log_dir: Option<PathBuf>,
    pub(super) cache_mib: usize,
    pub(super) database: dtnext_config::ShardDatabase,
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
            cache_mib: options
                .cache_mib
                .unwrap_or(if options.max_hot_players_per_shard == 0 {
                    32
                } else {
                    8
                }),
            max_players: options.max_players_per_shard.max(1),
            max_hot_players: options.max_hot_players_per_shard,
            snapshot_interval_ms: options.snapshot_interval_ms,
            shop_free_cash: options.shop_free_cash,
            purchase_restrictions: options.purchase_restrictions,
            specialization_time_zero: options.specialization_time_zero,
        }
    }
}
