use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};
use super::*;

/// 启动时读入的主题及层号覆盖；新对局只保存当前主题的配置。
#[derive(Default, Deserialize)]
#[serde(transparent)]
pub struct MapConfig(BTreeMap<String, RunMapConfig>);

#[derive(Default, Deserialize, Serialize)]
#[serde(transparent)]
pub struct RunMapConfig(BTreeMap<i64, FloorConfig>);

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FloorConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) column_heights: Option<Vec<usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) forward_edge_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) vertical_edge_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    node_weight_multipliers: BTreeMap<NodeKind, u8>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[repr(i64)]
#[serde(rename_all = "snake_case")]
enum NodeKind {
    BattleNormal = BATTLE_NORMAL,
    BattleElite = BATTLE_ELITE,
    Shop = SHOP,
    Rest = REST,
    Incident = INCIDENT,
    Treasure = TREASURE,
    Entertainment = ENTERTAINMENT,
    Unknown = UNKNOWN,
    Wish = WISH,
    Sacrifice = SACRIFICE,
    Expedition = EXPEDITION,
    BattleShop = BATTLE_SHOP,
    Portal = PORTAL,
    Story = STORY,
    StoryHidden = STORY_HIDDEN,
    Alchemy = ALCHEMY,
    Duel = DUEL,
    SecretShop = SECRET_SHOP,
    Tunnel = TUNNEL,
    VisiblePath = VISIBLE_PATH,
    EmergencyAid = EMERGENCY_AID,
    RainView = RAIN_VIEW,
    Resident = RESIDENT,
    EmptyGlade = EMPTY_GLADE,
}

impl MapConfig {
    pub(in crate::rlv2) fn decode(
        row: &serde_json::Value, columns: &ColumnMaps, rogue_6: &rogue_6::LayoutRules,
    ) -> RuleResult<Self> {
        let config = Self::deserialize(row)
            .map_err(|err| RuleError::internal(format!("集成战略地图配置 JSON：{err}")))?;
        for (theme, run) in &config.0 {
            run.validate_with(theme, columns, rogue_6)?;
        }
        Ok(config)
    }

    pub fn for_theme(&self, theme: &str) -> Option<&RunMapConfig> {
        self.0.get(theme).filter(|run| !run.0.is_empty())
    }
}

impl RunMapConfig {
    pub fn from_snapshot(theme: &str, snapshot: &serde_json::Value) -> RuleResult<Self> {
        let config = Self::deserialize(snapshot)
            .map_err(|err| RuleError::internal(format!("集成战略地图配置快照：{err}")))?;
        config.validate(theme)?;
        Ok(config)
    }

    pub(crate) fn validate(&self, theme: &str) -> RuleResult {
        let catalog = crate::rlv2::catalog::loaded()?;
        self.validate_with(theme, &catalog.columns, &catalog.rogue_6_map)
    }

    fn validate_with(
        &self, theme: &str, columns: &ColumnMaps, rogue_6: &rogue_6::LayoutRules,
    ) -> RuleResult {
        let max = max_zone(theme)
            .ok_or_else(|| RuleError::internal(format!("地图配置包含未知集成战略主题：{theme}")))?;
        for (&zone, rules) in &self.0 {
            let invalid = |reason: &str| {
                RuleError::internal(format!("集成战略地图配置 {theme}/{zone}：{reason}"))
            };
            if !(1..=max).contains(&zone) {
                return Err(invalid("层号超出主题范围"));
            }
            let procedural = matches!(
                (theme, zone),
                ("rogue_1", 2..=5) | ("rogue_2" | "rogue_3", 2..=7)
            );
            if let Some(heights) = &rules.column_heights {
                if !procedural
                    || !(2..=6).contains(&heights.len())
                    || heights.iter().any(|height| !(1..=4).contains(height))
                {
                    return Err(invalid(
                        "column_heights 仅支持程序化列布局，需有 2..=6 列且每列 1..=4 节点",
                    ));
                }
            }
            if rules
                .forward_edge_percent
                .is_some_and(|p| p > 100 || theme == "rogue_6")
            {
                return Err(invalid("forward_edge_percent 仅支持列地图，须为 0..=100"));
            }
            if rules
                .vertical_edge_percent
                .is_some_and(|p| p > 100 || !(procedural || matches!(theme, "rogue_2" | "rogue_3")))
            {
                return Err(invalid(
                    "vertical_edge_percent 仅支持本身允许纵向边的层，须为 0..=100",
                ));
            }
            for (&kind, &weight) in &rules.node_weight_multipliers {
                if !(1..=100).contains(&weight) || !can_draw(columns, rogue_6, theme, zone, kind as i64) {
                    return Err(invalid(&format!(
                        "节点 {kind:?} 不在此层的随机池中，或其倍率不在 1..=100 内"
                    )));
                }
            }
        }
        Ok(())
    }

    pub(super) fn floor(&self, zone: i64) -> Option<&FloorConfig> {
        self.0.get(&zone).filter(|rules| !rules.is_empty())
    }
}

impl FloorConfig {
    fn is_empty(&self) -> bool {
        self.column_heights.is_none()
            && self.forward_edge_percent.is_none()
            && self.vertical_edge_percent.is_none()
            && self.node_weight_multipliers.is_empty()
    }

    pub(super) fn weight(&self, ty: i64) -> i64 {
        self.node_weight_multipliers
            .iter()
            .find_map(|(&kind, &weight)| (kind as i64 == ty).then_some(i64::from(weight)))
            .unwrap_or(1)
    }
}

