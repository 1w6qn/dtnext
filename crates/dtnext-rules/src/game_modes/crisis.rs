//! 危机合约的两个协议代际。场景目录在启动期加载，战斗凭证留在 dnExt。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::blob_source::{BlobSource, DirSource};
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::{grant_rewards, merge_item, RewardBundle};
use crate::GrantedItem;
use crate::RuleError;

mod v1;
pub use v1::*;

/// 外置静态数据目录（相对工作目录）。
pub const CRISIS_V1_DIR: &str = "data/crisis";
pub const CRISIS_V2_DIR: &str = "data/crisisV2";
/// 缺省赛季文件名（参考实现 config.activities.crisisV1/crisisV2 缺省 cc1）。
pub const DEFAULT_SEASON_FILE: &str = "cc1";

/// V2 节点/指标集状态：已达成待领取 / 已领取（CS NodeState.ACTIVED=1、CLAIMED=2）。
pub const CRISIS_V2_STATE_READY: i64 = 1;
pub const CRISIS_V2_STATE_CLAIMED: i64 = 2;

const PENDING_V1: &str = "v1";
const ONE_DAY_SECONDS: i64 = 86400;

mod v2;
pub use v2::*;
pub mod shop;

/// 切换目录时释放无法结算的凭证。V1 的私有凭证还会随登录会话及战斗有效期失效。
fn discard_obsolete_pending(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
) -> Result<(), RuleError> {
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

/// 危机合约只读静态表（启动期加载一次，跨分片共享）。
#[derive(Debug, Clone, Default)]
pub struct CrisisTables {
    /// data/crisis/<season>.json 的整份文档（{ts,data,playerDataDelta}）。
    pub v1: Option<Value>,
    /// data/crisisV2/<season>.json 的整份文档（{info,ts,playerDataDelta}）。
    pub v2: Option<Value>,
    pub v1_season: String,
    pub v2_season: String,
    pub v2_schedule: v2::Schedule,
    v2_history: BTreeMap<String, v2::HistorySeason>,
    v1_rules: v1::Rules,
    v1_level_three_cost: Option<i64>,
    v2_professions: std::sync::Arc<v2::ProfessionMasks>,
    /// PRTS fixed-revision historical catalog; values are not official goodIds.
    pub shop: shop::Catalog,
}

impl CrisisTables {
    /// 从两个目录读 <season>.json；缺文件时对应字段为 None（端点退化为最小体）。
    pub fn load(v1_dir: &Path, v2_dir: &Path, v1_season: &str, v2_season: &str) -> Self {
        Self::from_source(
            &DirSource::new(v1_dir),
            &DirSource::new(v2_dir),
            v1_season,
            v2_season,
        )
    }

    /// 从两个字节源读 `<season>.json`；缺失/非法 JSON 时对应字段为 None（与 `load` 一致）。
    pub fn from_source(
        v1_src: &dyn BlobSource,
        v2_src: &dyn BlobSource,
        v1_season: &str,
        v2_season: &str,
    ) -> Self {
        let mut v1 = read_season(v1_src, v1_season);
        let v1_rules = match v1
            .as_mut()
            .map(|data| {
                if data["data"]["seasonInfo"].get(0).is_some() {
                    if let Some(bytes) = v1_src.blob("training.json") {
                        let training = dtnext_json::from_slice(&bytes)?;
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
            shop: shop::Catalog::load().unwrap_or_else(|error| {
                tracing::error!(%error, "invalid PRTS crisis shop catalog");
                shop::Catalog::default()
            }),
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
            .and_then(|package| package.root_record("crisis_table", "clz_Torappu_CrisisClientData"))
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

    /// V1 赛季 id（data.seasonInfo[0].seasonId）。
    pub fn v1_season_id(&self) -> String {
        self.v1_data()
            .and_then(|data| data.get("seasonInfo"))
            .and_then(Value::as_array)
            .and_then(|list| list.first())
            .and_then(|first| first.get("seasonId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }

    /// V2 赛季 id（info.seasonId）。
    pub fn v2_season_id(&self) -> String {
        self.v2_info()
            .and_then(|info| info.get("seasonId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    }


}

/// 读一个赛季文件 `<season>.json`；缺失或非法 JSON 返回 None。
fn read_season(src: &dyn BlobSource, season: &str) -> Option<Value> {
    let bytes = src.blob(&format!("{season}.json"))?;
    dtnext_json::from_slice::<Value>(&bytes).ok()
}

// ==================== 通用 JSON/状态辅助 ====================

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

/// 取对象子键（不存在/不是对象时返回 None）。
fn child<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|child| child.is_object())
}

/// 取（必要时创建）对象子键为对象。
fn ensure_obj_child<'a>(parent: &'a mut Value, key: &str) -> &'a mut Value {
    if !parent.is_object() {
        *parent = json!({});
    }
    let map = parent.as_object_mut().expect("object");
    let needs = !map.get(key).map(Value::is_object).unwrap_or(false);
    if needs {
        map.insert(key.to_string(), json!({}));
    }
    map.get_mut(key).expect("child")
}

// ==================== V1 存档分区 ====================

fn ensure_crisis_root(mut root: Value) -> Value {
    if !root.is_object() {
        root = json!({});
    }
    let map = root.as_object_mut().expect("object");
    map.entry("current").or_insert_with(|| json!(""));
    map.entry("lst").or_insert_with(|| json!(0));
    map.entry("nst").or_insert_with(|| json!(0));
    map.entry("map").or_insert_with(|| json!({}));
    map.entry("shop")
        .or_insert_with(|| json!({ "coin": 0, "info": [], "progressInfo": {} }));
    map.entry("season").or_insert_with(|| json!({}));
    map.entry("box").or_insert_with(|| json!([]));
    map.entry("training")
        .or_insert_with(|| json!({ "nst": 0, "currentStage": [], "stage": {} }));
    root
}

fn read_crisis(state: &mut PlayerState) -> Value {
    ensure_crisis_root(state.get(&["crisis"]).unwrap_or_else(|| json!({})))
}

fn store_crisis(state: &mut PlayerState, root: &Value) -> Result<bool, RuleError> {
    Ok(state.set_value(&["crisis"], root.clone())?)
}

/// 取（必要时创建）V1 赛季记录，补齐 permanent 子块。
fn ensure_v1_season<'a>(root: &'a mut Value, season_id: &str) -> &'a mut Value {
    let seasons = ensure_obj_child(root, "season");
    let season = ensure_obj_child(seasons, season_id);
    if !season.is_object() {
        *season = json!({});
    }
    let map = season.as_object_mut().expect("season");
    map.entry("coin").or_insert_with(|| json!(0));
    map.entry("tCoin").or_insert_with(|| json!(0));
    map.entry("permanent").or_insert_with(|| json!({}));
    map.entry("temporary").or_insert_with(|| json!({}));
    map.entry("sInfo").or_insert_with(|| json!({}));
    let perm = ensure_obj_child(season, "permanent");
    if !perm.is_object() {
        *perm = json!({});
    }
    let pm = perm.as_object_mut().expect("permanent");
    pm.entry("nst").or_insert_with(|| json!(-1));
    pm.entry("rune").or_insert_with(|| json!({}));
    pm.entry("point").or_insert_with(|| json!(-1));
    pm.entry("challenge").or_insert_with(|| json!({}));
    let challenge = ensure_obj_child(perm, "challenge");
    if !challenge.is_object() {
        *challenge = json!({});
    }
    let cm = challenge.as_object_mut().expect("challenge");
    cm.entry("taskList").or_insert_with(|| json!({}));
    cm.entry("topPoint").or_insert_with(|| json!(-1));
    cm.entry("pointList").or_insert_with(|| json!({}));
    season
}

// ==================== V1 端点 ====================

/// /crisis/getInfo 结果（响应额外字段）。
#[derive(Debug, Clone, Default)]
pub struct CrisisV1Info {
    pub ts: i64,
    pub data: Value,
    /// 本次是否写脏了存档（lst/nst/current 刷新）。
    pub changed: bool,
}

/// /crisis/battleStart 结果。
#[derive(Debug, Clone, Default)]
pub struct CrisisBattleStart {
    pub total_risks: i64,
}

/// /crisis/battleFinish 结果（updateInfo.point 的前后值）。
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

/// 商店交易与 V2 历史端点共用的结果。
#[derive(Debug, Clone, Default)]
pub struct CrisisEmptyOutcome {
    pub items: Vec<GrantedItem>,
    /// 本次是否真的改了存档（领取类端点用；购买类恒真，不参与判定）。
    pub changed: bool,
}
