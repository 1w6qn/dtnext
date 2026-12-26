use std::collections::BTreeMap;
use std::sync::Arc;

use dtnext_rules_core::item::item_type_name;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};

use super::contracts::Contract;
use super::{CrisisTables, ShopVersion};
use crate::FurnitureIndex;

const V1_CLOSE: i64 = 1_720_490_400;
const SHARED_FROM: i64 = 1_700_832_600;

pub(super) struct Catalog {
    v1: Vec<Good>,
    v2: Vec<Good>,
}

pub(super) struct Good {
    pub id: String,
    pub item: RewardBundle,
    pub price: i64,
    pub limit: i64,
    pub supply: i64,
    pub season: String,
    pub slot: i64,
    pub shelf: Shelf,
}

pub(super) enum Shelf {
    Seasonal {
        end: i64,
        rarity: String,
    },
    Permanent {
        shared: bool,
        contract: Option<Contract>,
    },
}

impl Good {
    pub(super) fn permanent(&self) -> bool {
        matches!(self.shelf, Shelf::Permanent { .. })
    }

    pub(super) fn shares_stock(&self, now: i64) -> bool {
        now >= SHARED_FROM && matches!(self.shelf, Shelf::Permanent { shared: true, .. })
    }
}

impl Catalog {
    pub(super) fn load(package: &Package) -> RuleResult<Arc<Self>> {
        package
            .cached_projection(|| Self::build(package).map(Arc::new))
            .as_ref()
            .clone()
    }

    fn build(package: &Package) -> RuleResult<Self> {
        let seasonal: Value = dtnext_json::from_slice(include_bytes!(
            "../../../../../../data/shop/crisis-season.json"
        ))
        .expect("embedded crisis store data");
        let recurring: Value =
            dtnext_json::from_slice(include_bytes!("../../../../../../data/shop/recurring.json"))
                .expect("embedded recurring store data");
        let furniture = crate::load_furniture_index(package)?;
        let permanent = &recurring["crisisPermanent"];
        Ok(Self {
            v1: ShopVersion::V1.goods(package, &furniture, &seasonal["v1"], &permanent["v1"])?,
            v2: ShopVersion::V2.goods(package, &furniture, &seasonal["v2"], &permanent["v2"])?,
        })
    }

    pub(super) fn active(
        &self,
        version: ShopVersion,
        tables: &CrisisTables,
        now: i64,
    ) -> impl Iterator<Item = &Good> {
        let goods = match version {
            ShopVersion::V1 if now >= V1_CLOSE => &[][..],
            ShopVersion::V1 => self.v1.as_slice(),
            ShopVersion::V2 => self.v2.as_slice(),
        };
        let rescheduled = (version == ShopVersion::V2 && tables.v2_schedule.shop_start() > 0)
            .then(|| tables.v2_season_id());
        let open = tables.v2_schedule.shop_open(now);
        goods.iter().filter(move |good| match &good.shelf {
            Shelf::Permanent { .. } => good.supply <= now,
            Shelf::Seasonal { .. } if rescheduled.as_ref() == Some(&good.season) => open,
            Shelf::Seasonal { end, .. } => good.supply <= now && now <= *end,
        })
    }
}

struct SeasonWindow {
    start: i64,
    end: i64,
}

impl ShopVersion {
    fn season_window(self, package: &Package, season: &str) -> Option<SeasonWindow> {
        let (table, dictionary) = match self {
            Self::V1 => ("crisis_table", "SeasonInfo"),
            Self::V2 => ("crisis_v2_table", "SeasonInfoDataMap"),
        };
        let row = package.record(table, dictionary, season)?;
        let mut start = row.i64("StartTs")?;
        let end = row.i64("EndTs")?;
        if start <= 0 || start >= end {
            return None;
        }
        if self == Self::V1
            && matches!(
                season,
                "rune_season_0_1" | "rune_season_1_1" | "rune_season_4_1"
            )
        {
            start += 4 * 3600;
        }
        Some(SeasonWindow { start, end })
    }

    fn goods(
        self,
        package: &Package,
        furniture: &FurnitureIndex,
        seasonal: &Value,
        permanent: &Value,
    ) -> RuleResult<Vec<Good>> {
        let mut goods = Vec::new();
        let mut windows = BTreeMap::new();
        for (season, items) in seasonal.object_entries() {
            let Some(window) = self.season_window(package, season) else {
                continue;
            };
            append_season(&mut goods, package, season, &window, items)?;
            windows.insert(season.as_str(), window);
        }
        // 常驻槽位接在全部赛季商品之后，筛选开放时间时不能重新编号。
        for (id, terms) in permanent.object_entries() {
            let slot = goods.len() as i64 + 1;
            if let Some(good) = permanent_good(package, furniture, &windows, id, terms, slot) {
                goods.push(good);
            }
        }
        Ok(goods)
    }
}

fn append_season(
    goods: &mut Vec<Good>,
    package: &Package,
    season: &str,
    window: &SeasonWindow,
    items: &Value,
) -> RuleResult {
    let mut occurrences = BTreeMap::new();
    for (index, terms) in items.array_items().enumerate() {
        let (Some(id), Some(quantity), Some(limit), Some(price)) = (
            terms[0].as_str(),
            terms[1].as_i64(),
            terms[2].as_i64(),
            terms[3].as_i64(),
        ) else {
            continue;
        };
        let Some(kind) = item_type_name(package, id) else {
            continue;
        };
        let rarity = package
            .record(ITEM_TABLE, ITEMS_CONTAINER, id)
            .and_then(|row| row.enum_name("Rarity", "enum__Torappu_RarityRank"))
            .or_internal("危机合约商店物品稀有度无效")?;
        let occurrence = occurrences.entry(id).or_insert(0);
        *occurrence += 1;
        goods.push(Good {
            id: format!("cc_{season}_{id}_{occurrence}"),
            item: RewardBundle::new(id, quantity, kind),
            price,
            limit,
            supply: window.start,
            season: season.to_owned(),
            slot: (index + 1) as i64,
            shelf: Shelf::Seasonal {
                end: window.end,
                rarity: rarity.to_owned(),
            },
        });
    }
    Ok(())
}

fn permanent_good(
    package: &Package,
    furniture: &FurnitureIndex,
    windows: &BTreeMap<&str, SeasonWindow>,
    id: &str,
    terms: &Value,
    slot: i64,
) -> Option<Good> {
    let start = terms[0].as_i64()?;
    let price = terms[1].as_i64()?;
    let limit = terms[2].as_i64()?;
    let kind = terms[3].as_str()?;
    let season = terms[4].str_or_empty();
    let shared = terms[5].as_bool().unwrap_or(false);
    let supply = match start {
        -2 => windows.get(season)?.end + 1,
        ..0 => windows.get(season)?.start,
        _ => start,
    };
    let contract = if kind == "CHAR" {
        Some(Contract::for_character(package, id)?)
    } else {
        let exists = match kind {
            "FURN" => furniture.contains(id),
            "CHAR_SKIN" => package.record("skin_table", "CharSkins", id).is_some(),
            _ => item_type_name(package, id).as_deref() == Some(kind),
        };
        if !exists {
            return None;
        }
        None
    };
    Some(Good {
        id: contract
            .as_ref()
            .map_or_else(|| format!("cc_permanent_{id}"), |c| c.progress_id.clone()),
        item: RewardBundle::new(id, 1, kind),
        price,
        limit,
        supply,
        season: season.to_owned(),
        slot,
        shelf: Shelf::Permanent { shared, contract },
    })
}
