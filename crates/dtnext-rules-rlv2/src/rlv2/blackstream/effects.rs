//! RL06 常规层的实托邦及命运节点。地图／战斗调用方负责选择时机、投影和提交。
//! `Weather` 是客户端 `current.module.weather`；第五层真箱落点只写入 dnExt。

use dtnext_rules_core::tables::RLV2_TABLE;
use crate::rlv2::push;
use std::collections::BTreeMap;

use dtnext_data::{Package, Record};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

const BATTLE_NORMAL: i64 = 1;
const BATTLE_ELITE: i64 = 2;
const STORY: i64 = 32_768;
const STORY_HIDDEN: i64 = 65_536;
const BLACKSTREAM_VEINS: &str = "rogue_6_weather_1";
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

/// 特例由调用方读取局内一次性效果，不接受客户端指定。
#[derive(Clone, Copy, Default)]
pub(crate) enum PractopiaRoll<'a> {
    #[default]
    Natural,
    Guaranteed,
    ForcedType(&'a str),
}

/// PRTS 快照 r450683 的第Ⅰ～Ⅵ层基准概率（百分比）。
pub(crate) fn practopia_chance(floor: i64, grade: i64) -> u8 {
    let chances = match grade {
        2..=5 => [0, 10, 15, 20, 20, 0],
        6..=11 => [10, 20, 30, 30, 30, 30],
        12.. => [10, 20, 40, 40, 40, 30],
        _ => [0; 6],
    };
    usize::try_from(floor)
        .ok()
        .and_then(|floor| floor.checked_sub(1))
        .and_then(|index| chances.get(index).copied())
        .unwrap_or(0)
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
                >= f64::from(practopia_chance(floor, grade))
            {
                return None;
            }
            None
        }
        PractopiaRoll::Guaranteed => None,
        PractopiaRoll::ForcedType(kind) => Some(kind),
    };
    let level = match grade {
        12.. => 3,
        6..=11 => 2,
        _ => 1,
    };
    let catalog = pkg
        .record(RLV2_TABLE, "Modules", "rogue_6")?
        .table("Weather")?;
    let rare = forced.is_none() && crate::random::next_f64(&mut seed) < 0.01;
    let main = weather_ids(catalog, "MainWeatherData", |row| {
        let kind = row.str("Type").unwrap_or_default();
        !kind.is_empty()
            && row.i64("Level") == Some(level)
            && !(floor == 1 && kind == BLACKSTREAM_VEINS)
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
            if node.get("type").and_then(Value::as_i64) != Some(eye_kind)
                || node.get("zone_end").and_then(Value::as_bool) == Some(true)
                || node
                    .get("stage")
                    .and_then(Value::as_str)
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

fn weather_ids<'a>(
    catalog: Record<'a>,
    field: &str,
    filter: impl Fn(Record<'a>) -> bool,
) -> Vec<&'a str> {
    let Some(rows) = catalog.list(field) else {
        return Vec::new();
    };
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

    pub(crate) fn storeroom_at(&self, node: &str) -> Option<(usize, i64)> {
        if !self.main_is(STOREROOM) {
            return None;
        }
        match self.main_at(node)?.rsplit_once('_')?.1 {
            "a" => Some((1, 90)),
            "b" => Some((2, 70)),
            "c" => Some((3, 50)),
            _ => None,
        }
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
        route: impl IntoIterator<Item = &'a str>,
        ignores_negative_policy: bool,
    ) -> PolicyImpact {
        let mut impact = PolicyImpact::default();
        if self.current_main.is_empty() {
            return impact;
        }
        for node in route {
            if !self.effect_area.contains_key(node) {
                continue;
            }
            self.weather_step = self.weather_step.saturating_add(1);
            match self.current_sub.as_str() {
                BETTERMENT => impact.natural_scrap_value_gain += 2,
                _ if ignores_negative_policy => {}
                "rogue_6_subweather_1" => impact.gold_loss += 2,
                "rogue_6_subweather_2" => impact.shield_loss += 1,
                "rogue_6_subweather_3" => impact.hp_loss += 1,
                _ => {}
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
