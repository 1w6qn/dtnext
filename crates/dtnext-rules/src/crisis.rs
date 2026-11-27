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

/// V1 战斗凭证 kind；V2 用 "v2"（同一键值形状不同）。
const PENDING_V1: &str = "v1";
const PENDING_V2: &str = "v2";
const ONE_DAY_SECONDS: i64 = 86400;

mod battle;
mod rewards;
pub mod shop;
pub use battle::v2_battle_start_live;
pub use rewards::v2_confirm_missions;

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
    for (key, kind, version, current) in [
        (
            "v2Pending",
            PENDING_V2,
            "rulesVersion",
            tables.v2_season_id(),
        ),
    ] {
        if ext_get(state, &["crisis", key]).is_some_and(|p| {
            json_str(&p, "kind") == kind
                && (p.get(version).is_none()
                    || (!current.is_empty() && json_str(&p, "seasonId") != current))
        }) {
            ext_remove(state, &["crisis", key])?;
        }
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
    v1_rules: v1::Rules,
    v1_level_three_cost: Option<i64>,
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
                        let training = serde_json::from_slice(&bytes)?;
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
        Self {
            v1,
            v1_rules,
            v1_level_three_cost: None,
            v2: read_season(v2_src, v2_season),
            v1_season: v1_season.to_string(),
            v2_season: v2_season.to_string(),
            shop: shop::Catalog::load().unwrap_or_else(|error| {
                tracing::error!(%error, "invalid PRTS crisis shop catalog");
                shop::Catalog::default()
            }),
        }
    }

    pub fn with_package(mut self, package: Option<&Package>) -> Self {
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

    /// V2 文档的 ts（缺省 0）。
    pub fn v2_ts(&self) -> i64 {
        self.v2
            .as_ref()
            .and_then(|doc| doc.get("ts"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }
}

/// 读一个赛季文件 `<season>.json`；缺失或非法 JSON 返回 None。
fn read_season(src: &dyn BlobSource, season: &str) -> Option<Value> {
    let bytes = src.blob(&format!("{season}.json"))?;
    serde_json::from_slice::<Value>(&bytes).ok()
}

// ==================== 通用 JSON/状态辅助 ====================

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

/// 取（必要时创建）对象子键为数组，返回数组。
fn ensure_array_child<'a>(parent: &'a mut Value, key: &str) -> &'a mut Vec<Value> {
    if !parent.is_object() {
        *parent = json!({});
    }
    let map = parent.as_object_mut().expect("object");
    let needs = !map.get(key).map(Value::is_array).unwrap_or(false);
    if needs {
        map.insert(key.to_string(), json!([]));
    }
    map.get_mut(key)
        .and_then(Value::as_array_mut)
        .expect("array")
}

/// 购买记录：shop.info 里按 id 累加（参考实现 recordPurchase 同口径）。
fn record_purchase(shop: &mut Value, good_id: &str, count: i64) {
    if count <= 0 {
        return;
    }
    let info = ensure_array_child(shop, "info");
    for entry in info.iter_mut() {
        if json_str(entry, "id") == good_id {
            let next = json_i64(entry, "count").saturating_add(count);
            entry["count"] = json!(next);
            return;
        }
    }
    info.push(json!({ "id": good_id, "count": count }));
}

/// 六维得分数组读取（长度不足补 0，非法值按 0）。
fn six_array(value: Option<&Value>) -> [i64; 6] {
    let mut out = [0i64; 6];
    if let Some(list) = value.and_then(Value::as_array) {
        for (idx, item) in list.iter().take(6).enumerate() {
            out[idx] = item.as_i64().unwrap_or(0);
        }
    }
    out
}

