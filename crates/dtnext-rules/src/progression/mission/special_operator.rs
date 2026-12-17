//! 特勤干员任务板、训练与周常任务。

use super::*;

const SPECIAL_OPERATOR_TABLE: &str = "special_operator_table";
const SPECIAL_OPERATOR_CLASS: &str = "clz_Torappu_SpecialOperatorTable";
const SPECIAL_OPERATOR_MISSION_FIELD: &str = "NodeUnlockMissionData";

pub(super) const SPECIAL_OPERATOR_MISSION_TYPE: &str = "SPECIAL_OPERATOR";

/// 特勤干员任务板是否已解锁：`SpecialOperatorTable.ConstData.WeeklyTaskBoardUnlock`（实测 main_03-08）。
pub(super) fn special_operator_board_unlocked(state: &mut PlayerState, pkg: &Package) -> bool {
    let Some(root) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS) else {
        return true;
    };
    let Some(const_data) = root.table("ConstData") else {
        return true;
    };
    let Some(stage_id) = const_data.str("WeeklyTaskBoardUnlock") else {
        return true;
    };
    let stage_state = state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0);
    let times = state
        .get_i64(&["dungeon", "stages", stage_id, "completeTimes"])
        .unwrap_or(0);
    times > 0 || stage_state >= 2
}

struct SpecialOperatorIds(HashSet<String>);

pub(crate) fn owned_special_operators(state: &mut PlayerState, pkg: &Package) -> HashSet<String> {
    let known = pkg.cached_projection(|| {
        let mut ids = HashSet::new();
        if let Some(list) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS)
            .and_then(|root| root.list("OperatorBasicData"))
        {
            for i in 0..list.len() {
                if let Some(id) = list.table(i).and_then(|entry| entry.str("Key")).filter(|id| !id.is_empty()) {
                    ids.insert(id.to_owned());
                }
            }
        }
        SpecialOperatorIds(ids)
    });
    let mut owned = HashSet::new();
    if known.0.is_empty() {
        return owned;
    }
    if let Some(chars) = state.object_rows(&["troop", "chars"]) {
        for (_, row) in chars {
            let Some(id) = row.get_str("charId") else { continue };
            if known.0.contains(id.as_ref()) {
                owned.insert(id.into_owned());
                if owned.len() == known.0.len() {
                    break;
                }
            }
        }
    }
    owned
}

struct WeeklyGroup {
    start: i64,
    end: i64,
    ids: Vec<String>,
}

struct SpecialOperatorMissions {
    training: Vec<MissionDef>,
    weekly: Vec<WeeklyGroup>,
}

fn special_operator_missions(pkg: &Package) -> Arc<SpecialOperatorMissions> {
    pkg.cached_projection(|| {
        // 同一轮播种可能满足后续任务的前置，保留表内顺序。
        let mut training = Vec::new();
        if let Some(list) = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS)
            .and_then(|root| root.list(SPECIAL_OPERATOR_MISSION_FIELD))
        {
            for i in 0..list.len() {
                let Some(entry) = list.table(i) else { continue };
                let (Some(id), Some(row)) = (entry.str("Key"), entry.table("Value")) else { continue };
                training.push(meta_from_record(pkg, id, &row, Some(SPECIAL_OPERATOR_MISSION_TYPE)));
            }
        }
        let mut weekly = Vec::new();
        for key in pkg.keys(MISSION_TABLE, "SoCharMissionGroupInfo").unwrap_or_default() {
            let Some(rec) = pkg.record(MISSION_TABLE, "SoCharMissionGroupInfo", &key) else { continue };
            let Some(list) = rec.list("MissionIds") else { continue };
            let ids = (0..list.len()).filter_map(|i| list.str(i))
                .filter(|id| meta_of(pkg, id).is_some())
                .map(str::to_owned)
                .collect();
            weekly.push(WeeklyGroup {
                start: rec.i64("StartTs").unwrap_or(0),
                end: rec.i64("EndTs").unwrap_or(i64::MAX),
                ids,
            });
        }
        SpecialOperatorMissions { training, weekly }
    })
}

pub(super) fn active_special_operator_weekly_ids(pkg: &Package, now: i64) -> Vec<String> {
    special_operator_missions(pkg).weekly.iter()
        .filter(|group| group.start <= now && now <= group.end)
        .flat_map(|group| group.ids.iter().cloned())
        .collect()
}

