pub(crate) mod listed;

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
    pub(crate) fn decode(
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
    pub fn from_snapshot(pkg: &Package, theme: &str, snapshot: &serde_json::Value) -> RuleResult<Self> {
        let config = Self::deserialize(snapshot)
            .map_err(|err| RuleError::internal(format!("集成战略地图配置快照：{err}")))?;
        config.validate(pkg, theme)?;
        Ok(config)
    }

    pub(crate) fn validate(&self, pkg: &Package, theme: &str) -> RuleResult {
        let catalog = crate::catalog::loaded(pkg)?;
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
