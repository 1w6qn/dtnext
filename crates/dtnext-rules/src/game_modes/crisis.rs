use std::collections::{BTreeMap, BTreeSet};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::reward::merge_item;
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards;
use crate::ConfigBlobs;

mod v1;
pub use v1::*;

pub const CRISIS_V2_STATE_READY: i64 = 1;
pub const CRISIS_V2_STATE_CLAIMED: i64 = 2;

const PENDING_V1: &str = "v1";
const ONE_DAY_SECONDS: i64 = 86400;

mod v2;
pub use v2::*;
pub mod shop;

/// 切换目录时释放无法结算的凭证。V1 的私有凭证还会随登录会话及战斗有效期失效。
fn discard_obsolete_pending(state: &mut PlayerState, tables: &CrisisTables, now: i64) -> RuleResult {
    if ext_get(state, &["crisis", "v1Pending"])
        .is_some_and(|p| !v1::pending_current(state, tables, now, p))
    {
        ext_remove(state, &["crisis", "v1Pending"])?;
    }
    if ext_get(state, &["crisis", "v2Pending"])
        .is_some_and(|pending| !v2::pending_current(tables, now, &pending))
    {
        ext_remove(state, &["crisis", "v2Pending"])?;
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct CrisisTables {
    pub v1: Option<Value>,
    pub v2: Option<Value>,
    pub v1_season: String,
    pub v2_season: String,
    pub v2_schedule: v2::Schedule,
    v2_history: BTreeMap<String, v2::HistorySeason>,
    v1_rules: v1::Rules,
    v1_level_three_cost: Option<i64>,
    v2_professions: std::sync::Arc<v2::ProfessionMasks>,
}

impl CrisisTables {
    pub fn from_source(
        v1_src: &ConfigBlobs,
        v2_src: &ConfigBlobs,
        v1_season: &str,
        v2_season: &str,
    ) -> Self {
        let mut v1 = read_season(v1_src, v1_season);
        let v1_rules = match v1
            .as_mut()
            .map(|data| {
                if data["data"]["seasonInfo"].get(0).is_some() {
                    if let Some(bytes) = v1_src.get("training.json") {
                        let training = dtnext_json::from_slice(bytes)?;
                        v1::Rules::attach_training(data, &training)?;
                    }
                }
                v1::Rules::load(data)
            })
            .transpose()
        {
            Ok(rules) => rules.unwrap_or_default(),
            Err(error) => {
                tracing::error!(%error, season = v1_season, "invalid crisis V1 catalog");
                v1 = None;
                v1::Rules::default()
            }
        };
        let mut v2 = read_season(v2_src, v2_season);
        let v2_schedule = match v2.as_ref().map(v2::Schedule::load).transpose() {
            Ok(schedule) => schedule.unwrap_or_default(),
            Err(error) => {
                tracing::error!(%error, season = v2_season, "invalid crisis V2 schedule");
                v2 = None;
                v2::Schedule::default()
            }
        };
        let mut v2_history = BTreeMap::new();
        for file in ["cc1", "cc2", "cc3", "cc4", "cc5"] {
            if file != v2_season {
                if let Some(doc) = read_season(v2_src, file) {
                    v2_history.extend(doc.get("info").and_then(v2::load_history));
                }
            }
        }
        v2_history.extend(v2.as_ref().and_then(|doc| doc.get("info")).and_then(v2::load_history));
        Self {
            v1,
            v1_rules,
            v1_level_three_cost: None,
            v2_professions: Default::default(),
            v2,
            v2_schedule,
            v2_history,
            v1_season: v1_season.to_string(),
            v2_season: v2_season.to_string(),
        }
    }

    pub fn with_v2_start(mut self, start: Option<i64>) -> Self {
        if let Some(start) = start {
            if let Err(error) = self.v2_schedule.reschedule(start) {
                tracing::error!(%error, "invalid crisis V2 start time");
                self.v2 = None;
                self.v2_schedule = v2::Schedule::default();
            }
        }
        self
    }

    pub fn with_package(mut self, package: Option<&Package>) -> Self {
        self.v2_professions = package.map(v2::ProfessionMasks::load).unwrap_or_default();
        self.v1_level_three_cost = package
            .and_then(|package| package.root("crisis_table"))
            .and_then(|record| record.i64("UnlockCoinLv3"))
            .filter(|cost| (0..=i64::from(i32::MAX)).contains(cost));
        self
    }

    pub fn v1_data(&self) -> Option<&Value> {
        self.v1.as_ref()?.get("data")
    }

    pub fn v2_info(&self) -> Option<&Value> {
        self.v2.as_ref()?.get("info")
    }

    pub fn v1_season_id(&self) -> String {
        self.v1_data().map_or("", |data| data["seasonInfo"][0]["seasonId"].str_or_empty()).to_owned()
    }

    pub fn v2_season_id(&self) -> String {
        self.v2_info().map_or("", |info| info["seasonId"].str_or_empty()).to_owned()
    }
}

fn read_season(src: &ConfigBlobs, season: &str) -> Option<Value> {
    let bytes = src.get(&format!("{season}.json"))?;
    dtnext_json::from_slice(bytes).ok()
}

fn abandoned(report: &Value) -> bool {
    ["giveUp", "interrupt"]
        .iter()
        .any(|flag| report[*flag].as_bool() == Some(true) || report[*flag].as_i64() == Some(1))
}

fn json_i64(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn json_str<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn child<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|child| child.is_object())
}

fn ensure_obj_child<'a>(parent: &'a mut Value, key: &str) -> &'a mut Value {
    if !parent.is_object() {
        *parent = json!({});
    }
    let child = &mut parent[key];
    if !child.is_object() {
        *child = json!({});
    }
    child
}

