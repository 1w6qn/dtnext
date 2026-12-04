//! 商店列表排期的发布格式，供资源校验与服务端加载共用。

use std::collections::{BTreeMap, HashMap};

use anyhow::{bail, ensure, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShopListKind {
    Low,
    High,
    Classic,
    Extra,
    Lmtgs,
    Epgs,
    Rep,
    Skin,
    Cash,
    Gp,
    Furni,
    Social,
    VoucherSkin,
}

impl ShopListKind {
    pub fn from_wire(name: &str) -> Option<Self> {
        Some(match name {
            "low" => Self::Low,
            "high" => Self::High,
            "classic" => Self::Classic,
            "extra" => Self::Extra,
            "lmtgs" => Self::Lmtgs,
            "epgs" => Self::Epgs,
            "rep" => Self::Rep,
            "skin" => Self::Skin,
            "cash" => Self::Cash,
            "gp" => Self::Gp,
            "furni" => Self::Furni,
            "social" => Self::Social,
            "voucher-skin" => Self::VoucherSkin,
            _ => return None,
        })
    }

    pub fn generator(self) -> ShopGenerator {
        match self {
            Self::Lmtgs => ShopGenerator::LimitedPool,
            Self::Gp => ShopGenerator::ScheduledPackages,
            Self::Social => ShopGenerator::DailyCreditRows,
            Self::VoucherSkin => ShopGenerator::VoucherSkins,
            _ => ShopGenerator::Snapshot,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShopGenerator {
    Snapshot,
    DailyCreditRows,
    LimitedPool,
    ScheduledPackages,
    VoucherSkins,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListWindowPolicy {
    PassThrough,
    ShopEnd,
    ActiveGoodList,
    ActiveGoodsAndGroups,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleEntry {
    pub generator: ShopGenerator,
    pub list_window: ListWindowPolicy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleFile {
    version: u32,
    stores: BTreeMap<String, ScheduleEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "ScheduleFile")]
pub struct ShopSchedule {
    stores: HashMap<ShopListKind, ScheduleEntry>,
}

impl ShopSchedule {
    pub fn get(&self, kind: ShopListKind) -> Option<&ScheduleEntry> {
        self.stores.get(&kind)
    }
}

impl TryFrom<ScheduleFile> for ShopSchedule {
    type Error = anyhow::Error;

    fn try_from(file: ScheduleFile) -> Result<Self> {
        ensure!(file.version == 1, "shop schedule version must be 1");
        ensure!(!file.stores.is_empty(), "shop schedule stores is empty");
        let mut stores = HashMap::with_capacity(file.stores.len());
        for (name, entry) in file.stores {
            let Some(kind) = ShopListKind::from_wire(&name) else {
                bail!("unknown shop schedule store: {name}");
            };
            ensure!(
                kind.generator() == entry.generator,
                "invalid shop generator for {name}"
            );
            stores.insert(kind, entry);
        }
        Ok(Self { stores })
    }
}
