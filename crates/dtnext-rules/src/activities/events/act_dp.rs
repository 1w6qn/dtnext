use std::collections::BTreeSet;

use dtnext_data::{List, Package, Record};
use dtnext_state::{DungeonStageField, PlayerState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::battle::{
    STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, StandardBattleStage, resolve_stage_at,
    stage_conditions_satisfied,
};
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::{RewardBundle, grant_rewards_with_chars};
use crate::medal_progress::{
    BattleMedalStats, record_battle_stats, settle_ungrouped_activity_medals,
};
use crate::battle::report::{
    decrypt_battle_data, login_time_of, merge_activity_battle_stats, report_fields,
};
use crate::{RuleError, quest};

const TABLE: &str = "activity_table";
const TYPE: &str = "ACT_DP";
const ACTIVITY_TYPE: i64 = 66;
pub const MAIN_ENTRY: &str = "main_01-10";
const PENDING: &[&str] = &["actDp", "pending"];
const RECEIPT: &[&str] = &["actDp", "receipt"];

struct Activity<'a> {
    id: &'a str,
    detail: Record<'a>,
    start: i64,
    end: i64,
    reward_end: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Battle {
    id: String,
    stage_id: String,
    started_at: i64,
    login_time: i64,
    formation_size: usize,
    has_assist: bool,
}

#[derive(Serialize, Deserialize)]
struct Receipt {
    battle: Battle,
    finish: Finish,
}

pub struct Start<'a> {
    pub battle_id: &'a str,
    pub stage_id: &'a str,
    pub squad: &'a Value,
    pub assist_friend: &'a Value,
}

pub struct FinishRequest<'a> {
    pub data: &'a str,
    pub battle_data: &'a Value,
    pub one_click_activation: &'a Value,
    pub trap_status: &'a Value,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Finish {
    pub accepted: bool,
    pub activity_id: String,
    pub reward_pt: i64,
    pub unlocked_stages: Vec<String>,
    pub stickers: Vec<String>,
    pub medals: Vec<String>,
}

pub struct Claim {
    pub milestones: Vec<String>,
    pub items: Vec<Value>,
}

fn rows(list: Option<List<'_>>) -> impl Iterator<Item = Record<'_>> {
    list.into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
}

pub fn is_activity(package: &Package, id: &str) -> bool {
    package
        .record(TABLE, "BasicInfo", id)
        .and_then(|row| row.i64("Type"))
        == Some(ACTIVITY_TYPE)
}

fn activities(package: &Package) -> impl Iterator<Item = Activity<'_>> {
    let details = package
        .root_record(TABLE, "clz_Torappu_ActivityTable")
        .and_then(|root| root.table("Activity"))
        .and_then(|activity| activity.list("ActVasebreakerData"));
    rows(details).filter_map(|row| {
        let id = row.str("Key")?;
        let basic = package.record(TABLE, "BasicInfo", id)?;
        let start = basic.i64("StartTime")?;
        let end = basic.i64("EndTime")?;
        let reward_end = basic.i64("RewardEndTime")?;
        if basic.i64("Type") != Some(ACTIVITY_TYPE) || start <= 0 || start > end || end > reward_end
        {
            return None;
        }
        Some(Activity {
            id,
            detail: row.table("Value")?,
            start,
            end,
            reward_end,
        })
    })
}

impl<'a> Activity<'a> {
    fn entry(&self, field: &str, key: &str) -> Option<Record<'a>> {
        rows(self.detail.list(field))
            .find(|row| row.str("Key") == Some(key))?
            .table("Value")
    }

    fn stage_ids(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        rows(self.detail.list("StageAdditionDataMap")).filter_map(|row| row.str("Key"))
    }

    fn milestones(&self) -> impl Iterator<Item = Record<'a>> + use<'a> {
        rows(self.detail.list("MilestoneList"))
    }
}

fn stage_activity_id(stage_id: &str) -> Option<&str> {
    let (activity_id, _) = stage_id.split_once('_')?;
    activity_id.starts_with("act").then_some(activity_id)
}

pub(crate) fn stage_belongs(package: &Package, stage_id: &str) -> bool {
    stage_activity_id(stage_id).is_some_and(|id| is_activity(package, id))
}

