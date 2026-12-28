use dtnext_rules_core::some_or;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::mission::stage_complete_times;
use dtnext_rules_core::tables::SPECIAL_OPERATOR_TABLE;
use crate::special_operator::sync_mission_group;
use super::*;

const SPECIAL_OPERATOR_MISSION_FIELD: &str = "NodeUnlockMissionData";

fn weekly_board_stage(pkg: &Package) -> Option<&str> {
    pkg.root(SPECIAL_OPERATOR_TABLE)?
        .table("ConstData")?
        .str("WeeklyTaskBoardUnlock")
}

pub(super) fn special_operator_board_unlocked(state: &mut PlayerState, pkg: &Package) -> bool {
    let stage_id = some_or!(weekly_board_stage(pkg), return false);
    stage_cleared(state, stage_id) || stage_complete_times(state, stage_id) > 0
}

struct SpecialOperatorIds(HashSet<String>);

pub(crate) fn owned_special_operators(state: &mut PlayerState, pkg: &Package) -> HashSet<String> {
    let known = pkg.cached_projection(|| {
        let ids = pkg.key_iter(SPECIAL_OPERATOR_TABLE, "OperatorBasicData")
            .into_iter().flatten()
            .map(str::to_owned)
            .collect();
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
    id: String,
    start: i64,
    end: i64,
    tasks: Vec<MissionDef>,
}

struct SpecialOperatorMissions {
    training: Vec<MissionDef>,
    weekly: Vec<WeeklyGroup>,
}

fn special_operator_missions(pkg: &Package) -> RuleResult<Arc<SpecialOperatorMissions>> {
    pkg.cached_projection(|| -> RuleResult<Arc<SpecialOperatorMissions>> {
        // 同一轮播种可能满足后续任务的前置，保留表内顺序。
        let rows = pkg.root(SPECIAL_OPERATOR_TABLE)
            .and_then(|root| root.list(SPECIAL_OPERATOR_MISSION_FIELD)).or_internal("缺少特勤训练任务")?;
        let training = (0..rows.len()).map(|i| {
            let entry = rows.table(i)?;
            meta_from_record(entry.str("Key")?, &entry.table("Value")?, Some(SPECIAL_OPERATOR_MISSION_TYPE))
        }).collect::<Option<Vec<_>>>().or_internal("特勤训练任务配置无效")?;
        let mut weekly = Vec::new();
        for (_, rec) in pkg.records(MISSION_TABLE, "SoCharMissionGroupInfo") {
            let ids = rec.list("MissionIds").or_internal("特勤周常任务组缺少任务清单")?;
            let tasks = (0..ids.len()).map(|i| meta_of(pkg, ids.str(i)?))
                .collect::<Option<Vec<_>>>().or_internal("特勤周常任务配置无效")?;
            weekly.push(WeeklyGroup {
                id: rec.require_str("GroupId")?.to_owned(),
                start: rec.require_i64("StartTs")?,
                end: rec.require_i64("EndTs")?,
                tasks,
            });
        }
        Ok(Arc::new(SpecialOperatorMissions { training, weekly }))
    }).as_ref().clone()
}

impl SpecialOperatorMissions {
    fn weekly_at(&self, now: i64) -> impl Iterator<Item = &MissionDef> {
        self.weekly.iter()
            .filter(move |group| (group.start..=group.end).contains(&now))
            .flat_map(|group| &group.tasks)
    }
}

pub(super) fn active_special_operator_weekly(pkg: &Package, now: i64, id: &str) -> bool {
    special_operator_missions(pkg).is_ok_and(|missions| missions.weekly_at(now).any(|task| task.id == id))
}

pub(super) fn seed_special_operator_weekly(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reset: bool,
    owned: &HashSet<String>,
) -> RuleResult<usize> {
    if owned.is_empty()
        || dtnext_rules_core::gamedata::feature_flag(pkg, "IsSoCharEnabled") == Some(false)
    {
        return Ok(0);
    }
    let bucket = SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE;
    if !special_operator_board_unlocked(state, pkg) {
        let path = ["mission", "missions", bucket];
        if state.object_len(&path).unwrap_or_default() == 0 {
            return Ok(0);
        }
        state.set_value(&path, json!({}))?;
        return Ok(1);
    }
    let missions = special_operator_missions(pkg)?;
    let mut touched = 0;
    for group in &missions.weekly {
        if (group.start..=group.end).contains(&now) {
            continue;
        }
        touched += usize::from(state.remove_value_with_delta(&["mission", "missionGroups", &group.id])?);
        if !reset {
            for task in &group.tasks {
                touched += usize::from(state.remove_value_with_delta(&state_path(bucket, &task.id))?);
            }
        }
    }
    if reset {
        let ids = missions.weekly_at(now).map(|task| task.id.as_str());
        return Ok(touched + reseed_group_bucket(state, pkg, bucket, ids)?);
    }
    for group in &missions.weekly {
        if !(group.start..=group.end).contains(&now)
            || state.get_i64(&["mission", "missionGroups", &group.id]) == Some(1)
        {
            continue;
        }
        for meta in &group.tasks {
            let path = state_path(bucket, &meta.id);
            if !state.contains(&path) {
                state.set_value(&path, seed_node(meta))?;
                touched += 1;
            }
        }
        touched += usize::from(sync_mission_group(state, pkg, bucket, &group.id)?);
    }
    Ok(touched)
}

/// 特勤任务的 MissionGroup 是干员 charId，未拥有时不能建立对应任务。
pub(super) fn seed_special_operator(
    state: &mut PlayerState,
    pkg: &Package,
    owned: &HashSet<String>,
) -> RuleResult<usize> {
    if owned.is_empty()
        || dtnext_rules_core::gamedata::feature_flag(pkg, "IsSoCharEnabled") == Some(false)
    {
        return Ok(0);
    }
    let mut touched = 0;
    let missions = special_operator_missions(pkg)?;
    let groups: std::collections::BTreeSet<_> = owned.iter().map(String::as_str)
        .filter(|id| state.get_i64(&["mission", "missionGroups", id]) != Some(1))
        .collect();
    for meta in &missions.training {
        if meta.id.is_empty() || !groups.contains(meta.mission_group.as_str()) {
            continue;
        }
        if state_of(state, &meta.ty, &meta.id) >= MISSION_STATE_ACTIVE
            || !conditions_met(state, pkg, meta)
        {
            continue;
        }
        if set_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), 0)? {
            touched += 1;
        }
    }
    for id in groups {
        touched += usize::from(sync_mission_group(state, pkg, SPECIAL_OPERATOR_MISSION_TYPE, id)?);
    }
    Ok(touched)
}

