pub use dtnext_data::tables::{STAGE_TABLE, STAGES_CONTAINER, STAGE_VALID_INFO_CONTAINER};
use crate::activity::stage_state;
use crate::prelude::*;
use crate::reward::{RewardBundle, ITEM_TYPE_ENUM};
use crate::tables::{DATA_UNLOCK_TYPE_ENUM, HANDBOOK_STAGE_CONTAINER, HANDBOOK_TABLE};

mod unlock {
    use super::{prerequisites, STAGES_CONTAINER, STAGE_TABLE};
    use crate::prelude::*;
    use std::collections::HashMap;
    use std::sync::Arc;

    pub struct UnlockIndex {
        ids: Vec<String>,
        /// 每关的解锁前置（空 = 无条件关卡）；已按 required_state 换算成 state 下限。
        conditions: Vec<Vec<(String, i64)>>,
        dependents: HashMap<String, Vec<usize>>,
        /// 仅官方给定正 SlProgress 的关卡参与主线排序；零值不推测为某个普通难度节点。
        progress_by_stage: HashMap<String, i64>,
        /// 同一序号可能有多条记录，必须保留歧义而不能按字典遍历顺序选一条。
        stages_by_progress: HashMap<i64, Vec<usize>>,
    }

    impl UnlockIndex {
        pub fn load(package: &Package) -> Arc<Self> {
            package.cached_projection(|| build_unlock_index(package))
        }

        /// 仅查本次结算关卡的直接后继，不把所有无前置的活动关一次性写进存档。
        pub fn dependents(&self, anchor: &str) -> impl Iterator<Item = (&str, &[(String, i64)])> {
            self.dependents
                .get(anchor)
                .into_iter()
                .flatten()
                .map(|&i| (self.ids[i].as_str(), self.conditions[i].as_slice()))
        }

        /// 未知或更靠后的主线指针保持原样。序号重复或跳号时不推测下一关。
        pub fn next_main_stage(
            &self,
            cleared: &str,
            current: &str,
        ) -> Option<(&str, &[(String, i64)])> {
            let progress = *self.progress_by_stage.get(cleared)?;
            if !current.is_empty() && *self.progress_by_stage.get(current)? > progress {
                return None;
            }
            let [position] = self
                .stages_by_progress
                .get(&progress.checked_add(1)?)?
                .as_slice()
            else {
                return None;
            };
            Some((&self.ids[*position], &self.conditions[*position]))
        }
    }

    fn build_unlock_index(package: &Package) -> UnlockIndex {
        let mut index = UnlockIndex {
            ids: Vec::new(),
            conditions: Vec::new(),
            dependents: HashMap::new(),
            progress_by_stage: HashMap::new(),
            stages_by_progress: HashMap::new(),
        };
        let Some(rows) = package.record_entries(STAGE_TABLE, STAGES_CONTAINER) else { return index };
        for (key, row) in rows {
            let Some(record) = row else { continue };
            let Some(conditions) = prerequisites(package, &record) else { continue };
            let conditions: Vec<_> = conditions
                .map(|(stage, need)| (stage.trim().to_owned(), need))
                .collect();
            let position = index.ids.len();
            if let Some(progress) = record.i64("SlProgress").filter(|&n| n > 0) {
                index.progress_by_stage.insert(key.to_owned(), progress);
                index
                    .stages_by_progress
                    .entry(progress)
                    .or_default()
                    .push(position);
            }
            for (prerequisite, _) in &conditions {
                index
                    .dependents
                    .entry(prerequisite.clone())
                    .or_default()
                    .push(position);
            }
            index.ids.push(key.to_owned());
            index.conditions.push(conditions);
        }
        index
    }
}
pub use unlock::UnlockIndex;

pub const MILESTONE_CONTAINER: &str = "SixStarMilestoneInfo";

pub const DUNGEON: &str = "dungeon";

/// 客户端 PlayerStageState 只有 UNLOCKED(0)、PLAYED(1)、PASS(2)、COMPLETE(3)。
pub const FAIL_STATE: i64 = 1;
pub const PASS_STATE: i64 = 2;
pub const COMPLETE_STATE: i64 = 3;
const ONCE_DROP: i64 = 1;
const COMPLETE_DROP: i64 = 8;

pub const fn rank_passed(rank: i64) -> bool {
    rank >= PASS_STATE
}