fn six_json(values: &[i64; 6]) -> Value {
    json!(values)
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

// ==================== V2 存档分区 ====================

fn ensure_crisis_v2_root(mut root: Value) -> Value {
    if !root.is_object() {
        root = json!({});
    }
    let map = root.as_object_mut().expect("object");
    map.entry("current").or_insert_with(|| json!(""));
    // 旧实现把当前赛季写在 `currentSeason`（wire 键实际是 `current`，官服档 crisisV2 顶层只有
    // current/seasons/shop/newRecordTs/nst 五个键）——这里做一次性迁移：current 为空时继承旧值，
    // 再把 `currentSeason` 删掉，避免存档里出现客户端不认识的重复键。
    if let Some(legacy) = map.remove("currentSeason") {
        let current_empty = map
            .get("current")
            .and_then(Value::as_str)
            .map(|text| text.is_empty())
            .unwrap_or(true);
        if current_empty {
            map.insert("current".to_string(), legacy);
        }
    }
    map.entry("seasons").or_insert_with(|| json!({}));
    map.entry("shop")
        .or_insert_with(|| json!({ "coin": 0, "info": [], "progressInfo": {} }));
    // 官服初值都是 -1（无「上次新纪录」「下次刷新」）。
    map.entry("newRecordTs").or_insert_with(|| json!(-1));
    map.entry("nst").or_insert_with(|| json!(-1));
    root
}

fn read_crisis_v2(state: &mut PlayerState) -> Value {
    ensure_crisis_v2_root(state.get(&["crisisV2"]).unwrap_or_else(|| json!({})))
}

fn store_crisis_v2(state: &mut PlayerState, root: &Value) -> Result<bool, RuleError> {
    Ok(state.set_value(&["crisisV2"], root.clone())?)
}

/// 取（必要时创建）V2 赛季记录，补齐 permanent 子块（CS PlayerCrisisV2Season 形状）。
fn ensure_v2_season<'a>(root: &'a mut Value, season_id: &str) -> &'a mut Value {
    let seasons = ensure_obj_child(root, "seasons");
    let season = ensure_obj_child(seasons, season_id);
    if !season.is_object() {
        *season = json!({});
    }
    let map = season.as_object_mut().expect("season");
    map.entry("permanent").or_insert_with(|| json!({}));
    map.entry("temporary").or_insert_with(|| json!({}));
    map.entry("social").or_insert_with(|| json!({}));
    let perm = ensure_obj_child(season, "permanent");
    if !perm.is_object() {
        *perm = json!({});
    }
    let pm = perm.as_object_mut().expect("permanent");
    pm.entry("state").or_insert_with(|| json!(0));
    pm.entry("scoreTotal")
        .or_insert_with(|| json!([0, 0, 0, 0, 0, 0]));
    pm.entry("scoreSingle")
        .or_insert_with(|| json!([0, 0, 0, 0, 0, 0]));
    pm.entry("comment").or_insert_with(|| json!([]));
    pm.entry("rune").or_insert_with(|| json!({}));
    pm.entry("exRunes").or_insert_with(|| json!({}));
    pm.entry("runePack").or_insert_with(|| json!({}));
    pm.entry("challenge").or_insert_with(|| json!({}));
    pm.entry("reward").or_insert_with(|| json!({}));
    season
}

/// 地图作战类型：PERMANENT / TEMPORARY / None（非本季地图或缺 stageType）。
fn map_stage_type<'a>(info: &'a Value, map_id: &str) -> Option<&'a str> {
    if map_id.is_empty() {
        return None;
    }
    let stage = child(info, "mapStageDataMap")?.get(map_id)?;
    match json_str(stage, "stageType") {
        "PERMANENT" => Some("PERMANENT"),
        "TEMPORARY" => Some("TEMPORARY"),
        _ => None,
    }
}

/// 主测试地 mapId（mapStageDataMap[*].stageType == PERMANENT 且有 mapDetail）。
fn resolve_permanent_map_id(info: &Value) -> String {
    let Some(stages) = child(info, "mapStageDataMap") else {
        return String::new();
    };
    let details = child(info, "mapDetailDataMap");
    if let Some(map) = stages.as_object() {
        for (map_id, stage) in map {
            if json_str(stage, "stageType") != "PERMANENT" {
                continue;
            }
            if details.and_then(|value| value.get(map_id)).is_some() {
                return map_id.clone();
            }
        }
    }
    String::new()
}

/// V2 单局计分结果（computeV2BattleScore 同口径）。
#[derive(Debug, Clone, Default)]
struct V2Score {
    current: [i64; 6],
    rune_ids: Vec<String>,
    satisfied: Vec<String>,
}

