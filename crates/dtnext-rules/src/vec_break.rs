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

use crate::RuleError;

const ACTIVITY_TABLE: &str = "activity_table";
const ACTIVITY_CLASS: &str = "clz_Torappu_ActivityTable";
const ACTIVITY_DETAIL_FIELD: &str = "Activity";
const VEC_BREAK_FIELD: &str = "TypeActVecBreakV2Data";
const BASIC_INFO_CONTAINER: &str = "BasicInfo";
const OFFENSE_FIELD: &str = "OffenseStageDict";
const HARD_FIELD: &str = "HardStageDict";
const DEFENSE_FIELD: &str = "DefenseBasicDict";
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
        stage_info.insert(stage_id.clone(), json!({ "stageId": stage_id, "state": value }));
    }
    for stage_id in config.hard.iter().chain(config.defense.iter()) {
        let value = stage_state(state, stage_id);
        stage_info.insert(stage_id.clone(), json!({ "stageId": stage_id, "state": value }));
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
    let player_season = state.get(&["activity", PLAYER_ACTIVITY_ROOT, config.activity_id.as_str()]);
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
