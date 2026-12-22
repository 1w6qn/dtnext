//! 第五层真箱落点只写入 dnExt，不能随 current.module.weather 下发。

use crate::rlv2::content::RogueTables;
use crate::rlv2::push;
use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use serde::{Deserialize, Serialize};

const BATTLE_NORMAL: i64 = 1;
const BATTLE_ELITE: i64 = 2;
const STORY: i64 = 32_768;
const STORY_HIDDEN: i64 = 65_536;
const ROGUE_6_VEINS: &str = "rogue_6_weather_1";
const FERTILE_HOPE: &str = "rogue_6_weather_8";
const DIFFUSE_FOG: &str = "rogue_6_weather_9";
const BEAUTIFUL_NEW_LAND: &str = "rogue_6_weather_10";
const STOREROOM: &str = "rogue_6_weather_5";
const BETTERMENT: &str = "rogue_6_subweather_4";

pub(crate) const FATE_PRIVATE_PATH: &[&str] = &["rlv2", "run", "blackstreamFate"];
pub(crate) const SANDBOX_ALPHA: &str = "rogue_6_relic_final_1";
pub(crate) const SANDBOX_BETA: &str = "rogue_6_relic_final_2";

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct Weather {
    current_main: String,
    current_sub: String,
    eye: String,
    effect_area: BTreeMap<String, i32>,
    weather_step: i32,
}

#[derive(Clone, Copy, Default)]
pub(crate) enum PractopiaRoll<'a> {
    #[default]
    Natural,
    Guaranteed,
    ForcedType(&'a str),
}

fn practopia_chance(pkg: &Package, floor: i64, phase: i64) -> Option<f64> {
    if !pkg.allows_custom_rlv2_rules() { return None; }
    let phase = match phase {1 => "early", 2 => "middle",3 => "late",_ => return None};
    let floor = usize::try_from(floor).ok()?.checked_sub(1)?;
    crate::rlv2::catalog::table("rogue_6.localDifficultyWeatherByPhase")[phase].get(floor)?.as_f64()
}

/// 在常规层地图已选好关卡后调用。常见理念等权；美丽新大地单独走低权重。
pub(crate) fn generate_practopia(
    pkg: &Package,
    nodes: &Map<String, Value>,
    floor: i64,
    grade: i64,
    mut seed: u64,
    roll: PractopiaRoll<'_>,
) -> Option<Weather> {
    if !(1..=6).contains(&floor) {
        return None;
    }
    let forced = match roll {
        PractopiaRoll::Natural => {
            if crate::random::next_f64(&mut seed) * 100.0
                >= practopia_chance(pkg, floor, grade)?
            {
                return None;
            }
            None
        }
        PractopiaRoll::Guaranteed => None,
        PractopiaRoll::ForcedType(kind) => Some(kind),
    };
    let level = grade.max(1);
    let catalog = pkg.rogue_module("rogue_6")?
        .table("Weather")?;
    let rare = forced.is_none() && crate::random::next_f64(&mut seed) < 0.01;
    let main = weather_ids(catalog, "MainWeatherData", |row| {
        let kind = row.str("Type").unwrap_or_default();
        !kind.is_empty()
            && row.i64("Level") == Some(level)
            && !(floor == 1 && kind == ROGUE_6_VEINS)
            && forced.map_or_else(
                || !row.bool("IsPositive").unwrap_or(false) && (kind == BEAUTIFUL_NEW_LAND) == rare,
                |forced| kind == forced,
            )
    });
    let main = *pick(&main, &mut seed)?;

    // 希望的沃土不以紧急作战为中心，且不会因破坏中心而消除。
    let fertile = forced == Some(FERTILE_HOPE);
    let sub = if fertile || level >= 2 {
        let sub = weather_ids(catalog, "SubWeatherData", |row| {
            row.str("Id")
                .is_some_and(|id| (id == BETTERMENT) == fertile)
        });
        *pick(&sub, &mut seed)?
    } else {
        ""
    };
    // PRTS 的 x-1/x-3 范围图分别是半径 2/3 的菱形，与连通路径无关。
    let radius = if level == 3 { 3 } else { 2 };
    let positions: BTreeMap<_, _> = nodes
        .iter()
        .filter_map(|(id, node)| Some((id.as_str(), position(node)?)))
        .collect();
    let eye_kind = if fertile { BATTLE_NORMAL } else { BATTLE_ELITE };
    let sources: Vec<_> = positions
        .iter()
        .filter_map(|(&id, &(x, y))| {
            let node = &nodes[id];
            if node.field_i64("type") != Some(eye_kind)
                || node.field_bool("zone_end") == Some(true)
                || node.field_str("stage")
                    .is_none_or(str::is_empty)
            {
                return None;
            }
            let covered: Vec<_> = positions
                .iter()
                .filter_map(|(&id, &(nx, ny))| {
                    (x.abs_diff(nx).saturating_add(y.abs_diff(ny)) <= radius).then_some(id)
                })
                .collect();
            (covered.len() < positions.len()).then_some((id, covered))
        })
        .collect();
    let (eye, covered) = pick(&sources, &mut seed)?;
    Some(Weather {
        current_main: main.to_owned(),
        current_sub: sub.to_owned(),
        eye: (*eye).to_owned(),
        // 客户端地图按节点键判断覆盖；未取得非空官服样本，整数先按成员标记投影。
        effect_area: covered.iter().map(|id| ((*id).to_owned(), 1)).collect(),
        weather_step: 0,
    })
}