fn stage_rank(state: &mut PlayerState, stage_id: &str) -> i64 {
    state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
}

fn in_window(row: Option<Record<'_>>, now: i64) -> bool {
    row.is_none_or(|row| {
        now >= row.i64("StartTs").unwrap_or(0)
            && row.i64("EndTs").is_none_or(|end| end <= 0 || now <= end)
    })
}

fn open_stage(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity<'_>,
    stage_id: &str,
    now: i64,
) -> Option<StandardBattleStage> {
    if !(activity.start..=activity.end).contains(&now)
        || !in_window(
            package.record(STAGE_TABLE, STAGE_VALID_INFO_CONTAINER, stage_id),
            now,
        )
    {
        return None;
    }
    let stage = resolve_stage_at(package, stage_id, now)?;
    let zone = &stage.zone_id;
    (activity.entry("ZoneAdditionDataMap", zone).is_some()
        && in_window(package.record("zone_table", "ZoneValidInfo", zone), now)
        && stage_conditions_satisfied(state, &stage.unlock_conditions))
    .then_some(stage)
}

fn initialize(state: &mut PlayerState, id: &str) -> Result<(), RuleError> {
    if !state.contains(&["activity", TYPE, id]) {
        state.set_value(
            &["activity", TYPE, id],
            json!({"milestone":{"point":0,"got":[]},"stickers":{}}),
        )?;
    }
    Ok(())
}

fn unlock_stages(
    state: &mut PlayerState,
    package: &Package,
    activity: &Activity<'_>,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut unlocked = Vec::new();
    if (activity.start..=activity.end).contains(&now) {
        for stage in activity.stage_ids() {
            let path = ["dungeon", "stages", stage];
            if !state.contains(&path) && open_stage(state, package, activity, stage, now).is_some()
            {
                state.seed_dungeon_stage(stage)?;
                unlocked.push(stage.to_owned());
            }
        }
    }
    Ok(unlocked)
}

pub fn refresh(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<Vec<String>, RuleError> {
    let mut unlocked = Vec::new();
    if stage_rank(state, MAIN_ENTRY) >= 2 {
        for activity in activities(package).filter(|a| (a.start..=a.reward_end).contains(&now)) {
            initialize(state, activity.id)?;
            unlocked.extend(unlock_stages(state, package, &activity, now)?);
        }
    }
    Ok(unlocked)
}

fn formation_size(
    state: &mut PlayerState,
    package: &Package,
    config: Record<'_>,
    stage_id: &str,
    squad: &Value,
    assist: Option<&str>,
) -> Result<usize, RuleError> {
    if package
        .record(STAGE_TABLE, "Stages", stage_id)
        .is_some_and(|row| row.bool("IsPredefined") == Some(true))
    {
        if assist.is_some() {
            return Err(RuleError::bad_request("固定编队关卡不可使用助战"));
        }
        return Ok(0);
    }
    let mut chars = BTreeSet::new();
    if let Some(assist) = assist {
        chars.insert(assist.to_owned());
    }
    for slot in quest::parse_slots(&squad["slots"])?.into_iter().flatten() {
        let inst = slot.char_inst_id.to_string();
        let char_id = state
            .get_str(&["troop", "chars", &inst, "charId"])
            .filter(|id| slot.char_inst_id > 0 && !id.is_empty())
            .ok_or_else(|| RuleError::bad_request("逐影编队包含未拥有的干员"))?;
        if !chars.insert(char_id) {
            return Err(RuleError::bad_request("逐影编队包含重复干员"));
        }
        if let Some(tmpl) = slot.current_tmpl {
            if !state.contains(&["troop", "chars", &inst, "tmpl", &tmpl])
                || !crate::char_ops::template_unlocked(state, package, &tmpl)
            {
                return Err(RuleError::bad_request("逐影编队干员形态未解锁"));
            }
        }
    }
    let size = chars.len();
    let minimum = config.i64("FormationLeastNum").unwrap_or(1);
    let maximum = config.i64("FormationMostNum").unwrap_or(0);
    if !(minimum..=maximum).contains(&(size as i64)) {
        return Err(RuleError::bad_request("逐影编队人数不符"));
    }
    Ok(size)
}

pub fn start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: Start<'_>,
) -> Result<(), RuleError> {
    let stage_id = request.stage_id;
    let id = stage_activity_id(stage_id);
    let activity = activities(package)
        .find(|activity| id == Some(activity.id) && stage_rank(state, MAIN_ENTRY) >= 2)
        .ok_or_else(|| RuleError::bad_request("逐影集趣未解锁"))?;
    let config = activity
        .entry("StageAdditionDataMap", stage_id)
        .filter(|_| open_stage(state, package, &activity, stage_id, now).is_some())
        .ok_or_else(|| RuleError::bad_request("逐影关卡未解锁或尚未开放"))?;
    let assist = request.assist_friend.get("charId").and_then(Value::as_str);
    let formation_size = formation_size(state, package, config, stage_id, request.squad, assist)?;
    let battle = Battle {
        id: request.battle_id.to_owned(),
        stage_id: stage_id.to_owned(),
        started_at: now,
        login_time: login_time_of(state),
        formation_size,
        has_assist: assist.is_some(),
    };
    initialize(state, activity.id)?;
    unlock_stages(state, package, &activity, now)?;
    let mut stage = state.dungeon_stage_entry_with_defaults(stage_id);
    let count = stage.get(DungeonStageField::StartTimes).unwrap_or(0);
    stage.set(DungeonStageField::StartTimes, count.saturating_add(1));
    state.put_dungeon_stage_entry(stage)?;
    ext_set(state, PENDING, encode(&battle)?)?;
    Ok(())
}

