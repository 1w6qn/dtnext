use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::reward::{item_type_name, RewardBundle};
use crate::tables::{DATA_UNLOCK_TYPE_ENUM, HANDBOOK_STAGE_CONTAINER, HANDBOOK_TABLE};
use crate::RuleError;

mod unlock;
pub use unlock::UnlockIndex;

pub const STAGE_TABLE: &str = "stage_table";
pub const STAGES_CONTAINER: &str = "Stages";
pub const MILESTONE_CONTAINER: &str = "SixStarMilestoneInfo";
pub const STAGE_VALID_INFO_CONTAINER: &str = "StageValidInfo";

pub const DUNGEON: &str = "dungeon";

/// 客户端 PlayerStageState 只有 UNLOCKED(0)、PLAYED(1)、PASS(2)、COMPLETE(3)。
pub const FAIL_STATE: i64 = 1;
pub const COMPLETE_STATE: i64 = 3;
const FIRST_CLEAR_DROP_TYPES: [i64; 2] = [1, 8];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StandardBattleStage {
    pub stage_id: String,
    pub zone_id: String,
    pub ap_cost: i64,
    pub ap_fail_return: i64,
    pub exp_gain: i64,
    pub gold_gain: i64,
    pub pass_favor: i64,
    pub complete_favor: i64,
    pub practice_ticket_cost: i64,
    /// 推荐战力（`StageData.DangerLevel`，如 "精英2 LV.30"；"-" 表示无提示）。
    pub danger_level: String,
    pub first_rewards: Vec<RewardBundle>,
    pub drop_entries: Vec<StageDropEntry>,
    pub unlock_conditions: Vec<(String, i64)>,
}

/// DisplayDetailRewards 不含数量，实际数量和命中概率由战斗结算决定。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StageDropEntry {
    pub drop_type: i64,
    pub occ_percent: i64,
    pub item_id: String,
    pub item_type: String,
}

/// 悖论模拟关卡只在 HandbookStageData 中收录，进度存入 troop.addon.<charId>.stage。
#[derive(Debug, Clone, Default)]
pub struct ParadoxMeta {
    pub char_id: String,
    pub stage_id: String,
    pub zone_id: String,
    pub level_id: String,
    pub rewards: Vec<RewardBundle>,
    pub unlock_phase: i64,
    pub unlock_level: i64,
    pub unlock_ts: i64,
}

impl StandardBattleStage {
    /// 剿灭关卡的 StageType 常为空。
    pub fn is_campaign(&self) -> bool {
        self.stage_id.starts_with("camp_") || self.zone_id.starts_with("camp")
    }
}

/// 按活动配置顺序逐个判断，后续关卡可见前面刚写入的记录。
pub fn unlock_activity_stages<'a>(
    state: &mut PlayerState,
    stage_ids: impl IntoIterator<Item = &'a str>,
    mut stage_open: impl FnMut(&mut PlayerState, &str) -> bool,
) -> Result<Vec<String>, RuleError> {
    let mut unlocked = Vec::new();
    for id in stage_ids {
        if state
            .get(&[DUNGEON, "stages", id])
            .is_none_or(|value| value.is_null())
            && stage_open(state, id)
        {
            state.seed_dungeon_stage(id)?;
            unlocked.push(id.to_owned());
        }
    }
    Ok(unlocked)
}

pub const UNLOCK_RANK_ENUM: &str = "enum__Torappu_PlayerBattleRank";

/// PlayerBattleRank 与关卡 state 同尺度，PRTS 的 1-2 前置为二星通关 1-1，对应 PASS(2)。
fn required_state(package: &Package, complete_state: i64) -> Option<i64> {
    match package.enum_name(UNLOCK_RANK_ENUM, complete_state) {
        Some("PASS") | Some("COMPLETE") => Some(complete_state),
        Some(_) => None,
        None => (complete_state > 0).then_some(complete_state),
    }
}

pub fn stage_conditions_satisfied(state: &mut PlayerState, conditions: &[(String, i64)]) -> bool {
    conditions.iter().all(|(stage_id, need)| {
        *need <= 0
            || state
                .get_i64(&[DUNGEON, "stages", stage_id, "state"])
                .unwrap_or(0)
                >= *need
    })
}

