//! 商店列表排期的发布格式，供资源校验与服务端加载共用。

use std::collections::BTreeMap;

use anyhow::{ensure, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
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
    fn generator(self) -> ShopGenerator {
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
enum ShopGenerator {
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
struct ScheduleEntry {
    generator: ShopGenerator,
    list_window: ListWindowPolicy,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleFile {
    version: u32,
    stores: BTreeMap<ShopListKind, ScheduleEntry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "ScheduleFile")]
pub struct ShopSchedule {
    stores: BTreeMap<ShopListKind, ScheduleEntry>,
}

impl ShopSchedule {
    pub fn list_window(&self, kind: ShopListKind) -> Option<ListWindowPolicy> {
        self.stores.get(&kind).map(|entry| entry.list_window)
    }
}

impl TryFrom<ScheduleFile> for ShopSchedule {
    type Error = anyhow::Error;

    fn try_from(file: ScheduleFile) -> Result<Self> {
        ensure!(file.version == 1, "shop schedule version must be 1");
        ensure!(!file.stores.is_empty(), "shop schedule stores is empty");
        for (kind, entry) in &file.stores {
            ensure!(
                kind.generator() == entry.generator,
                "invalid shop generator for {kind:?}"
            );
        }
        Ok(Self { stores: file.stores })
    }
}
