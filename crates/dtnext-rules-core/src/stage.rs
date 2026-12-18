//! 关卡配置、前置条件和关卡解锁。限时期次与玩家准入由玩法层选择。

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

/// 关卡 state：1 = 已尝试/失败过，2 = 通关（二星），3 = 三星通关（真实存档实证）。
///
/// 与客户端 `Torappu.PlayerStageState` 枚举一一对应：UNLOCKED=0 / PLAYED=1 / PASS=2 /
/// COMPLETE=3（CS 反编译只有 4 个成员，不存在 4）。参考实现里「completeState==4」的分支
/// 没有任何枚举/数据依据，本仓不落 4。
pub const FAIL_STATE: i64 = 1;
pub const COMPLETE_STATE: i64 = 3;
/// 首通奖励的掉落类型（DisplayDetailRewards.DropType）。
const FIRST_CLEAR_DROP_TYPES: [i64; 2] = [1, 8];

/// 关卡静态配置的窄视图。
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
    /// 普通/特殊/额外掉落（DisplayDetailRewards 的 DropType 2/3/4；首通 dt1/8 见 first_rewards）。
    pub drop_entries: Vec<StageDropEntry>,
    /// 关卡解锁条件（StageData.UnlockCondition：{StageId, CompleteState} 列表）：
    /// 要求 dungeon.stages[stageId].state >= completeState 才能开战。
    pub unlock_conditions: Vec<(String, i64)>,
}

/// DisplayDetailRewards 的一条可结算掉落（DropType NORMAL/SPECIAL/ADDITIONAL）。
///
/// 内容包只给 Type/Id/DropType/OccPercent 四个字段，不提供数量。
/// 命中概率与活动数量修正由战斗结算决定。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StageDropEntry {
    pub drop_type: i64,
    pub occ_percent: i64,
    pub item_id: String,
    pub item_type: String,
}

/// 干员密录（悖论模拟）关卡的手册元数据。
///
/// `mem_` 前缀关卡不在 `stage_table.Stages`，只在
/// `handbook_info_table.HandbookStageData` 里收录；结算时手册还提供首通奖励
/// （`RewardItem`，如 4003 合成玉 200）与进度落点（`troop.addon.<charId>.stage`）。
#[derive(Debug, Clone, Default)]
pub struct ParadoxMeta {
    pub char_id: String,
    pub stage_id: String,
    pub zone_id: String,
    pub level_id: String,
    pub rewards: Vec<RewardBundle>,
    /// 手册解锁条件 `UnlockParam[AWAKE].UnlockParam1`（精英化阶段；0 = 无此条件）。
    pub unlock_phase: i64,
    /// 手册解锁条件 `UnlockParam[AWAKE].UnlockParam2`（等级）。
    pub unlock_level: i64,
    /// `StageGetTime`：手册关卡开放时间戳（0 = 不限制）。
    pub unlock_ts: i64,
}

impl StandardBattleStage {
    /// 剿灭关判定：关卡 id 或区域 id 以 camp 开头（StageType 字段常为 null，不依赖它）。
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

/// 关卡解锁条件完成度枚举名（StageData.UnlockCondition[].CompleteState）。
pub const UNLOCK_RANK_ENUM: &str = "enum__Torappu_PlayerBattleRank";

/// 解锁条件 → 前置关卡存档 state 下限。
///
/// 枚举 `PlayerBattleRank` = FAIL(1)/PASS(2)/COMPLETE(3)，与关卡 state 同尺度
/// （1 = 失败过、2 = 二星通关、3 = 三星通关）⇒ 下限就是枚举值本身。PRTS 佐证：1-2 的
/// 解锁条件写作「2星通关 1-1」，对应数据里前置条件 PASS(2)。参考实现 requiredStateOf
/// 把 PASS→1、COMPLETE→2 是错的（它用官服满配存档「1662/1662 零违约」反推，但满配存档
/// 的前置关卡 state 全是 3，任何 ≤3 的映射都零违约，验证不具备区分度）；FAIL/ERR_ZERO
/// 不参与判定，宁放过不误伤。
fn required_state(package: &Package, complete_state: i64) -> Option<i64> {
    match package.enum_name(UNLOCK_RANK_ENUM, complete_state) {
        Some("PASS") | Some("COMPLETE") => Some(complete_state),
        Some(_) => None,
        None => (complete_state > 0).then_some(complete_state),
    }
}

/// 剧情结算与战斗开局共用前置条件，避免剧情入口绕过同一条解锁链。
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

/// 在 handbook_info_table.HandbookStageData 里按 StageId 反查悖论模拟关卡元数据。
///
/// 手册按 charId 存储，先用 StageId 索引排除普通关卡，命中后按原表顺序取第一条。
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
        // 开战条件：`HandbookStageData.UnlockParam` 里只有 AWAKE 会在开战时校验
        // （精英化阶段 / 等级），其余类型（FAVOR 等）留给密录故事解锁。数据实测 2.7.71
        // 316 关全部恰一条 AWAKE；缺配置时保持 0/0 = 不额外限制（与旧行为一致）。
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

/// 从内容包解析一关的配置（关卡不在 StageTable → None）。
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
    // 悖论模拟（干员密录 mem_ 关卡）：不进 StageTable，按 handbook 元数据构造
    // 零理智/零经验/零金币、无前置、无掉落的可结算关卡片段。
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

/// 普通战斗与 BOSS_RUSH 共用的关卡敌情记录。调用方决定哪些遭遇可以写入。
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
