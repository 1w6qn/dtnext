//! 特勤干员任务板、训练与周常任务。

use dtnext_rules_core::tables::{RLV2_TABLE, SPECIAL_OPERATOR_TABLE};
use super::*;

const SPECIAL_OPERATOR_CLASS: &str = "clz_Torappu_SpecialOperatorTable";
const SPECIAL_OPERATOR_MISSION_FIELD: &str = "NodeUnlockMissionData";

fn weekly_board_stage(pkg: &Package) -> Option<&str> {
    pkg.root_record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_CLASS)?
        .table("ConstData")?
        .str("WeeklyTaskBoardUnlock")
}

pub(super) fn special_operator_board_unlocked(state: &mut PlayerState, pkg: &Package) -> bool {
    let Some(stage_id) = weekly_board_stage(pkg) else {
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
        .map(|id| (id, dtnext_rules_rlv2::rlv2::training_progress(state, id))).collect();
    for meta in &special_operator_missions(pkg).training {
        let Some(total) = totals.get(&meta.mission_group) else { continue };
        if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE || !conditions_met(state, pkg, meta) {
            continue;
        }
        let target = target_of(meta);
        let value = saved_value(state, meta);
        let available = training_value(pkg, &meta.template, &meta.param, total);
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

pub(crate) fn on_special_board_stage_clear(
    state: &mut PlayerState, pkg: &Package, stage_id: &str, now: i64,
) -> Result<(), RuleError> {
    if weekly_board_stage(pkg) == Some(stage_id) {
        sync_special_weekly(state, pkg, now)?;
    }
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
pub(crate) fn special_operator_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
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

/// 从同一主题的已结算事实回算任务。难度、结局、分队和招募条件必须在同一桶命中。
fn training_value(
    pkg: &Package,
    template: &str,
    params: &[String],
    totals: &Value,
) -> i64 {
    use std::collections::BTreeSet;
    let p = |i: usize| params.get(i).map(String::as_str).unwrap_or("");
    let n = |i| p(i).parse::<i64>().unwrap_or(0);
    if p(0) != "1" {
        return 0;
    }
    let normal_only = matches!(
        template,
        "Rlv2RecruitSpecificChar" | "Rlv2UpgradeSpecificChar" | "Rlv2GainItem" | "Rlv2ShopRecycle"
    );
    let by_band = matches!(template, "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt");
    let (mode, minimum) = if normal_only {
        ("NORMAL", 0)
    } else if by_band {
        ("NORMAL", n(2))
    } else {
        (p(2), n(3))
    };
    let buckets = totals["modes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| key.as_str() == mode)
        .flat_map(|(_, rows)| rows.as_object().into_iter().flatten())
        .filter(|(key, _)| key.parse::<i64>().is_ok_and(|grade| grade >= minimum))
        .map(|(_, row)| row);
    let detail = by_band
        .then(|| pkg.record(RLV2_TABLE, "Details", p(1)))
        .flatten();
    let positive = |value: &Value| value.as_i64().unwrap_or(0) > 0;
    let mut bands = BTreeSet::new();
    let mut progress = 0_i64;
    for row in buckets {
        let count = |key| row[key].as_i64().unwrap_or(0);
        let delta = match template {
            "Rlv2PassZoneSpec" => row["zones"][p(5)].as_i64().unwrap_or(0),
            "Rlv2PassNodeSpec" => p(4)
                .split(',')
                .map(|ty| row["nodes"][ty].as_i64().unwrap_or(0))
                .fold(0, i64::saturating_add),
            "Rlv2CandleTimes" => count("candleTimes"),
            "Rlv2SpZoneSteps" => count("spZoneSteps"),
            "Rlv2MoveCostAp" => count("moveAp"),
            "Rlv2MeetBandit" => count("bandits"),
            "Rlv2RecruitSpecificChar" => row["recruits"][p(2)].as_i64().unwrap_or(0),
            "Rlv2UpgradeSpecificChar" => row["upgrades"][p(2)].as_i64().unwrap_or(0),
            "Rlv2GainItem" => row["items"][p(2)].as_i64().unwrap_or(0),
            "Rlv2ShopRecycle" => row["recycles"][p(1)].as_i64().unwrap_or(0),
            "Rlv2EliteBattleWithChar" => row["eliteWithChar"][p(4)].as_i64().unwrap_or(0),
            "Rlv2StageSimpleEventMore" => row["stageEvents"][p(4)][p(5)].as_i64().unwrap_or(0),
            _ => 0,
        };
        progress = progress.saturating_add(delta);

        for (ending, outcome) in row["endings"].as_object().into_iter().flatten() {
            for (band, record) in outcome["bands"].as_object().into_iter().flatten() {
                if !positive(&record["count"]) {
                    continue;
                }
                match template {
                    "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt"
                        if !band.is_empty()
                            && (template == "Rlv2BandGradeCnt" || ending == p(4)) =>
                    {
                        let base = detail
                            .as_ref()
                            .and_then(|detail| detail.dict_record("BandRef", band))
                            .and_then(|row| row.str("NormalBandId"))
                            .filter(|base| !base.is_empty())
                            .unwrap_or(band);
                        bands.insert(base);
                    }
                    "Rlv2EndingModeGrade" if ending == p(4) => progress = 1,
                    "Rlv2EndingWithBandChar"
                        if p(4).split(',').any(|id| id == band)
                            && positive(&record["recruited"][p(5)]["count"]) =>
                    {
                        progress = 1;
                    }
                    "Rlv2EndingWithCharPassSpBattle" | "Rlv2EndingWithCandleChar"
                        if ending == p(6) =>
                    {
                        let member = &record["recruited"][p(4)];
                        let key = if template == "Rlv2EndingWithCandleChar" {
                            "maxCandleChars"
                        } else {
                            "maxSpBattles"
                        };
                        if positive(&member["count"]) && member[key].as_i64().unwrap_or(0) >= n(5) {
                            progress = 1;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if by_band {
        bands.len() as i64
    } else {
        progress.max(0)
    }
}