/// 计算 6 维得分（互斥组最高分 + 所选符文分）。
fn compute_v2_score(detail: &Value, rune_slots: &[String]) -> V2Score {
    let mut out = V2Score::default();
    let node_data = child(detail, "nodeDataMap");
    let rune_data = child(detail, "runeDataMap");
    let bag_data = child(detail, "bagDataMap");
    // slotPackId -> mutualExclusionGroup -> slot -> score
    let mut nodes: BTreeMap<String, BTreeMap<String, BTreeMap<String, i64>>> = BTreeMap::new();
    if let Some(map) = node_data.and_then(Value::as_object) {
        for (slot, node) in map {
            if !slot.starts_with("node_") {
                continue;
            }
            let Some(pack) = node
                .get("slotPackId")
                .and_then(Value::as_str)
                .filter(|pack| !pack.is_empty())
            else {
                continue;
            };
            let group = node
                .get("mutualExclusionGroup")
                .and_then(Value::as_str)
                .filter(|group| !group.is_empty())
                .unwrap_or(slot.as_str())
                .to_string();
            let rune_id = node.get("runeId").and_then(Value::as_str).unwrap_or("");
            let score = if rune_id.is_empty() {
                0
            } else {
                rune_data
                    .and_then(|data| data.get(rune_id))
                    .and_then(|data| data.get("score"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            };
            nodes
                .entry(pack.to_string())
                .or_default()
                .entry(group)
                .or_default()
                .insert(slot.clone(), score);
        }
    }
    let slots_set: BTreeSet<&str> = rune_slots.iter().map(String::as_str).collect();
    for (pack, groups) in &nodes {
        let mut all_satisfied = true;
        for slots in groups.values() {
            let score_max = slots.values().copied().max().unwrap_or(0);
            let has_max = slots
                .iter()
                .any(|(slot, score)| *score == score_max && slots_set.contains(slot.as_str()));
            if !has_max {
                all_satisfied = false;
                break;
            }
        }
        if !all_satisfied {
            continue;
        }
        if let Some(bag) = bag_data.and_then(|data| data.get(pack.as_str())) {
            let dimension = json_i64(bag, "dimension");
            if (0..6).contains(&dimension) {
                out.current[dimension as usize] =
                    out.current[dimension as usize].saturating_add(json_i64(bag, "rewardScore"));
            }
            out.satisfied.push(pack.clone());
        }
    }
    for slot in rune_slots {
        let Some(node) = node_data.and_then(|data| data.get(slot)) else {
            continue;
        };
        // 参考实现只排除 runeId === undefined；数据里 START/END 是显式 null。这里跳过 null
        // （不把 null 写进 List<string> 响应字段），其余行为一致。
        let Some(rune_id) = node.get("runeId").and_then(Value::as_str) else {
            continue;
        };
        if rune_id.is_empty() {
            out.rune_ids.push(String::new());
            continue;
        }
        out.rune_ids.push(rune_id.to_string());
        if let Some(data) = rune_data.and_then(|data| data.get(rune_id)) {
            let dimension = json_i64(data, "dimension");
            if (0..6).contains(&dimension) {
                out.current[dimension as usize] =
                    out.current[dimension as usize].saturating_add(json_i64(data, "score"));
            }
        }
    }
    out
}

/// 求值本局新达成的挑战节点（PassWithDimScore / PassWithRunes）。
fn evaluate_v2_nodes(
    detail: &Value,
    current: &[i64; 6],
    rune_slots: &[String],
    modern: bool,
) -> Vec<String> {
    let mut done = Vec::new();
    let Some(map) = child(detail, "challengeNodeDataMap").and_then(Value::as_object) else {
        return done;
    };
    for (key, node) in map {
        let params = node
            .get("missionParamList")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let first = params.first().and_then(Value::as_str).unwrap_or("");
        let list: Vec<&str> = first
            .split(';')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        let Some(need) = params
            .get(1)
            .and_then(Value::as_str)
            .and_then(|value| value.trim().parse::<i64>().ok())
        else {
            continue;
        };
        match json_str(node, "missionType") {
            "PassWithDimScore" => {
                let scores: Vec<i64> = list
                    .iter()
                    .filter_map(|dimension| {
                        dimension
                            .parse::<usize>()
                            .ok()
                            .filter(|idx| *idx < 6)
                            .map(|idx| current[idx])
                    })
                    .collect();
                // 参数是参与计分的维度集合（如 0;1;2;3;4;5），阈值比较它们的合计。
                // 无规则版本的旧 WAL 保留历史逐维判定，避免重放额外解锁领奖节点。
                let hit = if modern {
                    !scores.is_empty()
                        && scores
                            .iter()
                            .fold(0_i64, |sum, score| sum.saturating_add(*score))
                            >= need
                } else {
                    scores.iter().any(|score| *score >= need)
                };
                if hit {
                    done.push(key.clone());
                }
            }
            "PassWithRunes" => {
                let carried = list
                    .iter()
                    .filter(|id| rune_slots.iter().any(|slot| slot == *id))
                    .count() as i64;
                if carried >= need {
                    done.push(key.clone());
                }
            }
            _ => {}
        }
    }
    done
}

/// /crisisV2/getInfo 结果。
#[derive(Debug, Clone, Default)]
pub struct CrisisV2Info {
    pub ts: i64,
    pub info: Value,
    /// 本次是否写脏了存档（赛季记录补齐）。
    pub changed: bool,
}

/// /crisisV2/battleFinish 结果（响应 12 字段的业务部分）。
#[derive(Debug, Clone, Default)]
pub struct CrisisV2Finish {
    pub map_id: String,
    pub rune_slots: Vec<String>,
    pub rune_ids: Vec<String>,
    pub is_new_record: bool,
    pub score_record: [i64; 6],
    pub score_current: [i64; 6],
    /// 响应 `runeCount`（`List<int>` 两元）：本局所选非空 runeId 的数量。
    ///
    /// 语义口径：客户端 `CrisisV2SettleViewModel` 用两元 `runeCountOld/runeCountCurrent`
    /// 展示「词条数 旧→新」，历史读数两者同源（`CrisisV2AchievementHistoryState` 把同一个
    /// `selectSeason.runeCount` 同时写进 old/current）。本仓不持久化「解锁词条数」，
    /// 故两元都填本局实际携带的非空词条数（不伪造增长）。
    pub rune_count: [i64; 2],
    /// 本局是否通过战报校验为「通关」（completeState == COMPLETE=3）。
    pub cleared: bool,
}

/// 获取危机合约 V2 信息：补齐玩家赛季记录后返回整份静态 info。
pub fn v2_get_info(state: &mut PlayerState, tables: &CrisisTables, now: i64) -> CrisisV2Info {
    let info = tables.v2_info().cloned().unwrap_or_else(|| json!({}));
    let season_id = tables.v2_season_id();
    let ts = now;
    let mut changed = false;
    if !season_id.is_empty() {
        let mut root = read_crisis_v2(state);
        {
            ensure_v2_season(&mut root, &season_id);
        }
        root["current"] = json!(season_id);
        changed = store_crisis_v2(state, &root).unwrap_or(false);
    }
    CrisisV2Info { ts, info, changed }
}

/// /crisisV2/battleStart：校验地图属于当前赛季并落战斗凭证。
pub fn v2_battle_start(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    map_id: &str,
    rune_slots: &[String],
    used_assist: bool,
) -> Result<(), RuleError> {
    let info = tables
        .v2_info()
        .ok_or_else(|| RuleError::bad_request("危机合约V2赛季数据缺失"))?;
    let season_id = tables.v2_season_id();
    if season_id.is_empty() || map_stage_type(info, map_id).is_none() {
        return Err(RuleError::bad_request("危机合约V2地图不属于当前赛季"));
    }
    let mut root = read_crisis_v2(state);
    {
        let _ = ensure_v2_season(&mut root, &season_id);
    }
    // 战斗数据 AES 锚点（客户端用「开始战斗时」的 pushFlags.status 加密，与 quest battleFinish
    // 同口径）。battleFinish 解密战报时优先用它，防中途 syncData 刷新导致 key 漂移。
    let login_time = crate::tower::login_time_of(state);
    let _ = ext_set(
        state,
        &["crisis", "v2Pending"],
        json!({
            "kind": PENDING_V2,
            "mapId": map_id,
            "seasonId": season_id,
            "runeSlots": rune_slots,
            "ts": now,
            "loginTime": login_time,
            "usedAssist": used_assist,
        }),
    );
    let _ = store_crisis_v2(state, &root);
    Ok(())
}

/// 通关判定档位（`Torappu.PlayerBattleRank.COMPLETE = 3`）：只有 3 星/完整通关才计分。
const CRISIS_V2_COMPLETE_RANK: i64 = 3;

/// /crisisV2/battleFinish：先用战斗数据校验通关，再计分/写档。
///
/// 官方请求 `CrisisV2BattleFinishRequest` 继承 `CommonFinishBattleRequest`（`data` 是客户端
/// AES 加密战报，含 `completeState`）并额外带 `battleLog`（`IFinishBattleWithLog`：
/// base64+zip 的 `BattleLogger.Journal`，`journal.metadata` 只有 NOT_YET/WIN/LOSE、击杀数、
/// 剩余生命等，**没有 completeState/星级** ⇒ 不能作为「是否三星通关」的判据，也不参与计分）。
/// 因此本仓以 **`data`** 为唯一计分依据（与 quest battleFinish / recalRune 同源）：
/// - 缺 data / 解密失败 / 解析失败 → 400 拒收，**不消费 v2Pending**（客户端可用正确载荷重试）；
/// - `completeState == 3`（`PlayerBattleRank.COMPLETE`）→ 正常计分并写最高分；
/// - 合法战报但未通关（completeState 1/2）→ 消费上下文、**不写** score/runePack/challenge/
///   reward，响应回存档现有 scoreRecord + 0 分 scoreCurrent（isNewRecord=false）。
///
/// `battle_log` 仅用于日志（长度），不参与判定；保留形参是为了让 net→shard 的透传链路
/// 与客户端请求形态一致，后续若要接 Journal 解析（需 zip 依赖）无需再改签名。
pub fn v2_battle_finish(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    battle_data: Option<&str>,
    battle_log: Option<&str>,
) -> Result<CrisisV2Finish, RuleError> {
    let pending = ext_get(state, &["crisis", "v2Pending"])
        .filter(|value| json_str(value, "kind") == PENDING_V2)
        .filter(|value| {
            json_i64(value, "rulesVersion") >= 2 && !json_str(value, "battleId").is_empty()
        })
        .ok_or_else(|| RuleError::bad_request("危机合约V2战斗上下文与当前赛季不匹配"))?;
    let data = battle_data.map(str::trim).unwrap_or("");
    if data.is_empty() {
        return Err(RuleError::bad_request("危机合约V2战斗数据缺失"));
    }
    let report = battle::report(state, data, &pending)?;
    let rank = json_i64(&report, "completeState");
    if battle_log.map(str::len).unwrap_or(0) > 0 {
        tracing::info!(
            battle_log_len = battle_log.map(str::len).unwrap_or(0),
            rank,
            "crisisV2 battleFinish 收到 battleLog（Journal，非计分源）"
        );
    }
    let mut draft = state.fork();
    let out = v2_settle(&mut draft, tables, now, rank == CRISIS_V2_COMPLETE_RANK)?;
    *state = draft;
    Ok(out)
}

/// /crisisV2/battleFinish 的 WAL 重放：不重新解密战报，按 payload 记录的通关判定结算。
///
/// 兼容性：旧 WAL 记录没有 `cleared` 字段（None）→ 按旧行为计分；新记录 Some(true/false)
/// 与 live 同源（live 的通关判定已落进 WAL payload，重放不再依赖客户端战报）。
pub fn v2_battle_finish_replay(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    cleared: Option<bool>,
) -> Result<CrisisV2Finish, RuleError> {
    v2_settle(state, tables, now, cleared.unwrap_or(true))
}

/// V2 结算主体（live 与 WAL 重放共用；`cleared` 决定是否计分/写档）。
fn v2_settle(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    cleared: bool,
) -> Result<CrisisV2Finish, RuleError> {
    let info = tables
        .v2_info()
        .ok_or_else(|| RuleError::bad_request("危机合约V2赛季数据缺失"))?;
    let season_id = tables.v2_season_id();
    let mut root = read_crisis_v2(state);
    let pending = ext_get(state, &["crisis", "v2Pending"])
        .filter(|value| json_str(value, "kind") == PENDING_V2)
        .ok_or_else(|| RuleError::bad_request("危机合约V2战斗上下文与当前赛季不匹配"))?;
    let map_id = json_str(&pending, "mapId").to_string();
    let pending_season = json_str(&pending, "seasonId").to_string();
    let stage_type = map_stage_type(info, &map_id);
    if season_id.is_empty() || pending_season != season_id || stage_type.is_none() {
        return Err(RuleError::bad_request(
            "危机合约V2战斗上下文与当前赛季不匹配",
        ));
    }
    let permanent = stage_type == Some("PERMANENT");
    let modern = json_i64(&pending, "rulesVersion") >= 2;
    let rune_slots: Vec<String> = pending
        .get("runeSlots")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let _ = ext_remove(state, &["crisis", "v2Pending"]);
    // 勋章 CrisisV2UseAssist：仅「使用助战 + 战报确认通关」计数（官方条件是通关）。
    if cleared
        && pending
            .get("usedAssist")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        && !pending_season.is_empty()
    {
        crate::medal_progress::record_crisis_assist(state, "CrisisV2UseAssist", &pending_season);
    }
    let detail = child(info, "mapDetailDataMap")
        .and_then(|map| map.get(&map_id))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let scored = compute_v2_score(&detail, &rune_slots);
    let rune_count = scored.rune_ids.iter().filter(|id| !id.is_empty()).count() as i64;
    let mut outcome = CrisisV2Finish {
        map_id: map_id.clone(),
        rune_slots: rune_slots.clone(),
        rune_ids: scored.rune_ids.clone(),
        score_current: if cleared { scored.current } else { [0; 6] },
        rune_count: [rune_count, rune_count],
        cleared,
        ..Default::default()
    };
    if cleared {
        let season = ensure_v2_season(&mut root, &season_id);
        let current_total = scored
            .current
            .iter()
            .fold(0_i64, |sum, score| sum.saturating_add(*score));
        if permanent {
            season["permanent"]["state"] = json!(1);
            let mut single = six_array(season["permanent"].get("scoreSingle"));
            for idx in 0..6 {
                if scored.current[idx] > single[idx] {
                    single[idx] = scored.current[idx];
                    outcome.is_new_record = true;
                }
            }
            season["permanent"]["scoreSingle"] = six_json(&single);
            // 总分纪录保留同一次通关的完整向量；单维历史最高分另存于 scoreSingle。
            let totals = six_array(season["permanent"].get("scoreTotal"));
            let record_total = totals
                .iter()
                .fold(0_i64, |sum, score| sum.saturating_add(*score));
            if current_total > record_total {
                season["permanent"]["scoreTotal"] = six_json(&scored.current);
                outcome.is_new_record = true;
            }
            outcome.score_record = single;
        } else {
            let temporary = ensure_obj_child(season, "temporary");
            let map = ensure_obj_child(temporary, &map_id);
            map["state"] = json!(1);
            if !map.get("scoreTotal").map(Value::is_array).unwrap_or(false) {
                map["scoreTotal"] = json!([0, 0, 0, 0, 0, 0]);
            }
            let mut totals = six_array(map.get("scoreTotal"));
            let record_total = totals
                .iter()
                .fold(0_i64, |sum, score| sum.saturating_add(*score));
            if current_total > record_total {
                totals = scored.current;
                outcome.is_new_record = true;
            }
            map["scoreTotal"] = six_json(&totals);
            outcome.score_record = totals;
            if !map.get("rune").map(Value::is_object).unwrap_or(false) {
                map["rune"] = json!({});
            }
            if !map.get("challenge").map(Value::is_object).unwrap_or(false) {
                map["challenge"] = json!({});
            }
        }
        // 挑战节点：写 ACTIVED(1)（领取由 confirmMissions 迁移）。
        let node_keys = evaluate_v2_nodes(&detail, &scored.current, &rune_slots, modern);
        {
            let record = if permanent {
                ensure_obj_child(season, "permanent")
            } else {
                let temporary = ensure_obj_child(season, "temporary");
                ensure_obj_child(temporary, &map_id)
            };
            let challenge = ensure_obj_child(record, "challenge");
            for key in &node_keys {
                if !modern
                    || challenge.get(key).and_then(Value::as_i64).unwrap_or(0)
                        < CRISIS_V2_STATE_READY
                {
                    challenge[key] = json!(CRISIS_V2_STATE_READY);
                }
            }
        }
        if permanent {
            let perm = ensure_obj_child(season, "permanent");
            let rune_pack = ensure_obj_child(perm, "runePack");
            for pack in &scored.satisfied {
                if !modern
                    || rune_pack.get(pack).and_then(Value::as_i64).unwrap_or(0)
                        < CRISIS_V2_STATE_READY
                {
                    rune_pack[pack] = json!(CRISIS_V2_STATE_READY);
                }
            }
            // 奖励节点（TREASURE）：清单内指标集全部命中且数量达标。
            let reward_nodes = child(&detail, "rewardNodeDataMap")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let satisfied: BTreeSet<&str> = scored.satisfied.iter().map(String::as_str).collect();
            let reward = ensure_obj_child(perm, "reward");
            for (reward_id, node) in &reward_nodes {
                let need_ids: Vec<&str> = node
                    .get("requestBagIdList")
                    .and_then(Value::as_array)
                    .map(|list| list.iter().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                if need_ids.is_empty() {
                    continue;
                }
                let need = node
                    .get("requestBagCnt")
                    .and_then(Value::as_i64)
                    .unwrap_or(need_ids.len() as i64);
                if need <= 0 {
                    continue;
                }
                let carried = need_ids
                    .iter()
                    .filter(|pack| satisfied.contains(**pack))
                    .count() as i64;
                if carried < need {
                    continue;
                }
                let current_state = reward
                    .get(reward_id)
                    .map(|value| json_i64(value, "state"))
                    .unwrap_or(0);
                if current_state >= CRISIS_V2_STATE_READY {
                    continue;
                }
                reward[reward_id] = json!({
                    "state": CRISIS_V2_STATE_READY,
                    "progress": carried,
                });
            }
        }
        if outcome.is_new_record {
            root["newRecordTs"] = json!(now);
        }
        let _ = store_crisis_v2(state, &root);
    } else {
        // 未通关：不写 score/runePack/challenge/reward（也不补建赛季记录），
        // scoreRecord 回存档现值；响应 scoreCurrent 全 0、isNewRecord=false。
        let record = if permanent {
            root.get("seasons")
                .and_then(|seasons| seasons.get(&season_id))
                .and_then(|season| season.get("permanent"))
                .and_then(|permanent| permanent.get("scoreSingle"))
        } else {
            root.get("seasons")
                .and_then(|seasons| seasons.get(&season_id))
                .and_then(|season| season.get("temporary"))
                .and_then(|temporary| temporary.get(&map_id))
                .and_then(|map| map.get("scoreTotal"))
        };
        outcome.score_record = six_array(record);
    }
    Ok(outcome)
}

// ==================== V2 快照 / 商店 / 任务奖励 ====================

/// /crisisV2/getSnapshot：参考实现恒返回两个空对象（快照由客户端本地维护）。
pub fn v2_get_snapshot() -> Value {
    json!({ "simple": {}, "detail": {} })
}

/// 历史命令 WAL 专用：保留旧购买计数；实时请求使用 `shop::buy`。
pub fn v2_buy_good(
    state: &mut PlayerState,
    good_id: &str,
    count: i64,
) -> Result<CrisisEmptyOutcome, RuleError> {
    if count <= 0 {
        return Err(RuleError::bad_request("购买数量必须为正整数"));
    }
    if good_id.trim().is_empty() {
        return Err(RuleError::bad_request("商品 id 不能为空"));
    }
    let mut root = read_crisis_v2(state);
    {
        let shop = ensure_obj_child(&mut root, "shop");
        record_purchase(shop, good_id, count);
    }
    let _ = store_crisis_v2(state, &root);
    Ok(CrisisEmptyOutcome::default())
}

const CRISIS_V2_COIN_TYPE: &str = "CRS_SHOP_COIN_V2";

/// 奖励条目的 type 字段归一：字符串直接用；数字由内容包枚举名反查（查不到则丢弃）。
fn reward_type(value: &Value, package: Option<&Package>) -> String {
    if let Some(text) = value.get("type").and_then(Value::as_str) {
        return text.to_string();
    }
    let Some(index) = value.get("type").and_then(Value::as_i64) else {
        return String::new();
    };
    package
        .and_then(|pkg| pkg.enum_name("enum__Torappu_ItemType", index))
        .map(str::to_string)
        .unwrap_or_default()
}

/// 请求里的任务类型：CS 枚举 RUNEPACK=0 / CHALLENGE=1 / TREASURE=2，线上也可能是枚举名。
fn mission_type(value: &Value) -> Option<&'static str> {
    match value.get("type") {
        Some(Value::Number(number)) => match number.as_i64() {
            Some(0) => Some("RUNEPACK"),
            Some(1) => Some("CHALLENGE"),
            Some(2) => Some("TREASURE"),
            _ => None,
        },
        Some(Value::String(text)) => match text.as_str() {
            "RUNEPACK" => Some("RUNEPACK"),
            "CHALLENGE" => Some("CHALLENGE"),
            "TREASURE" => Some("TREASURE"),
            _ => None,
        },
        _ => None,
    }
}

/// 把静态表里的奖励裸 JSON 收成 RewardBundle（缺 id / count 非正整数 / 未知 type 一律跳过）。
fn reward_bundles(list: &[Value], package: Option<&Package>) -> Vec<RewardBundle> {
    let mut out = Vec::new();
    for entry in list {
        let id = json_str(entry, "id");
        let count = json_i64(entry, "count");
        if id.is_empty() || count <= 0 {
            continue;
        }
        let ty = reward_type(entry, package);
        if ty.is_empty() {
            continue;
        }
        out.push(RewardBundle::new(id, count, ty));
    }
    out
}

/// 历史命令 WAL 专用：保留旧领取解释；实时请求使用 rewards 子模块的原子入口。
///
/// 未达成 / 已领取 / 未知 id / 类型不符一律跳过且不改状态（fail-closed，不空成功）。
pub fn v2_confirm_missions_legacy(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    map_id: Option<&str>,
    missions: &Value,
) -> Result<CrisisEmptyOutcome, RuleError> {
    let mut outcome = CrisisEmptyOutcome::default();
    let map_id = map_id.unwrap_or("").trim();
    let Some(list) = missions.as_array().filter(|list| !list.is_empty()) else {
        return Ok(outcome);
    };
    let Some(info) = tables.v2_info() else {
        return Ok(outcome);
    };
    let season_id = tables.v2_season_id();
    if season_id.is_empty() || map_id.is_empty() {
        return Ok(outcome);
    }
    let Some(detail) = child(info, "mapDetailDataMap").and_then(|map| map.get(map_id)) else {
        return Ok(outcome);
    };
    let permanent = map_id == resolve_permanent_map_id(info);
    let mut root = read_crisis_v2(state);
    // 轮换图缺少对应记录时不新建（未参战 ≠ 可领取）。
    let rotation_exists = permanent
        || root
            .get("seasons")
            .and_then(|seasons| seasons.get(&season_id))
            .and_then(|season| season.get("temporary"))
            .and_then(|temporary| temporary.get(map_id))
            .is_some();
    if !rotation_exists {
        return Ok(outcome);
    }
    let mut bundles: Vec<RewardBundle> = Vec::new();
    let mut claimed = false;
    {
        let season = ensure_v2_season(&mut root, &season_id);
        let record = if permanent {
            ensure_obj_child(season, "permanent")
        } else {
            let temporary = ensure_obj_child(season, "temporary");
            ensure_obj_child(temporary, map_id)
        };
        for mission in list {
            let id = json_str(mission, "id");
            if id.is_empty() {
                continue;
            }
            match mission_type(mission) {
                Some("CHALLENGE") => {
                    let challenge = ensure_obj_child(record, "challenge");
                    if challenge.get(id).and_then(Value::as_i64) != Some(CRISIS_V2_STATE_READY) {
                        continue;
                    }
                    challenge[id] = json!(CRISIS_V2_STATE_CLAIMED);
                    claimed = true;
                    let nodes = child(detail, "challengeNodeDataMap");
                    if let Some(node) = nodes.and_then(|nodes| nodes.get(id)) {
                        let rewards = node
                            .get("rewardList")
                            .and_then(Value::as_array)
                            .map(|entries| {
                                entries
                                    .iter()
                                    .filter_map(|entry| entry.get("reward"))
                                    .cloned()
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        bundles.extend(reward_bundles(&rewards, package));
                    }
                }
                Some("RUNEPACK") if permanent => {
                    let rune_pack = ensure_obj_child(record, "runePack");
                    if rune_pack.get(id).and_then(Value::as_i64) != Some(CRISIS_V2_STATE_READY) {
                        continue;
                    }
                    rune_pack[id] = json!(CRISIS_V2_STATE_CLAIMED);
                    claimed = true;
                    let rewards = child(detail, "bagDataMap")
                        .and_then(|bags| bags.get(id))
                        .and_then(|bag| bag.get("slotPackRewards"))
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    bundles.extend(reward_bundles(&rewards, package));
                }
                Some("TREASURE") if permanent => {
                    let reward = ensure_obj_child(record, "reward");
                    let ready = reward
                        .get(id)
                        .map(|entry| json_i64(entry, "state") == CRISIS_V2_STATE_READY)
                        .unwrap_or(false);
                    if !ready {
                        continue;
                    }
                    let progress = reward
                        .get(id)
                        .map(|entry| json_i64(entry, "progress"))
                        .unwrap_or(0);
                    reward[id] = json!({ "state": CRISIS_V2_STATE_CLAIMED, "progress": progress });
                    claimed = true;
                    let entries = child(detail, "rewardNodeDataMap")
                        .and_then(|nodes| nodes.get(id))
                        .and_then(|node| node.get("reward"))
                        .cloned()
                        .map(|reward| vec![reward])
                        .unwrap_or_default();
                    bundles.extend(reward_bundles(&entries, package));
                }
                _ => {}
            }
        }
    }
    // 危机合约 V2 商店币直接记到存档 shop.coin（参考实现把它丢给 no-op handler，会静默丢失）。
    let mut coin = 0i64;
    let mut others: Vec<RewardBundle> = Vec::new();
    for bundle in bundles {
        if bundle.item_type == CRISIS_V2_COIN_TYPE {
            // 商店币只记到 shop.coin，绝不能再交 grant 管线：否则它会走 inventory_add
            // 造出客户端不认识的 CRISIS_SHOP_COIN_V2 物品，并与下方响应条目重复计数。
            coin = coin.saturating_add(bundle.count);
        } else {
            others.push(bundle);
        }
    }
    if coin > 0 {
        let shop = ensure_obj_child(&mut root, "shop");
        let current = shop.get("coin").and_then(Value::as_i64).unwrap_or(0);
        shop["coin"] = json!(current.saturating_add(coin));
    }
    outcome.changed = claimed;
    // 没有任何节点真正迁移时不写回：guide 层的 ensure_* 会补齐 current 等缺省键，
    // 对真实档的空调用也应保持零副作用（不产生 delta、不落 WAL）。
    if claimed {
        let _ = store_crisis_v2(state, &root);
    }
    if !others.is_empty() {
        // 商店币单独合成响应条目，其余交给统一发放管线。
        let mut items = Vec::new();
        if coin > 0 {
            items.push(GrantedItem {
                id: "CRISIS_SHOP_COIN_V2".to_string(),
                count: coin,
                ty: CRISIS_V2_COIN_TYPE.to_string(),
            });
        }
        let granted = grant_rewards(state, package, now, &others)?;
        for item in granted {
            merge_item(&mut items, item);
        }
        outcome.items = items;
    } else if coin > 0 {
        outcome.items.push(GrantedItem {
            id: "CRISIS_SHOP_COIN_V2".to_string(),
            count: coin,
            ty: CRISIS_V2_COIN_TYPE.to_string(),
        });
    }
    Ok(outcome)
}