pub fn prerequisites<'a>(
    package: &'a Package,
    record: &Record<'a>,
) -> impl Iterator<Item = (&'a str, i64)> + 'a {
    record.list("UnlockCondition").into_iter().flat_map(move |list| {
        (0..list.len()).filter_map(move |position| {
            let entry = list.table(position)?;
            let stage = entry.str("StageId").filter(|id| !id.trim().is_empty())?;
            let need = required_state(package, entry.i64("CompleteState").unwrap_or(0))?;
            Some((stage, need))
        })
    })
}

pub fn has_milestone_access(state: &mut PlayerState, package: &Package, group: &str, stage: &str) -> bool {
    let required = package
        .record(STAGE_TABLE, MILESTONE_CONTAINER, group)
        .and_then(|row| row.list("MilestoneDataList"))
        .and_then(|list| {
            (0..list.len())
                .filter_map(|index| list.table(index))
                .find(|row| row.str("UnlockStageId") == Some(stage))
        })
        .and_then(|row| row.i64("NodePoint"));
    required.is_none_or(|points| {
        state
            .get_i64(&["dungeon", "sixStar", "groups", group, "point"])
            .unwrap_or(0)
            >= points
    })
}

pub fn paradox_meta(package: &Package, stage_id: &str) -> Option<ParadoxMeta> {
    let wanted = stage_id.trim();
    if wanted.is_empty() || !is_paradox_stage(package, wanted) {
        return None;
    }
    let keys = package.keys(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER)?;
    for key in keys {
        let Some(record) = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, &key) else {
            continue;
        };
        if record.str("StageId") != Some(wanted) {
            continue;
        }
        let mut rewards = Vec::new();
        if let Some(list) = record.list("RewardItem") {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let bundle = RewardBundle::new(
                    entry.str("Id").unwrap_or(""),
                    entry.i64("Count").unwrap_or(0),
                    item_type_name(package, entry.i64("Type").unwrap_or(0)),
                );
                if !bundle.id.is_empty() && bundle.count > 0 {
                    rewards.push(bundle);
                }
            }
        }
        // 开战只校验 AWAKE，FAVOR 等条件留给密录解锁。
        let (mut unlock_phase, mut unlock_level) = (0, 0);
        if let Some(params) = record.list("UnlockParam") {
            for index in 0..params.len() {
                let Some(param) = params.table(index) else {
                    continue;
                };
                let unlock_type = package
                    .enum_name(DATA_UNLOCK_TYPE_ENUM, param.i64("UnlockType").unwrap_or(0))
                    .unwrap_or("NONE");
                if unlock_type != "AWAKE" {
                    continue;
                }
                unlock_phase = param
                    .str("UnlockParam1")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
                unlock_level = param
                    .str("UnlockParam2")
                    .and_then(|text| text.trim().parse::<i64>().ok())
                    .unwrap_or(0);
            }
        }
        return Some(ParadoxMeta {
            char_id: record.str("CharId").unwrap_or(&key).to_string(),
            stage_id: wanted.to_string(),
            zone_id: record.str("ZoneId").unwrap_or("").to_string(),
            level_id: record.str("LevelId").unwrap_or("").to_string(),
            rewards,
            unlock_phase,
            unlock_level,
            unlock_ts: record.i64("StageGetTime").unwrap_or(0),
        });
    }
    None
}

pub fn is_paradox_stage(package: &Package, id: &str) -> bool {
    struct ParadoxStages(std::collections::HashSet<String>);
    let stages = package.cached_projection(|| {
        let keys = package
            .keys(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER)
            .unwrap_or_default();
        ParadoxStages(
            keys.into_iter()
                .filter_map(|key| {
                    let row = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, &key)?;
                    Some(row.str("StageId")?.to_owned())
                })
                .collect(),
        )
    });
    stages.0.contains(id)
}

pub fn resolve_stage(package: &Package, stage_id: &str) -> Option<StandardBattleStage> {
    match package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id) {
        Some(row) => Some(stage_from_record(
            package,
            stage_id,
            &row,
            row.table("StageDropInfo"),
        )),
        None => paradox_stage(package, stage_id),
    }
}