/// 特勤干员周任务播种 / 周重置（任务板未解锁时清空该桶，对齐参考实现）。
///
/// 除任务板关卡门槛外，还要求玩家确实拥有特勤干员（见 [`owned_special_operators`]）：
/// 这两个桶是特勤干员面板的一部分，未拥有任何特勤干员时官方不播种。
pub(super) fn seed_special_operator_weekly(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reset: bool,
    owned: &HashSet<String>,
) -> Result<usize, RuleError> {
    if owned.is_empty() {
        return Ok(0);
    }
    if !special_operator_board_unlocked(state, pkg) {
        if state
            .object_len(&["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE])
            .is_some_and(|len| len > 0)
        {
            state.set_value(
                &["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE],
                json!({}),
            )?;
            return Ok(1);
        }
        return Ok(0);
    }
    let ids = active_special_operator_weekly_ids(pkg, now);
    if reset {
        return reseed_group_bucket(state, pkg, SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE, &ids);
    }
    let mut touched = 0;
    for id in ids {
        let path = ["mission", "missions", SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE, id.as_str()];
        if state.contains(&path) {
            continue;
        }
        let Some(meta) = meta_of(pkg, &id) else {
            continue;
        };
        state.set_value(&path, seed_node(&meta))?;
        touched += 1;
    }
    Ok(touched)
}

/// 特勤任务的 MissionGroup 是干员 charId，未拥有时不能建立对应任务。
pub(super) fn seed_special_operator(
    state: &mut PlayerState,
    pkg: &Package,
    owned: &HashSet<String>,
) -> Result<usize, RuleError> {
    if owned.is_empty() {
        return Ok(0);
    }
    let mut touched = 0;
    for meta in &special_operator_missions(pkg).training {
        if meta.id.is_empty() || !owned.contains(&meta.mission_group)
            || state_of(state, &meta.ty, &meta.id) >= MISSION_STATE_ACTIVE
            || !conditions_met(state, pkg, meta)
        {
            continue;
        }
        if set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), 0)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 任务仅在干员已持有时开放；已确认进度不能被回算覆盖。
pub(crate) fn sync_special_training(state: &mut PlayerState, pkg: &Package) -> Result<(), RuleError> {
    let owned = owned_special_operators(state, pkg);
    if owned.is_empty() { return Ok(()) }
    seed_special_operator(state, pkg, &owned)?;
    let totals: std::collections::BTreeMap<_, _> = owned.iter()
        .map(|id| (id, crate::rlv2::training::training_progress(state, id))).collect();
    for meta in &special_operator_missions(pkg).training {
        let Some(total) = totals.get(&meta.mission_group) else { continue };
        if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE || !conditions_met(state, pkg, meta) {
            continue;
        }
        let target = target_of(meta);
        let value = saved_value(state, meta);
        let available = crate::special_operator::training_value(pkg, &meta.template, &meta.param, total);
        if available > value {
            set_node(state, meta, MISSION_STATE_ACTIVE, target, available)?;
        }
    }
    Ok(())
}

pub(crate) fn special_training_completed(
    state: &mut PlayerState, pkg: &Package, char_id: &str, mission: &str,
) -> bool {
    special_operator_mission(pkg, mission).is_some_and(|meta| {
        meta.mission_group == char_id
            && state_of(state, &meta.ty, mission) >= MISSION_STATE_ACTIVE
            && first_progress(state, &meta).is_some_and(|(_, actual)| actual >= target_of(&meta))
    })
}

pub(crate) fn sync_special_weekly(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    let owned = owned_special_operators(state, pkg);
    seed_special_operator_weekly(state, pkg, now, false, &owned)?;
    Ok(())
}

pub(crate) fn on_rlv2_settled(
    state: &mut PlayerState, pkg: &Package, now: i64, theme: &str,
) -> Result<(), RuleError> {
    if owned_special_operators(state, pkg).is_empty() {
        return Ok(());
    }
    refresh_mission_period(state, pkg, now)?;
    sync_special_weekly(state, pkg, now)?;
    for id in active_special_operator_weekly_ids(pkg, now) {
        let Some(meta) = meta_of(pkg, &id) else { continue };
        if !(meta.template == "Rlv2SettleGameTimes"
            || (meta.template == "Rlv2SettleGame" && param_at(&meta, 2) == theme))
            || state_of(state, &meta.ty, &id) != MISSION_STATE_ACTIVE
        {
            continue;
        }
        let target = target_of(&meta);
        let value = saved_value(state, &meta);
        if value < target {
            set_node(state, &meta, MISSION_STATE_ACTIVE, target, value + 1)?;
        }
    }
    Ok(())
}

/// 特勤干员任务：SpecialOperatorTable.NodeUnlockMissionData 以任务 id 为键（dict）。
pub(super) fn special_operator_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let root = pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS)?;
    let list = root.list(SPECIAL_OPERATOR_MISSION_FIELD)?;
    for index in 0..list.len() {
        let Some(entry) = list.table(index) else {
            continue;
        };
        if entry.str("Key") == Some(mission_id) {
            let value = entry.table("Value")?;
            return Some(meta_from_record(
                pkg,
                mission_id,
                &value,
                Some(SPECIAL_OPERATOR_MISSION_TYPE),
            ));
        }
    }
    None
}