/// 任务仅在干员已持有时开放；已确认进度不能被回算覆盖。
pub(crate) fn sync_special_training(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    let owned = owned_special_operators(state, pkg);
    if owned.is_empty() { return Ok(()) }
    seed_special_operator(state, pkg, &owned)?;
    let totals: std::collections::BTreeMap<_, _> = owned.iter()
        .map(|id| (id, dtnext_rules_rlv2::rlv2::training_progress(state, id))).collect();
    for meta in &special_operator_missions(pkg)?.training {
        let Some(total) = totals.get(&meta.mission_group) else { continue };
        if !tracking(state, pkg, meta) {
            continue;
        }
        let target = target_of(meta);
        let value = saved_value(state, meta);
        let available = training_value(pkg, meta, total)?;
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
            && first_progress(state, &meta).is_some_and(|progress| progress.value >= target_of(&meta))
    })
}

pub(crate) fn sync_special_weekly(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let owned = owned_special_operators(state, pkg);
    seed_special_operator_weekly(state, pkg, now, false, &owned)?;
    Ok(())
}

pub(crate) fn on_special_board_stage_clear(
    state: &mut PlayerState, pkg: &Package, stage_id: &str, now: i64,
) -> RuleResult {
    if weekly_board_stage(pkg) == Some(stage_id) {
        sync_special_weekly(state, pkg, now)?;
    }
    Ok(())
}

pub(crate) fn on_rlv2_settled(
    state: &mut PlayerState, pkg: &Package, now: i64, theme: &str,
) -> RuleResult {
    let owned = owned_special_operators(state, pkg);
    if owned.is_empty() {
        return Ok(());
    }
    refresh_mission_period(state, pkg, now)?;
    seed_special_operator_weekly(state, pkg, now, false, &owned)?;
    for meta in special_operator_missions(pkg)?.weekly_at(now) {
        if !(meta.template == "Rlv2SettleGameTimes"
            || (meta.template == "Rlv2SettleGame" && param_at(meta, 2) == theme))
            || state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        {
            continue;
        }
        let target = target_of(meta);
        let value = saved_value(state, meta);
        if value < target {
            set_node(state, meta, MISSION_STATE_ACTIVE, target, value + 1)?;
        }
    }
    Ok(())
}

pub(crate) fn special_operator_mission(pkg: &Package, mission_id: &str) -> Option<MissionDef> {
    let row = pkg.record(SPECIAL_OPERATOR_TABLE, SPECIAL_OPERATOR_MISSION_FIELD, mission_id)?;
    meta_from_record(mission_id, &row, Some(SPECIAL_OPERATOR_MISSION_TYPE))
}