fn empty_shop() -> Value {
    json!({ "coin": 0, "info": [], "progressInfo": {} })
}

fn read_crisis(state: &mut PlayerState, season_id: &str, collect_boxes: bool) -> Value {
    let mut map = Map::new();
    for key in ["current", "lst", "nst", "map", "shop", "box", "training"] {
        if let Some(value) = state.get(&["crisis", key]) {
            map.insert(key.into(), value);
        }
    }
    if let Some(seasons) = state.object_row(&["crisis", "season"]) {
        let selected = if !seasons.is_object() {
            seasons.to_value()
        } else if collect_boxes {
            // 补发物资按原存档顺序入箱，零余额的往期赛季无需展开。
            seasons.entries()
                .filter(|(id, row)| *id == season_id || row.get_i64_or_zero("tCoin") > 0)
                .map(|(id, row)| (id.to_owned(), row.to_value()))
                .collect()
        } else {
            let mut selected = Map::new();
            if let Some(value) = seasons.get_value(season_id) {
                selected.insert(season_id.to_owned(), value);
            }
            Value::Object(selected)
        };
        map.insert("season".into(), selected);
    }
    map.entry("current").or_insert_with(|| json!(""));
    map.entry("lst").or_insert_with(|| json!(0));
    map.entry("nst").or_insert_with(|| json!(0));
    map.entry("map").or_insert_with(|| json!({}));
    map.entry("shop").or_insert_with(empty_shop);
    map.entry("season").or_insert_with(|| json!({}));
    map.entry("box").or_insert_with(|| json!([]));
    map.entry("training")
        .or_insert_with(|| json!({ "nst": 0, "currentStage": [], "stage": {} }));
    Value::Object(map)
}

fn store_crisis(state: &mut PlayerState, root: &Value) -> RuleResult<bool> {
    let mut changed = false;
    for (key, value) in root.object_entries() {
        if key == "season" && value.is_object() && state.object_len(&["crisis", key]).is_some() {
            for (id, season) in value.object_entries() {
                changed |= super::progress::write(state, &["crisis", key, id], season)?;
            }
        } else {
            changed |= super::progress::write(state, &["crisis", key], value)?;
        }
    }
    Ok(changed)
}

fn ensure_v1_season<'a>(root: &'a mut Value, season_id: &str) -> &'a mut Value {
    let season = ensure_obj_child(ensure_obj_child(root, "season"), season_id);
    let map = season.as_object_mut().expect("season");
    map.entry("coin").or_insert_with(|| json!(0));
    map.entry("tCoin").or_insert_with(|| json!(0));
    map.entry("permanent").or_insert_with(|| json!({}));
    map.entry("temporary").or_insert_with(|| json!({}));
    map.entry("sInfo").or_insert_with(|| json!({}));
    let perm = ensure_obj_child(season, "permanent");
    let pm = perm.as_object_mut().expect("permanent");
    pm.entry("nst").or_insert_with(|| json!(-1));
    pm.entry("rune").or_insert_with(|| json!({}));
    pm.entry("point").or_insert_with(|| json!(-1));
    pm.entry("challenge").or_insert_with(|| json!({}));
    let challenge = ensure_obj_child(perm, "challenge");
    let cm = challenge.as_object_mut().expect("challenge");
    cm.entry("taskList").or_insert_with(|| json!({}));
    cm.entry("topPoint").or_insert_with(|| json!(-1));
    cm.entry("pointList").or_insert_with(|| json!({}));
    season
}

#[derive(Debug, Clone, Default)]
pub struct CrisisV1Info {
    pub ts: i64,
    pub data: Value,
    pub changed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CrisisBattleStart {
    pub total_risks: i64,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct CrisisV1Finish {
    pub score: i64,
    pub before: i64,
    pub after: i64,
    pub cleared: bool,
    pub ts: i64,
    pub completeness_before: i64,
    pub completeness_after: i64,
    pub unlocked: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CrisisEmptyOutcome {
    pub items: Vec<GrantedItem>,
    pub changed: bool,
}