fn can_draw(
    columns: &ColumnMaps, rogue_6: &rogue_6::LayoutRules, theme: &str, zone: i64, ty: i64,
) -> bool {
    match (theme, zone) {
        ("rogue_4", 2..) => rogue_4::permits_random_node(columns, zone, ty),
        ("rogue_6", _) => rogue_6_types(rogue_6, zone).iter().any(|&(kind, _, _)| {
            kind == ty || (zone == 1 && ty == SHOP && kind == BATTLE_SHOP)
        }),
        _ => columns.weights(theme, zone)
            .iter()
            .any(|&(kind, _)| kind == ty),
    }
}

pub(in crate::rlv2) mod listed {
    //! Server-side sample parameters. Used only by the explicit custom map generator;
    //! the selected package remains the sole source of stage membership and content.
    use dtnext_rules_core::prelude::{RuleOptionExt, RuleResult};
    use serde::Deserialize;
    use std::collections::BTreeMap;

    type Weights = Vec<(i64, i64)>;
    pub(in crate::rlv2) type Floor = (usize, usize, Vec<i64>);

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::rlv2) struct ColumnMaps {
        scope: String,
        pub base_weights: BTreeMap<String, [Weights; 2]>,
        #[serde(rename = "rogue_5.nodePools")]
        pub rogue_5_node_pools: BTreeMap<String, Weights>,
        pub shop_battles: ShopBattles,
        pub ending_routes: BTreeMap<String, BTreeMap<String, Vec<EndingRoute>>>,
        #[serde(rename = "rogue_4.hidden")]
        pub rogue_4_hidden: Vec<Vec<Vec<i64>>>,
        #[serde(rename = "rogue_3.portalHeights")]
        pub rogue_3_portal_heights: BTreeMap<String, Vec<usize>>,
        #[serde(rename = "rogue_1.floorColumns")]
        pub rogue_1_floor_columns: Vec<(usize, i64)>,
        pub draw_floors: BTreeMap<String, BTreeMap<String, Floor>>,
        #[serde(rename = "rogue_4.drawKinds")]
        pub rogue_4_draw_kinds: Vec<i64>,
        #[serde(rename = "rogue_4.layouts")]
        pub rogue_4_layouts: BTreeMap<String, Vec<Option<Vec<i64>>>>,
        #[serde(rename = "rogue_4.layoutAlias")]
        pub rogue_4_layout_alias: BTreeMap<String, String>,
        #[serde(rename = "rogue_4.drawHeight")]
        pub rogue_4_draw_height: usize,
        pub edge_percent: EdgePercent,
        #[serde(rename = "rogue_3.opening")]
        pub rogue_3_opening: Rogue3Opening,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::rlv2) struct EndingRoute {
        pub ending: String,
        pub when_unlinked: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::rlv2) struct ShopBattles {
        pub late_from_floor: i64,
        pub stages: BTreeMap<String, [String; 2]>,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::rlv2) struct EdgePercent {
        pub default_forward: u8,
        #[serde(rename = "rogue_2.vertical")]
        pub rogue_2_vertical: u8,
        #[serde(rename = "rogue_4.vertical")]
        pub rogue_4_vertical: u8,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    pub(in crate::rlv2) struct Rogue3Opening {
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
                    .all(|&k| self.rogue_5_node_pools.contains_key(k))
                && self
                    .base_weights
                    .values()
                    .flatten()
                    .chain(self.rogue_5_node_pools.values())
                    .all(|w| !w.is_empty() && w.iter().all(|&(k, n)| k > 0 && (1..=10000).contains(&n)))
                && [
                    self.edge_percent.default_forward,
                    self.edge_percent.rogue_2_vertical,
                    self.edge_percent.rogue_4_vertical,
                    self.rogue_3_opening.first_tall_percent,
                    self.rogue_3_opening.second_tall_percent,
                ]
                .iter()
                .all(|&p| p <= 100)
                && self.rogue_4_draw_height > 0
                && !self.rogue_4_draw_kinds.is_empty()
                && self.rogue_4_layouts.contains_key("other")
                && self
                    .rogue_4_layout_alias
                    .values()
                    .all(|k| self.rogue_4_layouts.contains_key(k))
                && self.rogue_4_layouts.values().all(|l| {
                    !l.is_empty() && l.iter().all(|c| c.as_ref().is_none_or(|v| !v.is_empty()))
                })
                && self
                    .rogue_4_hidden
                    .iter()
                    .all(|l| !l.is_empty() && l.iter().all(|v| !v.is_empty()))
                && self
                    .rogue_3_portal_heights
                    .values()
                    .all(|h| !h.is_empty() && h.iter().all(|n| (1..=50).contains(n)))
                && self
                    .rogue_1_floor_columns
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

        pub fn weights(&self, theme: &str, zone: i64) -> &[(i64, i64)] {
            self.base_weights.get(theme).map_or(&[], |group| group[usize::from(zone != 1)].as_slice())
        }

        pub fn draw_floor(&self, theme: &str, zone: i64) -> &Floor {
            let floors = &self.draw_floors[theme];
            floors.get(&zone.to_string()).unwrap_or(&floors["other"])
        }
    }

    pub(in crate::rlv2) fn decode_columns(row: &serde_json::Value) -> RuleResult<ColumnMaps> {
        ColumnMaps::deserialize(row).ok().filter(ColumnMaps::valid)
            .or_internal("集成战略自定义列地图配置无效")
    }

    pub(in crate::rlv2) fn try_rules() -> Option<&'static ColumnMaps> {
        Some(&crate::rlv2::catalog::loaded().ok()?.columns)
    }

    /// Private generation entry points have already validated this catalog along with
    /// the run's explicit custom layout opt-in. Readers outside generation use try_rules().
    pub(in crate::rlv2) fn rules() -> &'static ColumnMaps {
        try_rules().expect("validated explicit custom column map catalog")
    }

}