fn position(node: &Value) -> Option<(i64, i64)> {
    let position = node.get("pos")?;
    Some((position.get("x")?.as_i64()?, position.get("y")?.as_i64()?))
}

pub(super) fn weather_row<'a>(pkg: &'a Package, field: &str, id: &str) -> Option<Record<'a>> {
    crate::rlv2::difficulty_effects::module_row(pkg, "rogue_6", "Weather", field, id)
}

fn weather_ids<'a>(
    catalog: Record<'a>,
    field: &str,
    filter: impl Fn(Record<'a>) -> bool,
) -> Vec<&'a str> {
    let rows = some_or!(catalog.list(field), return Vec::new());
    let mut ids: Vec<_> = (0..rows.len())
        .filter_map(|index| {
            let row = rows.table(index)?.table("Value")?;
            let id = row.str("Id")?;
            (filter(row) && !id.is_empty()).then_some(id)
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn pick<'a, T>(rows: &'a [T], seed: &mut u64) -> Option<&'a T> {
    (!rows.is_empty()).then(|| {
        let index = (crate::random::next_f64(seed) * rows.len() as f64) as usize;
        &rows[index]
    })
}

#[derive(Debug, Default)]
pub(crate) struct PolicyImpact {
    gold_loss: i64,
    shield_loss: i64,
    hp_loss: i64,
    pub(crate) natural_scrap_value_gain: i64,
}

impl PolicyImpact {
    /// 只改 `current.player.property`；自然物估价由零件模块应用，不计入源石锭。
    pub(crate) fn apply_to_property(&self, property: &mut Value) {
        fn debit(property: &mut Value, path: &str, loss: i64, floor: i64) {
            if loss <= 0 {
                return;
            }
            if let Some(value) = property.pointer_mut(path) {
                if let Some(before) = value.as_i64().filter(|before| *before > floor) {
                    *value = json!(before.saturating_sub(loss).max(floor));
                }
            }
        }
        debit(property, "/gold", self.gold_loss, 0);
        debit(property, "/shield", self.shield_loss, 0);
        debit(property, "/hp/current", self.hp_loss, 1);
    }
}

impl Weather {
    pub(crate) fn covered_nodes(&self) -> impl Iterator<Item = &str> {
        self.effect_area.keys().map(String::as_str)
    }

    pub(crate) fn main_at(&self, node: &str) -> Option<&str> {
        (!self.current_main.is_empty() && self.effect_area.contains_key(node))
            .then_some(self.current_main.as_str())
    }

    pub(crate) fn archive_entries(&self) -> [(&'static str, &str); 2] {
        [("main", &self.current_main), ("sub", &self.current_sub)]
    }

    pub(crate) fn fertile_at(&self, node: &str) -> bool {
        self.main_is(FERTILE_HOPE) && self.effect_area.contains_key(node)
    }

    pub(crate) fn storeroom_at(&self, pkg: &Package, node: &str) -> Option<(usize, i64)> {
        let row = weather_row(pkg, "MainWeatherData", self.main_at(node)?)?;
        if row.nonempty_str("Type") != Some(STOREROOM) { return None; }
        let text = row.nonempty_str("FunctionDesc")?.replace('％', "%");
        let count = crate::rlv2::difficulty_effects::number_after(&text, "行商内商品栏位", "")?;
        let sale = crate::rlv2::difficulty_effects::number_after(&text, "零件售出价值", "%")?;
        Some((usize::try_from(count.checked_neg()?).ok()?, 100_i64.checked_add(sale)?.max(0)))
    }

    pub(crate) fn is_eye(&self, node: &str) -> bool {
        !self.current_main.is_empty()
            && !self.eye.is_empty()
            && self.eye == node
            && !self.main_is(FERTILE_HOPE)
    }

    fn main_is(&self, kind: &str) -> bool {
        self.current_main
            .rsplit_once('_')
            .is_some_and(|(family, _)| family == kind)
    }

    /// 只在自动揭开相邻节点时询问；不能遮住落点、节点自揭或羽瞰点揭示。
    pub(crate) fn blocks_natural_reveal(&self, node: &str) -> bool {
        self.main_is(DIFFUSE_FOG) && self.effect_area.contains_key(node)
    }

    /// `route` 是已验证并真正经过的节点，含落点，不含原地空步；只在常规层调用。
    pub(crate) fn advance_route<'a>(
        &mut self,
        pkg: &Package,
        route: impl IntoIterator<Item = &'a str>,
        ignores_negative_policy: bool,
    ) -> PolicyImpact {
        let mut impact = PolicyImpact::default();
        if self.current_main.is_empty() {
            return impact;
        }
        let policy = weather_row(pkg, "SubWeatherData", &self.current_sub)
            .and_then(|row| Some((row.nonempty_str("FunctionDesc")?, row.bool("IsPositive").unwrap_or_default())));
        for node in route {
            if !self.effect_area.contains_key(node) {
                continue;
            }
            self.weather_step = self.weather_step.saturating_add(1);
            if let Some((text, positive)) = policy {
                use crate::rlv2::difficulty_effects::number_after;
                if positive {
                    if let Some(delta) = number_after(text, "自然物估价", "").filter(|n| *n > 0) {
                        impact.natural_scrap_value_gain = impact.natural_scrap_value_gain.saturating_add(delta);
                    }
                } else if !ignores_negative_policy {
                    for (label, loss) in [
                        ("节点时源石锭", &mut impact.gold_loss),
                        ("节点时护盾", &mut impact.shield_loss),
                        ("节点时生命", &mut impact.hp_loss),
                    ] {
                        if let Some(delta) = number_after(text, label, "").filter(|n| *n < 0) {
                            *loss = loss.saturating_add(delta.saturating_neg());
                        }
                    }
                }
            }
        }
        impact
    }

