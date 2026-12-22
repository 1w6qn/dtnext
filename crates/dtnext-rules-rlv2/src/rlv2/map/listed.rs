//! Server-side sample parameters. Used only by the explicit custom map generator;
//! the selected package remains the sole source of stage membership and content.
use dtnext_rules_core::prelude::{RuleError, RuleResult};
use serde::Deserialize;
use std::{collections::BTreeMap, sync::LazyLock};

type Weights = Vec<(i64, i64)>;
pub(super) type Floor = (usize, usize, Vec<i64>);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ColumnMaps {
    scope: String,
    pub base_weights: BTreeMap<String, [Weights; 2]>,
    pub jiyuan_node_pools: BTreeMap<String, Weights>,
    pub shop_battles: ShopBattles,
    pub ending_routes: BTreeMap<String, BTreeMap<String, Vec<EndingRoute>>>,
    pub sarkaz_hidden: Vec<Vec<Vec<i64>>>,
    pub sami_portal_heights: BTreeMap<String, Vec<usize>>,
    pub castle_floor_columns: Vec<(usize, i64)>,
    pub draw_floors: BTreeMap<String, BTreeMap<String, Floor>>,
    pub sarkaz_draw_kinds: Vec<i64>,
    pub sarkaz_layouts: BTreeMap<String, Vec<Option<Vec<i64>>>>,
    pub sarkaz_layout_alias: BTreeMap<String, String>,
    pub sarkaz_draw_height: usize,
    pub edge_percent: EdgePercent,
    pub sami_opening: SamiOpening,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct EndingRoute {
    pub ending: String,
    pub when_unlinked: Option<String>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct ShopBattles {
    pub late_from_floor: i64,
    pub stages: BTreeMap<String, [String; 2]>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct EdgePercent {
    pub default_forward: u8,
    pub caerula_vertical: u8,
    pub sarkaz_vertical: u8,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct SamiOpening {
    pub first_tall_percent: u8,
    pub second_tall_percent: u8,
}

impl ColumnMaps {
    fn valid(&self) -> bool {
        self.scope == "explicit-custom-layouts"
            && !self.ending_routes.is_empty()
            && self.ending_routes.values().all(|m| {
                !m.is_empty()
                    && m.values().all(|v| {
                        !v.is_empty()
                            && v.iter().all(|b| {
                                !b.ending.is_empty()
                                    && b.when_unlinked.as_ref().is_none_or(|s| !s.is_empty())
                            })
                    })
            })
            && self.shop_battles.late_from_floor > 0
            && self
                .shop_battles
                .stages
                .values()
                .all(|p| p[0] != p[1] && p.iter().all(|s| !s.is_empty()))
            && ["rogue_1", "rogue_2", "rogue_3"]
                .iter()
                .all(|&k| self.base_weights.contains_key(k))
            && ["ENTRANCE", "INTERIOR", "SIDE_EVENT", "BATTLE", "NON_BATTLE"]
                .iter()
                .all(|&k| self.jiyuan_node_pools.contains_key(k))
            && self
                .base_weights
                .values()
                .flatten()
                .chain(self.jiyuan_node_pools.values())
                .all(|w| !w.is_empty() && w.iter().all(|&(k, n)| k > 0 && (1..=10000).contains(&n)))
            && [
                self.edge_percent.default_forward,
                self.edge_percent.caerula_vertical,
                self.edge_percent.sarkaz_vertical,
                self.sami_opening.first_tall_percent,
                self.sami_opening.second_tall_percent,
            ]
            .iter()
            .all(|&p| p <= 100)
            && self.sarkaz_draw_height > 0
            && !self.sarkaz_draw_kinds.is_empty()
            && self.sarkaz_layouts.contains_key("other")
            && self
                .sarkaz_layout_alias
                .values()
                .all(|k| self.sarkaz_layouts.contains_key(k))
            && self.sarkaz_layouts.values().all(|l| {
                !l.is_empty() && l.iter().all(|c| c.as_ref().is_none_or(|v| !v.is_empty()))
            })
            && self
                .sarkaz_hidden
                .iter()
                .all(|l| !l.is_empty() && l.iter().all(|v| !v.is_empty()))
            && self
                .sami_portal_heights
                .values()
                .all(|h| !h.is_empty() && h.iter().all(|n| (1..=50).contains(n)))
            && self
                .castle_floor_columns
                .iter()
                .all(|&(c, k)| (2..=50).contains(&c) && k > 0)
            && ["rogue_2", "rogue_3"].iter().all(|&t| {
                self.draw_floors
                    .get(t)
                    .is_some_and(|g| g.contains_key("other"))
            })
            && self
                .draw_floors
                .values()
                .flat_map(|g| g.values())
                .all(|(c, b, t)| (2..=50).contains(c) && (1..=50).contains(b) && !t.is_empty())
    }

    pub fn draw_floor(&self, theme: &str, zone: i64) -> &Floor {
        let floors = &self.draw_floors[theme];
        floors.get(&zone.to_string()).unwrap_or(&floors["other"])
    }
}

pub(super) fn try_rules() -> Option<&'static ColumnMaps> {
    static RULES: LazyLock<Option<ColumnMaps>> = LazyLock::new(|| {
        ColumnMaps::deserialize(crate::rlv2::catalog::table("columnMaps"))
            .ok()
            .filter(ColumnMaps::valid)
    });
    RULES.as_ref()
}

/// Private generation entry points have already validated this catalog along with
/// the run's explicit custom layout opt-in. Readers outside generation use try_rules().
pub(super) fn rules() -> &'static ColumnMaps {
    try_rules().expect("validated explicit custom column map catalog")
}

pub(super) fn validate() -> RuleResult {
    RuleError::internal_if(try_rules().is_none(), "集成战略自定义列地图配置无效")
}