/// 从同一主题的已结算事实回算任务。难度、结局、分队和招募条件必须在同一桶命中。
fn training_value(pkg: &Package, meta: &MissionDef, totals: &Value) -> RuleResult<i64> {
    use std::collections::BTreeSet;
    let template = meta.template.as_str();
    let params = &meta.param;
    let p = |i: usize| params.get(i).map(String::as_str).or_internal("特勤训练任务缺少参数");
    let n = |i| p(i)?.parse::<i64>().map_err(|_| RuleError::internal("特勤训练任务参数无效"));
    if p(0)? != "1" {
        return Ok(0);
    }
    let normal_only = matches!(
        template,
        "Rlv2RecruitSpecificChar" | "Rlv2UpgradeSpecificChar" | "Rlv2GainItem" | "Rlv2ShopRecycle"
    );
    let by_band = matches!(template, "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt");
    let (mode, minimum) = if normal_only {
        ("NORMAL", 0)
    } else if by_band {
        ("NORMAL", n(2)?)
    } else {
        (p(2)?, n(3)?)
    };
    let buckets = totals["modes"][mode].object_entries()
        .filter(|(key, _)| key.parse::<i64>().is_ok_and(|grade| grade >= minimum))
        .map(|(_, row)| row);
    // 电弧的这条原包区域任务要求达成任意结局，不是中途从见字祠去下一层。
    let requires_ending = meta.id == "t_uniequip1_1" && template == "Rlv2PassZoneSpec"
        && p(1)? == "rogue_5" && p(5)? == "zone_5";
    let detail = if by_band || requires_ending {
        Some(pkg.rogue_detail(p(1)?).or_internal("特勤训练任务缺少主题配置")?)
    } else {
        None
    };
    let positive = |value: &Value| value.i64_or_zero() > 0;
    let mut bands = BTreeSet::new();
    let mut progress = 0_i64;
    for row in buckets {
        let count = |key| row[key].i64_or_zero();
        let delta = match template {
            "Rlv2PassZoneSpec" if !requires_ending => row["zones"][p(5)?].i64_or_zero(),
            "Rlv2PassNodeSpec" => p(4)?
                .split(',')
                .map(|ty| row["nodes"][ty].i64_or_zero())
                .fold(0, i64::saturating_add),
            "Rlv2CandleTimes" => count("candleTimes"),
            "Rlv2SpZoneSteps" => count("spZoneSteps"),
            "Rlv2MoveCostAp" => count("moveAp"),
            "Rlv2MeetBandit" => count("bandits"),
            "Rlv2RecruitSpecificChar" => row["recruits"][p(2)?].i64_or_zero(),
            "Rlv2UpgradeSpecificChar" => row["upgrades"][p(2)?].i64_or_zero(),
            "Rlv2GainItem" => row["items"][p(2)?].i64_or_zero(),
            "Rlv2ShopRecycle" => row["recycles"][p(1)?].i64_or_zero(),
            "Rlv2EliteBattleWithChar" => row["eliteWithChar"][p(4)?].i64_or_zero(),
            "Rlv2StageSimpleEventMore" => row["stageEvents"][p(4)?][p(5)?].i64_or_zero(),
            _ => 0,
        };
        progress = progress.saturating_add(delta);

        for (ending, outcome) in row["endings"].object_entries() {
            for (band, record) in outcome["bands"].object_entries() {
                if !positive(&record["count"]) {
                    continue;
                }
                match template {
                    "Rlv2PassZoneSpec" if requires_ending && detail.as_ref()
                        .is_some_and(|rows| rows.dict_record("Endings", ending).is_some()) =>
                    {
                        return Ok(1);
                    }
                    "Rlv2BandGradeCnt" | "Rlv2EndingBandGradeCnt"
                        if !band.is_empty()
                            && (template == "Rlv2BandGradeCnt" || ending == p(4)?) =>
                    {
                        let base = detail
                            .as_ref()
                            .and_then(|detail| detail.dict_record("BandRef", band))
                            .and_then(|row| row.str("NormalBandId"))
                            .filter(|base| !base.is_empty())
                            .unwrap_or(band);
                        bands.insert(base);
                    }
                    "Rlv2EndingModeGrade" if ending == p(4)? => progress = 1,
                    "Rlv2EndingWithBandChar"
                        if p(4)?.split(',').any(|id| id == band)
                            && positive(&record["recruited"][p(5)?]["count"]) =>
                    {
                        progress = 1;
                    }
                    "Rlv2EndingWithCharPassSpBattle" | "Rlv2EndingWithCandleChar"
                        if ending == p(6)? =>
                    {
                        let member = &record["recruited"][p(4)?];
                        let key = if template == "Rlv2EndingWithCandleChar" {
                            "maxCandleChars"
                        } else {
                            "maxSpBattles"
                        };
                        if positive(&member["count"]) && member[key].i64_or_zero() >= n(5)? {
                            progress = 1;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(if by_band {
        bands.len() as i64
    } else {
        progress.max(0)
    })
}