pub fn mainline_open_time(package: &Package, stage: Record<'_>) -> Option<i64> {
    let zone = stage.str("ZoneId").filter(|id| id.starts_with("main_"))?;
    package.root(dtnext_data::tables::ZONE_TABLE)?
        .dict_record("MainlineAdditionInfo", zone)?
        .i64("ZoneOpenTime").filter(|&start| start > 0)
}

pub fn zone_with_type<'a>(package: &'a Package, id: &str) -> Option<(&'a str, Record<'a>)> {
    let row = package.record(dtnext_data::tables::ZONE_TABLE, "Zones", id)?;
    Some((row.enum_name("Type", "enum__Torappu_ZoneType")?, row))
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StandardBattleStage {
    pub stage_id: String,
    pub zone_id: String,
    pub campaign: bool,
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
    pub first_pass_rewards: Vec<RewardBundle>,
    pub pass_drops: NativeDropGroups,
    pub complete_drops: NativeDropGroups,
    pub drop_entries: Vec<StageDropEntry>,
    pub unlock_conditions: Vec<(String, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NativeDropGroups {
    #[default]
    Absent,
    Malformed,
    Weighted(Vec<Vec<(u64, i64, Option<RewardBundle>)>>),
}

impl NativeDropGroups {
    fn read(package: &Package, info: Option<Record<'_>>, key: &str) -> Self {
        let Some(info) = info.filter(|r| r.has(key)) else {
            return Self::Absent;
        };
        let Some(rows) = info.record_lists(key) else {
            return Self::Malformed;
        };
        if rows.is_empty() {
            return Self::Absent;
        }
        let parse = || -> Option<_> {
            let mut groups = Vec::with_capacity(rows.len());
            for row in &rows {
                let mut choices = Vec::new();
                let mut total = 0u64;
                for r in row {
                    let weight = u64::try_from(r.i64("Weight")?).ok()?;
                    if weight == 0 {
                        continue;
                    }
                    total = total.checked_add(weight)?;
                    let ty = r.enum_value("DropType")?;
                    let bundle = if r.nonempty_str("Id").is_none()
                        && r.i64("Count")? == 0
                        && r.enum_name("Type", ITEM_TYPE_ENUM) == Some("NONE")
                    {
                        None
                    } else {
                        if !matches!(ty, 2 | 3 | 4 | 7 | 9) {
                            return None;
                        }
                        Some(RewardBundle::try_from_record(package, *r, |s| !s.is_empty()).ok()?)
                    };
                    choices.push((total, ty, bundle));
                }
                if choices.is_empty() {
                    return None;
                }
                groups.push(choices);
            }
            Some(groups)
        };
        parse().map(Self::Weighted).unwrap_or(Self::Malformed)
    }
}

/// DisplayDetailRewards 不含数量，实际数量和命中概率由战斗结算决定。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StageDropEntry {
    pub drop_type: i64,
    pub occ_percent: i64,
    pub item_id: String,
    pub item_type: String,
}

impl StageDropEntry {
    pub fn from_display(row: Record<'_>) -> Option<Self> {
        let drop_type = row.enum_value("DropType")?;
        if !matches!(drop_type, 2 | 3 | 4 | 7 | 9) {
            return None;
        }
        Some(Self {
            drop_type,
            occ_percent: row.enum_value("OccPercent")?,
            item_id: row.nonempty_str("Id")?.to_owned(),
            item_type: row.enum_name("Type", ITEM_TYPE_ENUM)?.to_owned(),
        })
    }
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
    pub fn is_campaign(&self) -> bool {
        self.campaign
    }
}

/// 按活动配置顺序逐个判断，后续关卡可见前面刚写入的记录。
pub fn unlock_activity_stages<'a>(
    state: &mut PlayerState,
    stage_ids: impl IntoIterator<Item = &'a str>,
    mut stage_open: impl FnMut(&mut PlayerState, &str) -> bool,
) -> RuleResult<Vec<String>> {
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

pub const UNLOCK_RANK_ENUM: &str = dtnext_data::enums::PLAYER_BATTLE_RANK;

/// PlayerBattleRank 与关卡 state 同尺度，PRTS 的 1-2 前置为二星通关 1-1，对应 PASS(2)。
pub(crate) fn required_state(package: &Package, condition: &Record<'_>) -> Option<i64> {
    let rank = condition.enum_value("CompleteState")?;
    match package.enum_name(UNLOCK_RANK_ENUM, rank)? {
        "PASS" | "COMPLETE" => Some(rank),
        "FAIL" => Some(0),
        _ => None,
    }
}

pub fn stage_conditions_satisfied(state: &mut PlayerState, conditions: &[(String, i64)]) -> bool {
    conditions
        .iter()
        .all(|(stage_id, need)| *need <= 0 || stage_state(state, stage_id) >= *need)
}

pub fn prerequisites<'a>(
    package: &'a Package,
    record: &Record<'a>,
) -> Option<impl Iterator<Item = (&'a str, i64)> + 'a> {
    let list = record.table_list_or_empty("UnlockCondition")?;
    let mut conditions = Vec::with_capacity(list.len());
    for index in 0..list.len() {
        let entry = list.table(index)?;
        let stage = entry.str("StageId").filter(|id| !id.trim().is_empty())?;
        let need = required_state(package, &entry)?;
        if need > 0 {
            conditions.push((stage, need));
        }
    }
    Some(conditions.into_iter())
}

pub fn has_milestone_access(
    state: &mut PlayerState,
    package: &Package,
    group: &str,
    stage: &str,
) -> bool {
    let required = package
        .record(STAGE_TABLE, MILESTONE_CONTAINER, group)
        .and_then(|row| row.list("MilestoneDataList"))
        .and_then(|list| {
            list.records()
                .find(|row| row.str("UnlockStageId") == Some(stage))
        })
        .and_then(|row| row.i64("NodePoint"));
    required.is_none_or(|points| {
        state.get_i64_or_zero(&["dungeon", "sixStar", "groups", group, "point"]) >= points
    })
}

/// HandbookStageData 以 CharId 为键。关卡归属不唯一时不向任一干员写入进度。
pub struct ParadoxStages(std::collections::BTreeMap<String, Option<String>>);

impl ParadoxStages {
    pub fn load(package: &Package) -> std::sync::Arc<Self> {
        package.cached_projection(|| {
            let mut owners = std::collections::BTreeMap::new();
            for (owner, record) in package.records(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER) {
                let Some(stage) = record.nonempty_str("StageId") else { continue };
                owners.entry(stage.to_owned())
                    .and_modify(|owner| *owner = None)
                    .or_insert_with(|| Some(owner.to_owned()));
            }
            Self(owners)
        })
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().filter_map(|(stage, owner)| Some((stage.as_str(), owner.as_deref()?)))
    }

    fn owner(&self, stage: &str) -> Option<&str> {
        self.0.get(stage)?.as_deref()
    }
}

pub fn paradox_meta(package: &Package, stage_id: &str) -> Option<ParadoxMeta> {
    let stage = stage_id.trim();
    let stages = ParadoxStages::load(package);
    let owner = stages.owner(stage)?;
    let record = package.record(HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER, owner)?;
    let rewards = match record.list("RewardItem") {
        Some(items) => RewardBundle::try_from_list(package, items).ok()?,
        None => Vec::new(),
    };
    // 开战只校验 AWAKE，FAVOR 等条件留给密录解锁。
    let (mut unlock_phase, mut unlock_level) = (0, 0);
    for param in record.records("UnlockParam") {
        if param.enum_name("UnlockType", DATA_UNLOCK_TYPE_ENUM)? == "AWAKE" {
            unlock_phase = param.str("UnlockParam1")?.trim().parse().ok()?;
            unlock_level = param.str("UnlockParam2")?.trim().parse().ok()?;
        }
    }
    Some(ParadoxMeta {
        char_id: owner.to_owned(),
        stage_id: stage.to_owned(),
        zone_id: record.str("ZoneId").unwrap_or_default().to_owned(),
        level_id: record.str("LevelId").unwrap_or_default().to_owned(),
        rewards,
        unlock_phase,
        unlock_level,
        unlock_ts: record.i64("StageGetTime")?,
    })
}

pub fn is_paradox_stage(package: &Package, id: &str) -> bool {
    ParadoxStages::load(package).owner(id).is_some()
}

pub fn resolve_stage(package: &Package, stage_id: &str) -> Option<StandardBattleStage> {
    match package.stage(stage_id) {
        Some(row) => stage_from_record(
            package,
            stage_id,
            &row,
            row.table("StageDropInfo"),
        ),
        None => paradox_stage(package, stage_id),
    }
}

pub fn paradox_stage(package: &Package, stage_id: &str) -> Option<StandardBattleStage> {
    let meta = paradox_meta(package, stage_id)?;
    Some(StandardBattleStage {
        stage_id: meta.stage_id,
        zone_id: meta.zone_id,
        campaign: false,
        ap_cost: 0,
        ap_fail_return: 0,
        exp_gain: 0,
        gold_gain: 0,
        pass_favor: 0,
        complete_favor: 0,
        practice_ticket_cost: 0,
        danger_level: String::new(),
        first_rewards: Vec::new(),
        first_pass_rewards: Vec::new(),
        pass_drops: Default::default(),
        complete_drops: Default::default(),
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
) -> Option<StandardBattleStage> {
    let stage_id = record.nonempty_str("StageId").filter(|&id| id == stage_id)?.to_owned();
    let zone_id = record.nonempty_str("ZoneId")?.to_owned();
    // 部分关卡以 -1 表示不适用，只有成功解码后才归一化为零。
    let amount = |field| record.i64(field).map(|n| n.max(0));
    let ap_cost = amount("ApCost")?;
    let ap_fail_return = amount("ApFailReturn")?;
    let exp_gain = amount("ExpGain")?;
    let gold_gain = amount("GoldGain")?;
    let pass_favor = amount("PassFavor")?;
    let complete_favor = amount("CompleteFavor")?;
    let practice_ticket_cost = amount("PracticeTicketCost")?;
    let danger_level = record.str("DangerLevel").unwrap_or("").to_string();
    let stage_type = record.enum_name("StageType", dtnext_data::enums::STAGE_TYPE)?;
    let mut first_rewards = Vec::new();
    let mut first_pass_rewards = Vec::new();
    let mut drop_entries = Vec::new();
    if let Some(drop_info) = drop_info {
        for (field, target) in [
            ("FirstPassRewards", &mut first_pass_rewards),
            ("FirstCompleteRewards", &mut first_rewards),
        ] {
            *target = RewardBundle::try_from_list(package, drop_info.table_list_or_empty(field)?).ok()?;
        }
        if let Some(list) = drop_info.list("DisplayDetailRewards") {
            for entry in list.records() {
                let Some(drop_type) = entry.enum_value("DropType") else { continue };
                if matches!(drop_type, ONCE_DROP | COMPLETE_DROP) {
                    let Some(item_id) = entry.nonempty_str("Id") else { continue };
                    let Some(item_type) = entry.enum_name("Type", ITEM_TYPE_ENUM) else { continue };
                    // 展示行不带数量。首通和三星奖励按关卡所属内容补齐。
                    if !first_rewards
                        .iter()
                        .chain(&first_pass_rewards)
                        .any(|bundle| bundle.id == item_id)
                    {
                        let count = match (item_type, item_id) {
                            ("DIAMOND", "4002") if drop_type == COMPLETE_DROP => amount("DiamondOnceDrop")?,
                            ("CHAR" | "FURN", _) | ("MATERIAL", "3105") => 1,
                            ("ACTIVITY_ITEM", _) => {
                                crate::activity::story_collection::first_coin(package, &stage_id, item_id).unwrap_or(0)
                            }
                            _ => 0,
                        };
                        let rewards = if drop_type == ONCE_DROP { &mut first_pass_rewards } else { &mut first_rewards };
                        rewards.push(RewardBundle::new(item_id, count, item_type));
                    }
                } else if let Some(drop) = StageDropEntry::from_display(entry) {
                    drop_entries.push(drop);
                }
            }
        }
    }
    let unlock_conditions = prerequisites(package, record)?
        .map(|(stage, need)| (stage.to_owned(), need))
        .collect();
    Some(StandardBattleStage {
        stage_id,
        zone_id,
        campaign: stage_type == "CAMPAIGN",
        ap_cost,
        ap_fail_return,
        exp_gain,
        gold_gain,
        pass_favor,
        complete_favor,
        practice_ticket_cost,
        danger_level,
        first_rewards,
        first_pass_rewards,
        pass_drops: NativeDropGroups::read(package, drop_info, "PassRewards"),
        complete_drops: NativeDropGroups::read(package, drop_info, "CompleteRewards"),
        drop_entries,
        unlock_conditions,
    })
}

pub fn write_dex_enemy(state: &mut PlayerState, stage_id: &str, enemies: Vec<Value>) -> RuleResult {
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