fn encode<T: Serialize>(value: &T) -> Result<Value, RuleError> {
    serde_json::to_value(value).map_err(|error| RuleError::internal(error.to_string()))
}

fn battle_report(battle: &Battle, data: &str) -> Option<Value> {
    let report = decrypt_battle_data(data, battle.login_time).ok()?;
    let (id, rank, _) = report_fields(&report);
    (id == battle.id
        && (1..=3).contains(&rank)
        && report
            .get("stageId")
            .and_then(Value::as_str)
            .is_none_or(|id| id == battle.stage_id))
    .then_some(report)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TrapStatus {
    trap_id: String,
    open_type: i64,
    open_time: i64,
}

fn opened_clouds(request: &FinishRequest<'_>) -> (i64, Option<i64>) {
    let Ok(traps) = serde_json::from_value::<Vec<TrapStatus>>(request.trap_status.clone()) else {
        return (0, None);
    };
    let mut ids = BTreeSet::new();
    let mut opened = 0;
    let mut last_open = None;
    for trap in &traps {
        if trap.trap_id.is_empty() || !ids.insert(&trap.trap_id) {
            return (0, None);
        }
        if (1..=4).contains(&trap.open_type) {
            opened += 1;
            if (3..=4).contains(&trap.open_type) && trap.open_time >= 0 {
                last_open = Some(last_open.unwrap_or(0_i64).max(trap.open_time));
            }
        }
    }
    let all_opened_in_battle = traps
        .iter()
        .all(|trap| (3..=4).contains(&trap.open_type) && trap.open_time >= 0)
        && request
            .one_click_activation
            .get("isActivation")
            .and_then(Value::as_i64)
            != Some(1);
    (opened, last_open.filter(|_| all_opened_in_battle))
}

fn all_clouds_opened_at(extra: &serde_json::Map<String, Value>) -> Option<i64> {
    extra.iter().find_map(|(key, value)| {
        let mut parts = key.split(',');
        if parts.next()? != "SIMPLE" {
            return None;
        }
        let seconds = parts.next()?.parse::<i64>().ok()?;
        if parts.next()? != "all_vase_unlock_time_sec"
            || parts.next().is_some()
            || seconds < 0
            || crate::medal_progress::stat_number(Some(value)) <= 0
        {
            return None;
        }
        seconds.checked_mul(1000)
    })
}

fn settle_points(
    state: &mut PlayerState,
    activity: &Activity<'_>,
    stage_id: &str,
    rank: i64,
    previous: i64,
) -> Result<i64, RuleError> {
    let Some(drop) = activity.entry("StageDropDataMap", stage_id) else {
        return Ok(0);
    };
    let drop_count = |field| drop.i64(field).unwrap_or(0).max(0);
    let mut points = drop_count("RetryCount");
    if previous < 2 {
        points += drop_count("FirstCount");
    }
    if rank >= 3 {
        points += drop_count("CompleteCount");
        if previous < 3 {
            points += drop_count("OnceCompleteCount");
        }
    }
    let path = ["activity", TYPE, activity.id, "milestone", "point"];
    let current = state.get_i64(&path).unwrap_or(0).max(0);
    let cap = activity
        .milestones()
        .filter_map(|row| row.i64("TokenNum"))
        .max()
        .unwrap_or(0);
    let granted = points.min(cap.saturating_sub(current).max(0));
    if granted > 0 {
        state.set_i64(&path, current + granted)?;
    }
    Ok(granted)
}

fn settle_stickers(
    state: &mut PlayerState,
    activity: &Activity<'_>,
    battle: &Battle,
    rank: i64,
    all_opened_at: Option<i64>,
) -> Result<Vec<String>, RuleError> {
    let mut awarded = Vec::new();
    for sticker in rows(activity.detail.list("StickerList")) {
        let (Some(id), Some(params)) = (sticker.str("StickerId"), sticker.list("Param")) else {
            continue;
        };
        let Some((need, stages, threshold)) = (|| {
            Some((
                params.str(0)?.parse::<i64>().ok()?,
                params.str(1)?,
                params.str(2)?.parse::<i64>().ok()?,
            ))
        })() else {
            continue;
        };
        let stages = stages.split(';').filter(|stage| !stage.is_empty());
        let path = ["activity", TYPE, activity.id, "stickers", id];
        if rank < need
            || threshold <= 0
            || state.get_i64(&path).unwrap_or(0) > 0
            || !stages.clone().any(|stage| stage == battle.stage_id)
        {
            continue;
        }
        let earned = match sticker.str("Template") {
            Some("PassStageSome") => {
                stages
                    .filter(|stage| stage_rank(state, stage) >= need)
                    .count() as i64
                    >= threshold
            }
            Some("PassStageLessOperator") => {
                battle.formation_size > 0 && battle.formation_size as i64 <= threshold
            }
            Some("PassStageQuickAllVase") => {
                all_opened_at.is_some_and(|elapsed| elapsed <= threshold.saturating_mul(1000))
            }
            _ => false,
        };
        if earned {
            state.set_i64(&path, 1)?;
            awarded.push(id.to_owned());
        }
    }
    Ok(awarded)
}

pub fn finish(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    request: FinishRequest<'_>,
) -> Result<Finish, RuleError> {
    if request.battle_data.get("isCheat").is_some_and(|flag| {
        !matches!(flag, Value::Null | Value::Bool(false))
            && flag.as_i64() != Some(0)
            && !matches!(flag.as_str(), Some("" | "0"))
    }) {
        return Ok(Finish::default());
    }
    let pending =
        ext_get(state, PENDING).and_then(|value| serde_json::from_value::<Battle>(value).ok());
    let pending = pending.and_then(|battle| Some((battle_report(&battle, request.data)?, battle)));
    let Some((mut report, battle)) = pending else {
        return Ok(ext_get(state, RECEIPT)
            .and_then(|value| serde_json::from_value::<Receipt>(value).ok())
            .filter(|receipt| battle_report(&receipt.battle, request.data).is_some())
            .map(|receipt| receipt.finish)
            .unwrap_or_default());
    };
    let Some(activity) = activities(package).find(|a| {
        stage_activity_id(&battle.stage_id) == Some(a.id)
            && (a.start..=a.end).contains(&battle.started_at)
            && (battle.started_at..=a.reward_end).contains(&now)
    }) else {
        return Ok(Finish::default());
    };
    let (_, rank, _) = report_fields(&report);
    let mut outcome = Finish {
        accepted: true,
        activity_id: activity.id.to_owned(),
        ..Finish::default()
    };
    let mut entry = state.dungeon_stage_entry_with_defaults(&battle.stage_id);
    let previous = entry.get(DungeonStageField::State).unwrap_or(0);
    entry.set(DungeonStageField::State, previous.max(rank));
    if rank >= 2 {
        let count = entry.get(DungeonStageField::CompleteTimes).unwrap_or(0);
        entry.set(DungeonStageField::CompleteTimes, count.saturating_add(1));
    }
    state.put_dungeon_stage_entry(entry)?;
    merge_activity_battle_stats(&mut report, Some(request.battle_data));
    let (_, _, kills) = report_fields(&report);
    let stats = &report["battleData"]["stats"];
    let (opened, tracked_open_time) = opened_clouds(&request);
    let mut extra = stats["extraBattleInfo"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut has_cloud_count = extra.keys().any(|key| key.contains("breakvase"));
    if opened > 0 && !has_cloud_count {
        extra.insert("breakvase".to_owned(), json!(opened));
        has_cloud_count = true;
    }
    if rank >= 2 {
        outcome.reward_pt = settle_points(state, &activity, &battle.stage_id, rank, previous)?;
        outcome.unlocked_stages = unlock_stages(state, package, &activity, now)?;
        let open_time = all_clouds_opened_at(&extra).or(tracked_open_time);
        outcome.stickers = settle_stickers(state, &activity, &battle, rank, open_time)?;
        crate::mission::on_battle_finish(
            state,
            package,
            now,
            &crate::mission::BattleMissionCtx {
                stage_id: battle.stage_id.clone(),
                complete_state: rank,
                kills,
                assist_friend: battle.has_assist,
                complete_times: 1,
                ..Default::default()
            },
        )?;
    }
    if rank >= 2 || has_cloud_count {
        outcome.medals = record_battle_stats(
            state,
            package,
            now,
            battle.started_at,
            &BattleMedalStats {
                stage_id: &battle.stage_id,
                complete_state: rank,
                enemy_stats: &stats["enemyStats"],
                char_stats: &stats["charStats"],
                extra_info: &Value::Object(extra),
                total_heal: crate::medal_progress::stat_number(stats.get("totalHeal")).max(0),
                deepsea_tech: None,
            },
        )?
        .achieved;
    }
    let receipt = Receipt {
        battle,
        finish: outcome,
    };
    ext_set(state, RECEIPT, encode(&receipt)?)?;
    ext_remove(state, PENDING)?;
    Ok(receipt.finish)
}

pub fn claim(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    id: &str,
    milestone_id: Option<&str>,
) -> Result<Claim, RuleError> {
    let activity = activities(package)
        .find(|a| a.id == id && (a.start..=a.reward_end).contains(&now))
        .filter(|_| stage_rank(state, MAIN_ENTRY) >= 2)
        .ok_or_else(|| RuleError::bad_request("逐影之礼未开放"))?;
    let point = state
        .get_i64(&["activity", TYPE, id, "milestone", "point"])
        .unwrap_or(0);
    let mut available: Vec<_> = activity
        .milestones()
        .filter_map(|row| {
            let key = row.str("MilestoneId")?;
            let needed = row.i64("TokenNum")?;
            let avail_time = row.i64("AvailTime").unwrap_or(activity.start);
            (needed > 0
                && needed <= point
                && now >= avail_time
                && milestone_id.is_none_or(|id| id == key))
            .then(|| (row.i64("OrderId").unwrap_or(0), key, row.table("Reward")))
        })
        .collect();
    if milestone_id.is_some() && available.is_empty() {
        return Err(RuleError::bad_request("逐影之礼奖励尚未达成"));
    }
    available.sort_by_key(|(order, id, _)| (*order, *id));
    let path = ["activity", TYPE, id, "milestone", "got"];
    let mut got: Vec<Value> = state
        .get(&path)
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default();
    let mut milestones = Vec::new();
    let mut bundles = Vec::new();
    for (_, key, reward) in available {
        if got.iter().any(|value| value.as_str() == Some(key)) {
            continue;
        }
        let reward = reward.ok_or_else(|| RuleError::internal("逐影之礼缺少奖励配置"))?;
        let bundle = RewardBundle::from_record(package, reward);
        if bundle.id.is_empty() || bundle.count <= 0 {
            return Err(RuleError::internal("逐影之礼奖励配置无效"));
        }
        bundles.push(bundle);
        got.push(json!(key));
        milestones.push(key.to_owned());
    }
    let items = grant_rewards_with_chars(state, package, now, &bundles)?.reward_items;
    if !milestones.is_empty() {
        state.set_value(&path, Value::Array(got))?;
        settle_ungrouped_activity_medals(state, package, now, id)?;
    }
    Ok(Claim { milestones, items })
}
