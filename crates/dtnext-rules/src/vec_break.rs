//! /vecBreakV2/getSeasonRecord —— 矢量突破赛季记录投影（只读）。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/vecbreak/vecbreak-actions.ts
//! （vecBreakSeasonRecord）：
//! - 当前赛季 = activity_table 的 TypeActVecBreakV2Data 里 BasicInfo.StartTime 最大的键
//!   （数据缺失时回退 act2break）；
//! - stageInfo 覆盖 核心突破 offenseStageDict + 全力以赴 hardStageDict + 特别战线
//!   defenseBasicDict 的全部关卡，state 取 dungeon.stages[stageId].state（缺省 0）；
//! - bestRecord.stageId = 已通关（state>=3）的最高核心突破层，未通关时回退首层；
//!
//! 只读端点：不写存档、不产生 delta（路由回空增量）。嵌套 dict 未登记索引，按
//! root_record → table(Activity) → list(TypeActVecBreakV2Data) 逐条匹配 Key。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::ext::{ext_get, ext_remove, ext_set};
use crate::RuleError;

const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";
const ACTIVITY_DETAIL_FIELD: &str = "Activity";
const VEC_BREAK_FIELD: &str = "TypeActVecBreakV2Data";
const BASIC_INFO_CONTAINER: &str = "BasicInfo";
const OFFENSE_FIELD: &str = "OffenseStageDict";
const HARD_FIELD: &str = "HardStageDict";
const DEFENSE_FIELD: &str = "DefenseBasicDict";
/// 可选战备补给（键是 rune id；客户端 activatedBuff 的元素按这张表查）。
const BATTLE_BUFF_FIELD: &str = "BattleBuffDict";
const PLAYER_ACTIVITY_ROOT: &str = "VEC_BREAK_V2";

/// 赛季配置投影：赛季 id + 三类关卡（核心突破带层号）。
struct SeasonConfig {
    activity_id: String,
    offense: Vec<(String, i64)>,
    hard: Vec<String>,
    defense: Vec<String>,
}

fn dict_entries<'a>(record: Record<'a>, field: &str) -> Vec<(String, Record<'a>)> {
    let Some(list) = record.list(field) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        let Some(value) = entry.table("Value") else {
            continue;
        };
        out.push((key.to_string(), value));
    }
    out
}

fn season_config(package: &Package) -> Option<SeasonConfig> {
    let root = package.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let detail = root.table(ACTIVITY_DETAIL_FIELD)?;
    let entries = dict_entries(detail, VEC_BREAK_FIELD);
    if entries.is_empty() {
        return None;
    }
    let mut best: Option<(String, i64)> = None;
    for (key, _) in &entries {
        let start = package
            .record(ACTIVITY_TABLE, BASIC_INFO_CONTAINER, key)
            .and_then(|basic| basic.i64("StartTime"))
            .unwrap_or(0);
        if best.as_ref().map_or(true, |(_, current)| start > *current) {
            best = Some((key.to_string(), start));
        }
    }
    let (activity_id, _) = best?;
    let detail = entries
        .iter()
        .find(|(key, _)| *key == activity_id)
        .map(|(_, value)| *value)?;
    let mut offense: Vec<(String, i64)> = dict_entries(detail, OFFENSE_FIELD)
        .into_iter()
        .map(|(key, value)| (key, value.i64("Level").unwrap_or(0)))
        .collect();
    offense.sort_by_key(|(_, level)| *level);
    let hard = dict_entries(detail, HARD_FIELD)
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    let defense = dict_entries(detail, DEFENSE_FIELD)
        .into_iter()
        .map(|(key, _)| key)
        .collect();
    Some(SeasonConfig {
        activity_id,
        offense,
        hard,
        defense,
    })
}

fn stage_state(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
}