    /// 仅在普通实托邦的理想源被实际摧毁时调用；离层重置不等于消除。
    /// 返回值供客户端提示、奖励和图鉴／勋章计数使用；重复调用不会再次成功。
    pub(crate) fn clear_on_source_destroyed(&mut self, node: &str) -> Option<WeatherClear> {
        if !self.is_eye(node) {
            return None;
        }
        let old = std::mem::take(self);
        Some(WeatherClear {
            main_id: old.current_main,
            sub_id: old.current_sub,
        })
    }
}

pub(crate) struct WeatherClear {
    pub(crate) main_id: String,
    pub(crate) sub_id: String,
}

impl WeatherClear {
    pub(crate) fn push_message(&self) -> Value {
        push::message("rlv2WeatherClear", json!({"mainId": self.main_id, "subId": self.sub_id}))
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub(crate) struct FifthFloorFate {
    box_node: String,
    witness_nodes: [String; 2],
}

/// 只在生成常规Ⅴ层、已有恰好三个命运所指时调用；续局读取 dnExt，不重抽。
/// 三点统一揭示，不把真点的场景或特殊类型投影到其中任何一点。
pub(crate) fn assign_fifth_floor_fate(
    nodes: &mut Map<String, Value>,
    selected_box: &str,
    island_story: Option<&str>,
) -> Option<FifthFloorFate> {
    let mut ids: Vec<_> = nodes
        .iter()
        .filter(|(id, node)| {
            Some(id.as_str()) != island_story && matches!(
                node.get("type").and_then(Value::as_i64),
                Some(STORY | STORY_HIDDEN)
            )
        })
        .map(|(id, _)| id.clone())
        .collect();
    if ids.len() != 3 {
        return None;
    }
    ids.sort_unstable();
    let box_node = ids.iter().find(|id| id.as_str() == selected_box)?.clone();
    for id in &ids {
        let node = &mut nodes[id];
        node["visibility"] = json!(0);
        node["type"] = json!(STORY);
    }
    let mut witnesses = ids.into_iter().filter(|id| *id != box_node);
    let witness_nodes = [witnesses.next()?, witnesses.next()?];
    Some(FifthFloorFate {
        box_node,
        witness_nodes,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FateScene {
    Curiosity,
    Box,
    TuningRitual,
    RedButton,
}

impl FateScene {
    /// 后两种必须由地图模板或剧情显式绑定，不能只根据层号或节点类型推断。
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Curiosity => "scene_ro6_end1_enter",
            Self::Box => "scene_ro6_end2_enter",
            Self::TuningRitual => "scene_ro6_end3_enter",
            Self::RedButton => "scene_ro6_end4_enter",
        }
    }
}

impl FifthFloorFate {
    pub(crate) fn scene(&self, node: &str) -> Option<FateScene> {
        if node == self.box_node {
            Some(FateScene::Box)
        } else if self.witness_nodes.iter().any(|id| id == node) {
            Some(FateScene::Curiosity)
        } else {
            None
        }
    }

    /// `paid_for_marker` 由已成功提交的场景选择决定；标记只揭示，不改变落点。
    pub(crate) fn marker(
        &self,
        both_sandboxes: bool,
        paid_for_marker: bool,
    ) -> Option<(&str, &'static str)> {
        (both_sandboxes || paid_for_marker).then_some((&self.box_node, "rogue_6_bubble_03"))
    }
}