pub fn paradox_stage(package: &Package, stage_id: &str) -> Option<StandardBattleStage> {
    let meta = paradox_meta(package, stage_id)?;
    Some(StandardBattleStage {
        stage_id: meta.stage_id,
        zone_id: meta.zone_id,
        ap_cost: 0,
        ap_fail_return: 0,
        exp_gain: 0,
        gold_gain: 0,
        pass_favor: 0,
        complete_favor: 0,
        practice_ticket_cost: 0,
        danger_level: String::new(),
        first_rewards: Vec::new(),
        drop_entries: Vec::new(),
        unlock_conditions: Vec::new(),
    })
}

/// 掉落表由调用方选定，可与关卡的费用和前置条件来自不同期次。
pub fn stage_from_record(
    package: &Package,
    stage_id: &str,
    record: &Record<'_>,
    drop_info: Option<Record<'_>>,
) -> StandardBattleStage {
    let stage_id = record.str("StageId").unwrap_or(stage_id).to_string();
    let zone_id = record.str("ZoneId").unwrap_or("").to_string();
    let ap_cost = record.i64("ApCost").unwrap_or(0).max(0);
    let ap_fail_return = record.i64("ApFailReturn").unwrap_or(ap_cost).max(0);
    let exp_gain = record.i64("ExpGain").unwrap_or(0).max(0);
    let gold_gain = record.i64("GoldGain").unwrap_or(0).max(0);
    let pass_favor = record.i64("PassFavor").unwrap_or(ap_cost).max(0);
    let complete_favor = record.i64("CompleteFavor").unwrap_or(ap_cost).max(0);
    let practice_ticket_cost = record.i64("PracticeTicketCost").unwrap_or(1).max(0);
    let danger_level = record.str("DangerLevel").unwrap_or("").to_string();
    let mut first_rewards = Vec::new();
    let mut drop_entries = Vec::new();
    if let Some(drop_info) = drop_info {
        if let Some(list) = drop_info.list("DisplayDetailRewards") {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let drop_type = entry.i64("DropType").unwrap_or(0);
                let item_id = entry.str("Id").unwrap_or("").to_string();
                if item_id.is_empty() {
                    continue;
                }
                let item_type = item_type_name(package, entry.i64("Type").unwrap_or(0));
                if FIRST_CLEAR_DROP_TYPES.contains(&drop_type) {
                    first_rewards.push(RewardBundle::new(item_id, 1, item_type));
                    continue;
                }
                if matches!(drop_type, 2 | 3 | 4) {
                    drop_entries.push(StageDropEntry {
                        drop_type,
                        // FlatBuffers 省略默认枚举值 0 ⇒ 字段缺失即 ALWAYS。
                        occ_percent: entry.i64("OccPercent").unwrap_or(0),
                        item_id,
                        item_type,
                    });
                }
            }
        }
    }
    let unlock_conditions = prerequisites(package, record)
        .map(|(stage, need)| (stage.to_owned(), need))
        .collect();
    StandardBattleStage {
        stage_id,
        zone_id,
        ap_cost,
        ap_fail_return,
        exp_gain,
        gold_gain,
        pass_favor,
        complete_favor,
        practice_ticket_cost,
        danger_level,
        first_rewards,
        drop_entries,
        unlock_conditions,
    }
}

pub fn write_dex_enemy(
    state: &mut PlayerState,
    stage_id: &str,
    enemies: Vec<Value>,
) -> Result<(), RuleError> {
    let mut dex = match state.get(&["dexNav"]) {
        Some(value) if value.is_object() => value,
        _ => json!({}),
    };
    let dex_map = dex.as_object_mut().expect("dex object");
    if !dex_map.get("enemy").map(Value::is_object).unwrap_or(false) {
        dex_map.insert("enemy".to_string(), json!({ "enemies": {}, "stage": {} }));
    }
    let enemy = dex_map
        .get_mut("enemy")
        .and_then(Value::as_object_mut)
        .expect("enemy object");
    if !enemy.get("stage").map(Value::is_object).unwrap_or(false) {
        enemy.insert("stage".to_string(), json!({}));
    }
    let stages = enemy
        .get_mut("stage")
        .and_then(Value::as_object_mut)
        .expect("enemy stage object");
    stages.insert(stage_id.to_string(), Value::Array(enemies));
    state.set_value(&["dexNav"], dex)?;
    Ok(())
}