/// 赛季记录投影（响应里 seasons 字段的 JSON 对象）。
pub fn season_record(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<Value, RuleError> {
    let Some(package) = package else {
        return Ok(json!({}));
    };
    let Some(config) = season_config(package) else {
        return Ok(json!({}));
    };
    let mut stage_info = Map::new();
    for (stage_id, _) in &config.offense {
        let value = stage_state(state, stage_id);
        stage_info.insert(
            stage_id.clone(),
            json!({ "stageId": stage_id, "state": value }),
        );
    }
    for stage_id in config.hard.iter().chain(config.defense.iter()) {
        let value = stage_state(state, stage_id);
        stage_info.insert(
            stage_id.clone(),
            json!({ "stageId": stage_id, "state": value }),
        );
    }
    let mut best_stage = config
        .offense
        .first()
        .map(|(id, _)| id.clone())
        .unwrap_or_default();
    for (stage_id, _) in &config.offense {
        if stage_state(state, stage_id) >= 3 {
            best_stage = stage_id.clone();
        }
    }
    let player_season = state.get(&[
        "activity",
        PLAYER_ACTIVITY_ROOT,
        config.activity_id.as_str(),
    ]);
    let buff = player_season
        .as_ref()
        .and_then(|value| value.get("activatedBuff"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    let show_ts = player_season
        .as_ref()
        .and_then(|value| value.get("bestShowTs"))
        .and_then(Value::as_i64)
        .unwrap_or(now);
    let squad = player_season
        .as_ref()
        .and_then(|value| value.get("squads"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    Ok(json!({
        config.activity_id.clone(): {
            "bestRecord": {
                "stageId": best_stage,
                "buff": buff,
                "showTs": show_ts,
                "squad": squad,
                "assistChar": {},
            },
            "stageInfo": stage_info,
        },
    }))
}

// ---------------------------------------------------------------------------
// 写端点（切片 81）：changeBuffList / setDefend / defendBattle* / battleStart / battleFinish
// ---------------------------------------------------------------------------

use crate::battle::{mini_battle_start, resolve_stage, StandardBattleStartOutcome};

const STAGE_REWARD_DICT: &str = "StageRewardDict";
const PENDING_DEFEND: &str = "pendingDefend";
const PENDING_OFFENSE: &str = "pendingOffense";
const MILESTONE: &str = "milestone";
const DEFEND_STAGES: &str = "defendStages";
const ACTIVATED_BUFF: &str = "activatedBuff";
/// 开战瞬间的战备补给快照（写进 pendingOffense 标记与 WAL payload，永不下发）。
const BUFF_SNAPSHOT: &str = "buffSnapshot";
/// 勋章专用记录键：`dnExt.vecBreak.medalClear.<stageId>` = 首通时携带的补给快照。
const MEDAL_CLEAR: &str = "medalClear";

fn season_detail<'a>(package: &'a Package, activity_id: &str) -> Option<Record<'a>> {
    let root = package.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)?;
    let detail = root.table(ACTIVITY_DETAIL_FIELD)?;
    dict_entries(detail, VEC_BREAK_FIELD)
        .into_iter()
        .find(|(key, _)| key == activity_id)
        .map(|(_, value)| value)
}

/// 赛季可选战备补给 id 清单（BattleBuffDict 的键）。客户端 activatedBuff 的元素是这些
/// rune id，不是关卡 id：VecBreakV2SquadBuffItemModel 按 battleBuffDict 反查展示。
fn season_buff_ids(package: &Package, activity_id: &str) -> Vec<String> {
    let Some(detail) = season_detail(package, activity_id) else {
        return Vec::new();
    };
    dict_entries(detail, BATTLE_BUFF_FIELD)
        .into_iter()
        .map(|(key, _)| key)
        .collect()
}

fn basic_info_start(package: &Package, activity_id: &str) -> Option<i64> {
    package
        .record(ACTIVITY_TABLE, BASIC_INFO_CONTAINER, activity_id)
        .and_then(|basic| basic.i64("StartTime"))
}

/// 赛季键列表（按 StartTime 升序）。
pub fn season_keys(package: &Package) -> Vec<String> {
    let Some(root) = package.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS) else {
        return Vec::new();
    };
    let Some(detail) = root.table(ACTIVITY_DETAIL_FIELD) else {
        return Vec::new();
    };
    let mut seasons: Vec<(String, i64)> = dict_entries(detail, VEC_BREAK_FIELD)
        .into_iter()
        .map(|(key, _)| {
            let start = basic_info_start(package, &key).unwrap_or(0);
            (key, start)
        })
        .collect();
    seasons.sort_by(|left, right| left.1.cmp(&right.1).then(left.0.cmp(&right.0)));
    seasons.into_iter().map(|(key, _)| key).collect()
}

/// 当前赛季：StartTime 最大的赛季键。
pub fn current_season(package: &Package) -> Option<String> {
    season_keys(package).pop()
}

fn known_activity(package: Option<&Package>, activity_id: &str) -> bool {
    let Some(package) = package else {
        return false;
    };
    basic_info_start(package, activity_id).is_some()
        && season_detail(package, activity_id).is_some()
}

fn known_stage(package: Option<&Package>, stage_id: &str) -> bool {
    matches!(package, Some(package) if resolve_stage(package, stage_id).is_some())
}

/// 关卡里程碑奖励投影（数值缺失按 0，与参考实现 toCount 同口径）。
struct StageMilestone {
    complete: i64,
    normal: i64,
    limit: Option<(i64, i64, i64)>,
}

fn stage_milestone(package: Option<&Package>, activity_id: &str, stage_id: &str) -> StageMilestone {
    let empty = StageMilestone {
        complete: 0,
        normal: 0,
        limit: None,
    };
    let Some(package) = package else {
        return empty;
    };
    let Some(detail) = season_detail(package, activity_id) else {
        return empty;
    };
    let Some((_, reward)) = dict_entries(detail, STAGE_REWARD_DICT)
        .into_iter()
        .find(|(key, _)| key == stage_id)
    else {
        return empty;
    };
    let limit = reward.table("LimitReward").and_then(|value| {
        match (
            value.i64("StartTs"),
            value.i64("EndTs"),
            value.i64("RewardCnt"),
        ) {
            (Some(start), Some(end), Some(count)) if count > 0 => Some((start, end, count)),
            _ => None,
        }
    });
    StageMilestone {
        complete: reward.i64("CompleteRewardCnt").unwrap_or(0),
        normal: reward.i64("NormalRewardCnt").unwrap_or(0),
        limit,
    }
}

/// 里程碑增量：首通取 CompleteRewardCnt，否则 NormalRewardCnt；首通且限时奖励
/// 未领取且 now 落在 [StartTs, EndTs] 内时追加 RewardCnt。
fn milestone_gain(
    package: Option<&Package>,
    activity_id: &str,
    stage_id: &str,
    first_clear: bool,
    now: i64,
    limit_taken: bool,
) -> (i64, bool) {
    let reward = stage_milestone(package, activity_id, stage_id);
    let base = if first_clear {
        reward.complete
    } else {
        reward.normal
    };
    if !first_clear || limit_taken {
        return (base, false);
    }
    match reward.limit {
        Some((start, end, count)) if now >= start && now <= end => (base + count, true),
        _ => (base, false),
    }
}

fn season_default() -> Value {
    json!({
        ACTIVATED_BUFF: [],
        DEFEND_STAGES: {},
        MILESTONE: { "point": 0, "got": [] },
    })
}

fn read_season(state: &mut PlayerState, activity_id: &str) -> Value {
    state
        .get(&["activity", PLAYER_ACTIVITY_ROOT, activity_id])
        .unwrap_or_else(season_default)
}

fn write_season(
    state: &mut PlayerState,
    activity_id: &str,
    node: Value,
) -> Result<bool, RuleError> {
    Ok(state.set_value(&["activity", PLAYER_ACTIVITY_ROOT, activity_id], node)?)
}

fn milestone_point(node: &Value) -> i64 {
    node.get(MILESTONE)
        .and_then(|value| value.get("point"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn write_milestone(node: &mut Value, point: i64, best_show_ts: Option<i64>) {
    if !node.get(MILESTONE).map(Value::is_object).unwrap_or(false) {
        node[MILESTONE] = json!({ "point": point, "got": [] });
    }
    if let Some(map) = node.get_mut(MILESTONE).and_then(Value::as_object_mut) {
        map.insert("point".to_string(), json!(point));
        if let Some(ts) = best_show_ts {
            map.insert("bestShowTs".to_string(), json!(ts));
        }
    }
}

fn write_activated_buff(
    state: &mut PlayerState,
    activity_id: &str,
    buffs: &[String],
) -> Result<bool, RuleError> {
    let mut node = read_season(state, activity_id);
    node[ACTIVATED_BUFF] = json!(buffs);
    write_season(state, activity_id, node)
}

/// 当前赛季 activatedBuff 的快照，按 BattleBuffDict 白名单过滤。
///
/// defend_finish 的首通分支会把 stageId 误写进 activatedBuff（参考实现的错误建模，本切片
/// 不动写侧），过滤后保证勋章只看合法 rune；白名单缺失（无内容包）时返回空快照。
fn buff_snapshot(
    state: &mut PlayerState,
    package: Option<&Package>,
    activity_id: &str,
) -> Vec<String> {
    let allowed = package
        .map(|package| season_buff_ids(package, activity_id))
        .unwrap_or_default();
    let node = read_season(state, activity_id);
    node.get(ACTIVATED_BUFF)
        .and_then(Value::as_array)
        .map(|buffs| {
            buffs
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|id| allowed.iter().any(|known| known == id))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 记录「该关首通时携带的战备补给快照」，供勋章 ActVecBreakV2PassStageWithBuff 判定。
///
/// 落服务端私有分区 dnExt（永不下发）：`vecBreak.medalClear.<stageId>` = [rune...]。
/// 只写第一条（不覆盖、不回算），保证 WAL 重放与重复结算幂等。
fn record_medal_clear(
    state: &mut PlayerState,
    stage_id: &str,
    snapshot: &[String],
) -> Result<(), RuleError> {
    if stage_id.is_empty() || ext_get(state, &["vecBreak", MEDAL_CLEAR, stage_id]).is_some() {
        return Ok(());
    }
    ext_set(state, &["vecBreak", MEDAL_CLEAR, stage_id], json!(snapshot))?;
    Ok(())
}

/// 读勋章用的首通补给快照；无记录（未首通 / 旧档 / 非本路径通关）返回 None。
pub fn stored_medal_clear(state: &mut PlayerState, stage_id: &str) -> Option<Vec<String>> {
    match ext_get(state, &["vecBreak", MEDAL_CLEAR, stage_id]) {
        Some(Value::Array(items)) => Some(
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        ),
        _ => None,
    }
}

fn ensure_defend_entry<'a>(node: &'a mut Value, stage_id: &str) -> &'a mut Value {
    if !node
        .get(DEFEND_STAGES)
        .map(Value::is_object)
        .unwrap_or(false)
    {
        node[DEFEND_STAGES] = json!({});
    }
    let stages = node[DEFEND_STAGES]
        .as_object_mut()
        .expect("defend stages object");
    let entry = stages.entry(stage_id.to_string()).or_insert_with(|| {
        json!({
            "stageId": stage_id,
            "defendSquad": [],
            "recvTimeLimited": 0,
            "recvNormal": 0,
        })
    });
    if entry.get("stageId").is_none() {
        entry["stageId"] = json!(stage_id);
    }
    if entry.get("recvTimeLimited").is_none() {
        entry["recvTimeLimited"] = json!(0);
    }
    if entry.get("recvNormal").is_none() {
        entry["recvNormal"] = json!(0);
    }
    entry
}

fn write_defend_entry(
    state: &mut PlayerState,
    activity_id: &str,
    stage_id: &str,
    slots: &Value,
) -> Result<bool, RuleError> {
    let mut node = read_season(state, activity_id);
    let entry = ensure_defend_entry(&mut node, stage_id);
    entry["defendSquad"] = slots.clone();
    write_season(state, activity_id, node)
}

/// 驻防编队投影：squad.slots → [{charInstId, currentTmpl:null}]（参考实现同形）。
fn defend_squad_from_squad(squad: &Value) -> Value {
    let slots: Vec<Value> = squad
        .get("slots")
        .and_then(Value::as_array)
        .map(|slots| {
            slots
                .iter()
                .map(|slot| {
                    json!({
                        "charInstId": slot.get("charInstId").cloned().unwrap_or(Value::Null),
                        "currentTmpl": Value::Null,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Value::Array(slots)
}

fn put_marker(
    state: &mut PlayerState,
    activity_id: &str,
    key: &str,
    marker: Value,
) -> Result<(), RuleError> {
    // 战斗上下文是服务端私有状态：落 dnExt.vecBreak.<season>.<key>，不下发客户端。
    ext_set(state, &["vecBreak", activity_id, key], marker)?;
    Ok(())
}

fn marker_ts(marker: &Value) -> i64 {
    marker.get("ts").and_then(Value::as_i64).unwrap_or(0)
}

fn peek_marker(state: &mut PlayerState, key: &str) -> Option<(String, Value)> {
    let seasons = match ext_get(state, &["vecBreak"]) {
        Some(Value::Object(map)) => map,
        _ => return None,
    };
    let mut best: Option<(i64, String, Value)> = None;
    for (activity_id, node) in seasons {
        let Some(marker) = node.get(key).filter(|value| value.is_object()) else {
            continue;
        };
        let ts = marker_ts(marker);
        if best.as_ref().map_or(true, |(current, _, _)| ts > *current) {
            best = Some((ts, activity_id, marker.clone()));
        }
    }
    best.map(|(_, activity_id, marker)| (activity_id, marker))
}

/// 取出并删除战斗上下文标记（参考实现的进程内 ctx 落在这里的存档扩展键）。
fn take_marker(state: &mut PlayerState, key: &str) -> Result<Option<(String, Value)>, RuleError> {
    let Some((activity_id, marker)) = peek_marker(state, key) else {
        return Ok(None);
    };
    ext_remove(state, &["vecBreak", &activity_id, key])?;
    Ok(Some((activity_id, marker)))
}

/// 开战结果：outcome 之外带解析出的赛季与是否真落档（决定 WAL 记录）。
#[derive(Debug, Clone, Default)]
pub struct VecBreakStart {
    pub outcome: StandardBattleStartOutcome,
    pub activity_id: String,
    pub wrote: bool,
    /// 开战瞬间的 activatedBuff 快照（已按 BattleBuffDict 白名单过滤；驻防开战为空）。
    pub buff_snapshot: Vec<String>,
}

/// /activity/vecBreakV2/changeBuffList：校验赛季与战备补给后整表覆盖 activatedBuff。
///
/// 元素是 BattleBuffDict 的 rune id（第一百三十六切片修正：旧实现按 stage_table 关卡校验，
/// 会把客户端合法的 rune id 全部拒掉）。
pub fn change_buff(
    state: &mut PlayerState,
    package: Option<&Package>,
    activity_id: &str,
    buff_list: &[String],
) -> Result<bool, RuleError> {
    let activity_id = activity_id.trim();
    if !known_activity(package, activity_id) {
        return Err(RuleError::bad_request(format!("未知活动: {activity_id}")));
    }
    let allowed = package
        .map(|package| season_buff_ids(package, activity_id))
        .unwrap_or_default();
    for buff in buff_list {
        let id = buff.trim();
        if !allowed.iter().any(|known| known == id) {
            return Err(RuleError::bad_request(format!("未知战备补给: {buff}")));
        }
    }
    write_activated_buff(state, activity_id, buff_list)
}

/// /activity/vecBreakV2/setDefend：校验赛季与关卡后覆盖 defendStages[stageId].defendSquad。
pub fn set_defend(
    state: &mut PlayerState,
    package: Option<&Package>,
    activity_id: &str,
    stage_id: &str,
    squad_slots: &Value,
) -> Result<bool, RuleError> {
    let activity_id = activity_id.trim();
    if !known_activity(package, activity_id) {
        return Err(RuleError::bad_request(format!("未知活动: {activity_id}")));
    }
    let stage_id = stage_id.trim();
    if !known_stage(package, stage_id) {
        return Err(RuleError::bad_request(format!("未知关卡: {stage_id}")));
    }
    write_defend_entry(state, activity_id, stage_id, squad_slots)
}

/// /activity/vecBreakV2/defendBattleStart：标准战斗内核开战 + 驻防上下文标记。
pub fn defend_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    activity_id: &str,
    stage_id: &str,
    squad: &Value,
    battle_id: &str,
) -> Result<VecBreakStart, RuleError> {
    let activity_id = activity_id.trim();
    if !known_activity(package, activity_id) {
        return Err(RuleError::bad_request(format!("未知活动: {activity_id}")));
    }
    let stage_id = stage_id.trim();
    if !known_stage(package, stage_id) {
        return Err(RuleError::bad_request(format!("未知关卡: {stage_id}")));
    }
    let mini = mini_battle_start(
        state,
        package,
        now,
        Some(stage_id),
        &crate::battle::BattleStartOptions::default(),
        squad,
        battle_id,
    )?;
    let wrote = mini.wrote;
    if wrote {
        put_marker(
            state,
            activity_id,
            PENDING_DEFEND,
            json!({ "stageId": stage_id, "squad": squad, "ts": now }),
        )?;
    }
    Ok(VecBreakStart {
        outcome: mini.outcome,
        activity_id: activity_id.to_string(),
        wrote,
        buff_snapshot: Vec::new(),
    })
}

/// /activity/vecBreakV2/battleStart：赛季缺省取当前赛季，标准战斗内核开战 + 进攻上下文标记。
pub fn offense_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    activity_id: Option<&str>,
    stage_id: &str,
    squad: &Value,
    battle_id: &str,
) -> Result<VecBreakStart, RuleError> {
    let resolved = match activity_id.map(str::trim).filter(|value| !value.is_empty()) {
        Some(requested) => {
            if !known_activity(package, requested) {
                return Err(RuleError::bad_request(format!("未知活动: {requested}")));
            }
            requested.to_string()
        }
        None => package
            .and_then(current_season)
            .ok_or_else(|| RuleError::bad_request("矢量突破赛季数据缺失"))?,
    };
    let stage_id = stage_id.trim();
    if !known_stage(package, stage_id) {
        return Err(RuleError::bad_request(format!("未知关卡: {stage_id}")));
    }
    let mini = mini_battle_start(
        state,
        package,
        now,
        Some(stage_id),
        &crate::battle::BattleStartOptions::default(),
        squad,
        battle_id,
    )?;
    let wrote = mini.wrote;
    // 勋章快照在开战落档后立即取：客户端只在开战前设置 activatedBuff。
    let snapshot = if wrote {
        buff_snapshot(state, package, &resolved)
    } else {
        Vec::new()
    };
    if wrote {
        put_marker(
            state,
            &resolved,
            PENDING_OFFENSE,
            json!({ "stageId": stage_id, "buffSnapshot": &snapshot, "ts": now }),
        )?;
    }
    Ok(VecBreakStart {
        outcome: mini.outcome,
        activity_id: resolved,
        wrote,
        buff_snapshot: snapshot,
    })
}

/// defendBattleFinish 结果（applied=false = 无上下文，空响应）。
#[derive(Debug, Clone, Default)]
pub struct DefendFinishOutcome {
    pub applied: bool,
    pub activity_id: String,
    pub stage_id: String,
    pub first_clear: bool,
    pub defend_squad: Value,
    pub ms_before: i64,
    pub ms_after: i64,
    pub fin_ts: i64,
    pub gain: i64,
    pub time_limited: bool,
}

/// /activity/vecBreakV2/defendBattleFinish：不解密战报，只按驻防上下文推进里程碑。
pub fn defend_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<DefendFinishOutcome, RuleError> {
    let Some((activity_id, marker)) = take_marker(state, PENDING_DEFEND)? else {
        return Ok(DefendFinishOutcome {
            fin_ts: now,
            ..Default::default()
        });
    };
    let stage_id = marker
        .get("stageId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if stage_id.is_empty() {
        return Ok(DefendFinishOutcome {
            fin_ts: now,
            ..Default::default()
        });
    }
    let squad = marker.get("squad").cloned().unwrap_or_else(|| json!({}));
    let defend_squad = defend_squad_from_squad(&squad);
    let mut node = read_season(state, &activity_id);
    let entry = node
        .get(DEFEND_STAGES)
        .and_then(|value| value.get(stage_id.as_str()));
    let first_clear = entry.map(Value::is_object) != Some(true);
    let limit_taken = entry
        .and_then(|value| value.get("recvTimeLimited"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        != 0;
    let ms_before = milestone_point(&node);
    let (gain, time_limited) = milestone_gain(
        package,
        &activity_id,
        &stage_id,
        first_clear,
        now,
        limit_taken,
    );
    let ms_after = ms_before + gain;
    {
        let sid = stage_id.clone();
        let entry = ensure_defend_entry(&mut node, &sid);
        if first_clear {
            entry["defendSquad"] = defend_squad.clone();
        }
        if gain > 0 {
            entry["recvNormal"] = json!(1);
        }
        if time_limited {
            entry["recvTimeLimited"] = json!(1);
        }
    }
    if first_clear {
        let buffs: Vec<Value> = node
            .get(ACTIVATED_BUFF)
            .and_then(Value::as_array)
            .map(|buffs| {
                buffs
                    .iter()
                    .filter(|value| value.as_str() != Some(stage_id.as_str()))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mut buffs = buffs;
        buffs.push(json!(stage_id));
        node[ACTIVATED_BUFF] = Value::Array(buffs);
    }
    write_milestone(&mut node, ms_after, None);
    write_season(state, &activity_id, node)?;
    Ok(DefendFinishOutcome {
        applied: true,
        activity_id,
        stage_id,
        first_clear,
        defend_squad,
        ms_before,
        ms_after,
        fin_ts: now,
        gain,
        time_limited,
    })
}

/// 进攻结算上下文：优先取 pendingOffense 标记，否则回退最近一次开战凭证的关卡。
#[derive(Debug, Clone, Default)]
pub struct OffenseContext {
    pub activity_id: String,
    pub stage_id: String,
    pub prev_state: i64,
}

pub fn offense_context(
    state: &mut PlayerState,
    package: Option<&Package>,
) -> Result<OffenseContext, RuleError> {
    let (activity_id, stage_id) = match peek_marker(state, PENDING_OFFENSE) {
        Some((activity_id, marker)) => (
            activity_id,
            marker
                .get("stageId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
        ),
        None => {
            // 只认**未结算**的 pendingBattle 凭证：已结算凭证留档用于回放归属，
            // 不能作为再次结算的上下文（否则重复提交会反复累加里程碑）。
            let mut stage_id = String::new();
            if let Some(entry) = ext_get(state, &["battle", "pendingBattle"]) {
                let settled = entry
                    .get("settled")
                    .map(|value| value.as_bool() == Some(true) || value.as_i64() == Some(1))
                    .unwrap_or(false);
                if !settled {
                    stage_id = entry
                        .get("stageId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                }
            }
            let activity_id = package.and_then(current_season).unwrap_or_default();
            (activity_id, stage_id)
        }
    };
    let prev_state = if stage_id.is_empty() {
        0
    } else {
        state
            .get_i64(&["dungeon", "stages", stage_id.as_str(), "state"])
            .unwrap_or(0)
    };
    Ok(OffenseContext {
        activity_id,
        stage_id,
        prev_state,
    })
}

/// 进攻里程碑结果（msAfter = msBefore + gain）。
#[derive(Debug, Clone, Default)]
pub struct OffenseMilestone {
    pub activity_id: String,
    pub stage_id: String,
    pub ms_before: i64,
    pub ms_after: i64,
    pub gain: i64,
    pub best_show_ts: Option<i64>,
    /// 本场首通写入 dnExt 的补给快照（None = 非首通，未写）。
    pub medal_clear_snapshot: Option<Vec<String>>,
}

/// /activity/vecBreakV2/battleFinish：标准内核结算后按 prevState<2 记首通里程碑。
pub fn offense_milestone(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    context: &OffenseContext,
    first_clear: bool,
) -> Result<OffenseMilestone, RuleError> {
    let marker = take_marker(state, PENDING_OFFENSE)?;
    if context.activity_id.is_empty() || context.stage_id.is_empty() {
        // 无上下文（重复结算/凭证过期）：不判里程碑，但仍回报当前点数。
        let point = if context.activity_id.is_empty() {
            0
        } else {
            milestone_point(&read_season(state, &context.activity_id))
        };
        return Ok(OffenseMilestone {
            activity_id: context.activity_id.clone(),
            stage_id: context.stage_id.clone(),
            ms_before: point,
            ms_after: point,
            ..Default::default()
        });
    }
    // 勋章：首通时把开战瞬间的补给快照写进 dnExt（ActVecBreakV2PassStageWithBuff 判定用）。
    // 标记里的快照优先（开战时刻口径）；标记缺失时回退当前 activatedBuff。
    let medal_clear_snapshot = if first_clear {
        let snapshot = marker
            .as_ref()
            .and_then(|(_, marker)| marker.get(BUFF_SNAPSHOT))
            .and_then(Value::as_array)
            .map(|buffs| {
                buffs
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| buff_snapshot(state, package, &context.activity_id));
        record_medal_clear(state, &context.stage_id, &snapshot)?;
        Some(snapshot)
    } else {
        None
    };
    let mut node = read_season(state, &context.activity_id);
    let ms_before = milestone_point(&node);
    let (gain, _time_limited) = milestone_gain(
        package,
        &context.activity_id,
        &context.stage_id,
        context.prev_state < 2,
        now,
        false,
    );
    let ms_after = ms_before + gain;
    let best_show_ts = if gain > 0 { Some(now) } else { None };
    if gain > 0 {
        write_milestone(&mut node, ms_after, best_show_ts);
        write_season(state, &context.activity_id, node)?;
    }
    Ok(OffenseMilestone {
        activity_id: context.activity_id.clone(),
        stage_id: context.stage_id.clone(),
        ms_before,
        ms_after,
        gain,
        best_show_ts,
        medal_clear_snapshot,
    })
}

// ---- WAL 重放（不查静态表：判定与数值都在 payload 里）----

pub fn change_buff_replay(
    state: &mut PlayerState,
    activity_id: &str,
    buff_list: &[String],
) -> Result<(), RuleError> {
    write_activated_buff(state, activity_id, buff_list)?;
    Ok(())
}

pub fn set_defend_replay(
    state: &mut PlayerState,
    activity_id: &str,
    stage_id: &str,
    squad_slots: &Value,
) -> Result<(), RuleError> {
    write_defend_entry(state, activity_id, stage_id, squad_slots)?;
    Ok(())
}

/// 开战标记重放（kind = "defend" | "offense"）。
pub fn start_marker_replay(
    state: &mut PlayerState,
    activity_id: &str,
    kind: &str,
    stage_id: &str,
    squad: Option<&Value>,
    buff_snapshot: Option<&[String]>,
    now: i64,
) -> Result<(), RuleError> {
    let key = if kind == "defend" {
        PENDING_DEFEND
    } else {
        PENDING_OFFENSE
    };
    let mut marker = match squad {
        Some(squad) => json!({ "stageId": stage_id, "squad": squad, "ts": now }),
        None => json!({ "stageId": stage_id, "ts": now }),
    };
    if let (Some(snapshot), Some(map)) = (buff_snapshot, marker.as_object_mut()) {
        map.insert(BUFF_SNAPSHOT.to_string(), json!(snapshot));
    }
    put_marker(state, activity_id, key, marker)
}

pub fn defend_finish_replay(
    state: &mut PlayerState,
    activity_id: &str,
    stage_id: &str,
    first_clear: bool,
    defend_squad: &Value,
    gain: i64,
    time_limited: bool,
    ms_after: i64,
) -> Result<(), RuleError> {
    take_marker(state, PENDING_DEFEND)?;
    let mut node = read_season(state, activity_id);
    let sid = stage_id.to_string();
    let entry = ensure_defend_entry(&mut node, &sid);
    if first_clear {
        entry["defendSquad"] = defend_squad.clone();
    }
    if gain > 0 {
        entry["recvNormal"] = json!(1);
    }
    if time_limited {
        entry["recvTimeLimited"] = json!(1);
    }
    if first_clear {
        let mut buffs: Vec<Value> = node
            .get(ACTIVATED_BUFF)
            .and_then(Value::as_array)
            .map(|buffs| {
                buffs
                    .iter()
                    .filter(|value| value.as_str() != Some(stage_id))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        buffs.push(json!(stage_id));
        node[ACTIVATED_BUFF] = Value::Array(buffs);
    }
    write_milestone(&mut node, ms_after, None);
    write_season(state, activity_id, node)?;
    Ok(())
}

pub fn offense_milestone_replay(
    state: &mut PlayerState,
    activity_id: &str,
    stage_id: &str,
    first_clear: bool,
    buff_snapshot: Option<&[String]>,
    gain: i64,
    ms_after: i64,
    best_show_ts: Option<i64>,
) -> Result<(), RuleError> {
    take_marker(state, PENDING_OFFENSE)?;
    // 首通快照记录必须先于 gain 短路：里程碑 +0 的首通同样要落勋章判定数据。
    if first_clear && !activity_id.is_empty() {
        if let Some(snapshot) = buff_snapshot {
            record_medal_clear(state, stage_id, snapshot)?;
        }
    }
    if activity_id.is_empty() || gain <= 0 {
        return Ok(());
    }
    let mut node = read_season(state, activity_id);
    write_milestone(&mut node, ms_after, best_show_ts);
    write_season(state, activity_id, node)?;
    Ok(())
}
