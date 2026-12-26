use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use anyhow::Context;
use dtnext_data::Package;
use dtnext_rules::activity_checkin::SwitchReleases;
use dtnext_rules::mail::MailTemplate;
use dtnext_rules::{
    BuildingConstants, ClueConstants, ConfigBlobs, FurnitureIndex, ManufactFormula,
    TradingConstants, WorkshopFormula,
};
use dtnext_store::ConfigStore;

use super::ShardOptions;
use crate::activities::checkin::CheckinTotals;

mod activities;
mod autochess;
mod building;
mod commerce;
mod config_import;
pub use config_import::{import_startup_configs, load_standalone_content_configs};

const LOG_TARGET: &str = module_path!();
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

fn prepare_inputs(options: &ShardOptions) -> anyhow::Result<()> {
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
    let Some(package) = options.package.as_deref() else {
        return Ok(());
    };
    if let Some(catalogs) = &options.rule_catalogs {
        catalogs.bind(package)?;
    } else if package.rule_input::<Drops>().is_none() || package.rule_input::<Rlv2>().is_none() {
        RuleCatalogs::load()?.bind(package)?;
    }
    Ok(())
}

fn config_section(content: &ConfigBlobs, prefix: &str) -> ConfigBlobs {
    content
        .iter()
        .filter_map(|(key, bytes)| Some((key.strip_prefix(prefix)?.to_owned(), bytes.clone())))
        .collect()
}

fn config_row(store: Option<&ConfigStore>, key: &str) -> anyhow::Result<Option<Vec<u8>>> {
    match store {
        Some(store) => store
            .config_get(key)
            .with_context(|| format!("读取配置 {key}")),
        None => Ok(None),
    }
}

fn load_switch_releases(options: &ShardOptions) -> anyhow::Result<SwitchReleases> {
    if !options.custom_gameplay_inputs {
        return Ok(SwitchReleases::default());
    }
    Ok(config_row(options.config.as_deref(), SWITCH_RELEASES_KEY)?
        .as_deref()
        .map(parse_switch_releases)
        .transpose()
        .context("解析自定义签到奖励配置")?
        .unwrap_or_default())
}

fn load_marquee(
    store: Option<&ConfigStore>,
) -> anyhow::Result<Option<dtnext_rules::push_refresh::Marquee>> {
    config_row(store, MARQUEE)?
        .as_deref()
        .map(dtnext_json::from_slice)
        .transpose()
        .context("解析 system/marquee.json")
}

fn load_mail_seed(store: Option<&ConfigStore>) -> anyhow::Result<Vec<MailTemplate>> {
    Ok(config_row(store, MAIL)?
        .as_deref()
        .map(dtnext_rules::mail::load_seed_bytes)
        .transpose()
        .context("解析种子邮件模板")?
        .unwrap_or_default())
}

fn open_arkhub_exchanges(
    options: &ShardOptions,
) -> anyhow::Result<Option<Arc<super::arkhub::ExchangeJournal>>> {
    let Some(dir) = &options.log_dir else {
        return Ok(None);
    };
    let enabled = options
        .package
        .as_deref()
        .and_then(dtnext_rules::arkhub::configuration)
        .is_some();
    Ok(
        super::arkhub::ExchangeJournal::open(&dir.join("arkhub-exchanges.redb"), enabled)?
            .map(Arc::new),
    )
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
        prepare_inputs(options)?;
        let config = options.config.as_deref();
        let package = options.package.as_deref();
        let switch_releases = load_switch_releases(options)?;
        let system_marquee = load_marquee(config)?;
        let shops = commerce::shops(options)?;
        let crisis = activities::crisis(options);
        let rune_archive = activities::rune_archive(options)?;
        let gacha = commerce::gacha(options)?;
        let recal_rune = activities::recal_rune(package)?;
        let training_ground = activities::training_ground(package)?;
        let mail_seed = load_mail_seed(config)?;

        let act54side = package.and_then(dtnext_rules::act54side::compile);
        let sandbox_v2 = package
            .map(dtnext_rules::sandbox_v2::Content::load)
            .transpose()
            .context("加载沙洲遗闻内容")?
            .flatten();
        let sandbox_v3 = package
            .map(dtnext_rules::sandbox_v3::Content::load)
            .transpose()
            .context("加载重启锚点内容")?
            .flatten();
        let autochess = autochess::Catalogs::load(options)?;
        let building = building::BuildingTables::load(package)?;

        let log_dir = options.log_dir.as_deref();
        let team_quest_contents = activities::team_quests(package);
        let team_quest_journal = (!team_quest_contents.is_empty())
            .then(|| super::team_quest::Journal::open(log_dir))
            .transpose()?;
        let arkhub_exchanges = open_arkhub_exchanges(options)?;
        let (autochess_rooms, autochess_rooms_unavailable) = autochess.open_rooms(log_dir);

        Ok(Self {
            act54side,
            checkin_totals: CheckinTotals::new(shards),
            team_quest_contents,
            team_quest_journal,
            switch_releases,
            package: options.package.clone(),
            arkhub_exchanges,
            autochess: autochess.regulation,
            autochess_season: autochess.season,
            autochess_rooms,
            autochess_rooms_unavailable,
            autochess_edits: tokio::sync::broadcast::channel(64).0,
            sandbox_v2,
            sandbox_v3,
            voucher: shops.voucher,
            shop_release_match: shops.release_match,
            shop: shops.shop,
            template_shop: shops.template_shop,
            crisis,
            server_notice: super::server_notice::load(config)?,
            system_marquee,
            rune_archive,
            gacha,
            pay: shops.pay,
            mail_seed,
            recal_rune,
            training_ground,
            manufact_formulas: building.manufact_formulas,
            manufact_input_capacity: building.manufact_input_capacity,
            workshop_formulas: building.workshop_formulas,
            workshop_bonus: building.workshop_bonus,
            item_catalog: building.item_catalog,
            char_names: building.char_names,
            building_constants: building.building_constants,
            trading: building.trading,
            clue: building.clue,
            furniture: building.furniture,
            max_favor: building.max_favor,
        })
    }
}

#[derive(Clone)]
pub(super) struct ShardSettings {
    pub(super) memory_only: bool,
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
            memory_only: options.log_dir.is_none(),
            max_players: options.max_players_per_shard.max(1),
            max_hot_players: options.max_hot_players_per_shard,
            snapshot_interval_ms: options.snapshot_interval_ms,
            shop_free_cash: options.shop_free_cash,
            purchase_restrictions: options.purchase_restrictions,
            specialization_time_zero: options.specialization_time_zero,
        }
    }
}
