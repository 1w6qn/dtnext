//! /campaignV2/*：官方 CampaignTable 驱动的突破、委托、战斗和扫荡结算。
//!
//! BreakFeeAdd 提高每周上限，不是当周合成玉奖励。GainLadders 按阶段类型与歼灭数
//! 提供理智返还和收益；训练场景不产出合成玉。旧 WAL 的简化经济规则保留在 legacy。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::{grant_rewards, RewardBundle};
use crate::{GrantedItem, RuleError};

pub use legacy::BreakRewardOutcome;

const CAMPAIGN_TABLE: &str = "campaign_table";
const CAMPAIGNS_CONTAINER: &str = "Campaigns";
const MISSIONS_CONTAINER: &str = "CampaignMissions";
const DEFAULT_TOTAL_FEE: i64 = 1200;
const RETURN_OPEN: &[&str] = &["backflow", "currentV2", "campaignFullOpen"];
const RETURN_WINDOW: &[&str] = &["campaign", "returnTraining"];
const DAY_SECONDS: i64 = 86_400;

/// 与官方 CampaignStageType / DropGains 的枚举键一致；WAL 必须保存该值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i64)]
pub enum CampaignStageKind {
    Permanent = 1,
    Rotate = 2,
    Training = 3,
}

impl CampaignStageKind {
    pub fn as_i64(self) -> i64 {
        self as i64
    }

    pub fn from_i64(value: i64) -> Option<Self> {
        match value {
            1 => Some(Self::Permanent),
            2 => Some(Self::Rotate),
            3 => Some(Self::Training),
            _ => None,
        }
    }
}

/// 已达到的最高收益档；kill_cnt 是阶梯门槛，并非传入的原始歼灭数。
#[derive(Debug, Clone, Copy, Default)]
pub struct CampaignGain {
    pub kill_cnt: i64,
    pub ap_return: i64,
    pub favor: i64,
    pub exp_gain: i64,
    pub gold_gain: i64,
    pub diamond_shd: i64,
}

fn campaign<'a>(package: &'a Package, stage_id: &str) -> Result<Record<'a>, RuleError> {
    package
        .record(CAMPAIGN_TABLE, CAMPAIGNS_CONTAINER, stage_id)
        .ok_or_else(|| RuleError::bad_request(format!("未知剿灭委托：{stage_id}")))
}

fn campaign_root(package: &Package) -> Option<Record<'_>> {
    package.root_record(CAMPAIGN_TABLE, "clz_Torappu_CampaignTable")
}

fn gain_ladders(
    package: &Package,
    stage_id: &str,
    kind: CampaignStageKind,
) -> Result<Vec<CampaignGain>, RuleError> {
    let data = campaign(package, stage_id)?;
    let gains = data
        .list("DropGains")
        .ok_or_else(|| RuleError::bad_request("剿灭收益配置缺失"))?;
    for index in 0..gains.len() {
        let Some(entry) = gains.table(index) else {
            continue;
        };
        if entry.i64("Key").unwrap_or(0) != kind.as_i64() {
            continue;
        }
        let Some(list) = entry
            .table("Value")
            .and_then(|value| value.list("GainLadders"))
        else {
            break;
        };
        let mut out = Vec::with_capacity(list.len());
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else {
                continue;
            };
            out.push(CampaignGain {
                kill_cnt: entry.i64("KillCnt").unwrap_or(0).max(0),
                ap_return: entry.i64("ApFailReturn").unwrap_or(0).max(0),
                favor: entry.i64("Favor").unwrap_or(0).max(0),
                exp_gain: entry.i64("ExpGain").unwrap_or(0).max(0),
                gold_gain: entry.i64("GoldGain").unwrap_or(0).max(0),
                diamond_shd: entry.i64("DisplayDiamondShdNum").unwrap_or(0).max(0),
            });
        }
        out.sort_by_key(|entry| entry.kill_cnt);
        // 客户端 GetGainDataOrDefault 对空收益表返回零收益，不能因此卡住合法战斗结算。
        return Ok(out);
    }
    Err(RuleError::bad_request("该关卡不支持此剿灭阶段类型"))
}

/// 只读阶梯结算。阶段类型应在 battleStart 校验后存入战斗快照，完成时沿用。
pub fn campaign_gain(
    package: &Package,
    stage_id: &str,
    kind: CampaignStageKind,
    kills: i64,
) -> Result<CampaignGain, RuleError> {
    let list = gain_ladders(package, stage_id, kind)?;
    Ok(list
        .into_iter()
        .rev()
        .find(|gain| gain.kill_cnt <= kills.max(0))
        .unwrap_or_default())
}

/// 官方表定义的合法歼灭数上界，不信任客户端上报的 maxKills。
pub fn campaign_max_kills(package: &Package, stage_id: &str) -> Result<i64, RuleError> {
    let data = campaign(package, stage_id)?;
    let mut max_kills = 0;
    if let Some(list) = data.list("BreakLadders") {
        for index in 0..list.len() {
            max_kills = max_kills.max(
                list.table(index)
                    .and_then(|entry| entry.i64("KillCnt"))
                    .unwrap_or(0),
            );
        }
    }
    for kind in [
        CampaignStageKind::Permanent,
        CampaignStageKind::Rotate,
        CampaignStageKind::Training,
    ] {
        if let Ok(gains) = gain_ladders(package, stage_id, kind) {
            max_kills = max_kills.max(gains.iter().map(|gain| gain.kill_cnt).max().unwrap_or(0));
        }
    }
    if max_kills <= 0 {
        return Err(RuleError::bad_request("剿灭歼灭数上限配置缺失"));
    }
    Ok(max_kills)
}

fn root_value(state: &mut PlayerState) -> Value {
    state
        .get(&["campaignsV2"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}

fn object_mut<'a>(root: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
    if !root.is_object() {
        *root = json!({});
    }
    let value = root
        .as_object_mut()
        .expect("object")
        .entry(key.to_string())
        .or_insert_with(|| json!({}));
    if !value.is_object() {
        *value = json!({});
    }
    value.as_object_mut().expect("object")
}

fn initial_total_fee(package: &Package) -> i64 {
    package
        .root_record("gamedata_const", "clz_Torappu_GameDataConsts")
        .and_then(|root| root.i64("InitCampaignTotalFee"))
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_TOTAL_FEE)
}

fn total_fee(root: &Value, package: &Package) -> i64 {
    root.get("campaignTotalFee")
        .and_then(Value::as_i64)
        .filter(|value| *value > 0)
        .unwrap_or_else(|| initial_total_fee(package))
}

fn current_fee(root: &Value) -> i64 {
    root.get("campaignCurrentFee")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0)
}

fn week_key(ts: i64) -> i64 {
    // 周一 04:00 UTC+8 = 周日 20:00 UTC。
    ((ts.saturating_add(4 * 3600)).div_euclid(86400) + 3).div_euclid(7)
}

fn budget(root: &Value, package: &Package, now: i64) -> (i64, i64, i64) {
    let last = root
        .get("lastRefreshTs")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let before = if last <= 0 || week_key(last) != week_key(now) {
        0
    } else {
        current_fee(root)
    };
    let total = total_fee(root, package);
    (before, total, total.saturating_sub(before).max(0))
}

pub fn campaign_budget(state: &mut PlayerState, package: &Package, now: i64) -> (i64, i64, i64) {
    budget(&root_value(state), package, now)
}

fn ensure_week(root: &mut Value, package: &Package, now: i64) {
    let (current, total, _) = budget(root, package, now);
    object_mut(root, "instances");
    object_mut(root, "missions");
    object_mut(root, "sweepMaxKills");
    root["campaignTotalFee"] = json!(total);
    root["campaignCurrentFee"] = json!(current);
    let last = root
        .get("lastRefreshTs")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if last <= 0 || week_key(last) != week_key(now) {
        root["lastRefreshTs"] = json!(now);
    }
}

fn increase_total(root: &mut Value, package: &Package, gain: i64) -> i64 {
    let gain = gain.max(0);
    let before = total_fee(root, package);
    let after = before.saturating_add(gain);
    root["campaignTotalFee"] = json!(after);
    after - before
}

fn add_fee(root: &mut Value, package: &Package, gain: i64) -> i64 {
    let before = current_fee(root);
    let gain = gain
        .max(0)
        .min(total_fee(root, package).saturating_sub(before).max(0));
    root["campaignCurrentFee"] = json!(before.saturating_add(gain));
    gain
}

fn in_period(entry: Record<'_>, now: i64) -> bool {
    let start = entry.i64("StartTs").unwrap_or(0);
    let end = entry.i64("EndTs").unwrap_or(0);
    start <= now && (end <= 0 || now <= end)
}

fn active_period<'a>(root: Record<'a>, field: &str, now: i64) -> Option<Record<'a>> {
    let list = root.list(field)?;
    (0..list.len())
        .filter_map(|index| list.table(index))
        .map(|entry| entry.table("Value").unwrap_or(entry))
        .filter(|entry| in_period(*entry, now))
        .max_by_key(|entry| entry.i64("StartTs").unwrap_or(0))
}

fn string_list(record: Record<'_>, field: &str) -> Vec<String> {
    let Some(list) = record.list(field) else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|index| list.str(index).map(str::to_string))
        .collect()
}

#[derive(Clone, Copy)]
struct ReturnTrainingWindow {
    start: i64,
    end: i64,
}

/// 原生今天开关和剩余天数来自可信玩家存档。没有回归权益时，不凭离线时间推导。
fn return_training_window(state: &mut PlayerState, now: i64) -> Option<ReturnTrainingWindow> {
    if state.get(&["backflow", "open"]).and_then(|v| v.as_bool()) != Some(true) {
        return None;
    }
    let current = state.get(&["backflow", "currentV2"])?;
    let start = current["start"].as_i64().filter(|ts| *ts > 0 && *ts <= now)?;
    let finish = current["finishTs"].as_i64().filter(|ts| *ts > start)?;
    let open = &current["campaignFullOpen"];
    if open["today"].as_bool() != Some(true) {
        return None;
    }
    let days = open["remain"].as_i64().and_then(|n| i32::try_from(n).ok())?;
    if days <= 0 {
        return None;
    }

    let end = if let Some(frozen) = crate::ext::ext_get(state, RETURN_WINDOW)
        .filter(|anchor| anchor["start"].as_i64() == Some(start))
    {
        frozen["end"].as_i64()?.min(finish)
    } else {
        // 首次读取导入权益时，按存档的登录游戏日计算，不从导入当天重新计满。
        let observed = state
            .get_i64(&["status", "lastOnlineTs"])
            .filter(|ts| *ts >= start && *ts <= now)
            .unwrap_or(start);
        crate::reset::latest_game_day_start(observed)
            .saturating_add(i64::from(days) * DAY_SECONDS)
            .min(finish)
    };
    Some(ReturnTrainingWindow { start, end })
}

fn refresh_return_training(
    state: &mut PlayerState,
    now: i64,
    window: Option<ReturnTrainingWindow>,
) -> Result<bool, RuleError> {
    let Some(window) = window else {
        return Ok(false);
    };
    let mut changed = crate::ext::ext_set(
        state,
        RETURN_WINDOW,
        json!({"start": window.start, "end": window.end}),
    )?;
    let game_day = crate::reset::latest_game_day_start(now);
    let seconds = window.end.saturating_sub(game_day).max(0);
    let remain = seconds.saturating_add(DAY_SECONDS - 1) / DAY_SECONDS;
    let active = now < window.end;
    let mut native = state.get(RETURN_OPEN).unwrap_or(Value::Null);
    if let Some(fields) = native.as_object_mut() {
        fields.insert("today".into(), json!(active));
        fields.insert("remain".into(), json!(if active { remain } else { 0 }));
        changed |= state.set_value(RETURN_OPEN, native)?;
    }
    Ok(changed)
}

/// 只有存在回流权益的账号才在高频状态同步中检查此窗口；到期那次也要下发关闭。
pub fn needs_return_training_refresh(state: &mut PlayerState, now: i64) -> bool {
    return_training_window(state, now).is_some()
}

/// 刷新临时根对象；调用方通过全部校验后再整体提交，拒绝请求不得顺手跨周写档。
fn refresh_root(
    root: &mut Value,
    package: &Package,
    now: i64,
    return_window: Option<ReturnTrainingWindow>,
) -> Result<(), RuleError> {
    ensure_week(root, package, now);
    let data = campaign_root(package).ok_or_else(|| RuleError::bad_request("剿灭开放配置缺失"))?;
    let permanent = active_period(data, "CampaignGroups", now);
    let rotate = active_period(data, "CampaignRotateStageOpenTimes", now);
    let training = active_period(data, "CampaignTrainingStageOpenTimes", now);
    let all_open = active_period(data, "CampaignTrainingAllOpenTimes", now);
    let permanent_stages = permanent
        .map(|entry| string_list(entry, "ActiveCamps"))
        .unwrap_or_default();
    let rotate_stage = rotate.and_then(|entry| entry.str("StageId")).unwrap_or("");
    let mut training_stages: std::collections::BTreeSet<String> = training
        .map(|entry| string_list(entry, "Stages"))
        .unwrap_or_default()
        .into_iter()
        .collect();
    if all_open.is_some() || return_window.is_some_and(|window| now < window.end) {
        // 公共／回流全开只包含已结束轮换的委托，当前委托和未来关卡保持原规则。
        if let Some(list) = data.list("CampaignRotateStageOpenTimes") {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let end = entry.i64("EndTs").unwrap_or(0);
                if end > 0 && end < now {
                    if let Some(stage_id) = entry.str("StageId") {
                        training_stages.insert(stage_id.to_string());
                    }
                }
            }
        }
    }
    training_stages.retain(|id| id != rotate_stage && !permanent_stages.contains(id));
    root["activeGroupId"] = json!(permanent
        .and_then(|entry| entry.str("GroupId"))
        .unwrap_or(""));
    let open = object_mut(root, "open");
    open.insert("permanent".to_string(), json!(permanent_stages));
    open.insert("rotate".to_string(), json!(rotate_stage));
    open.insert(
        "rGroup".to_string(),
        json!(rotate.and_then(|entry| entry.str("GroupId")).unwrap_or("")),
    );
    open.insert(
        "training".to_string(),
        json!(training_stages.into_iter().collect::<Vec<_>>()),
    );
    open.insert(
        "tGroup".to_string(),
        json!(training
            .and_then(|entry| entry.str("GroupId"))
            .unwrap_or("")),
    );
    open.insert(
        "tAllOpen".to_string(),
        json!(all_open
            .and_then(|entry| entry.str("GroupId"))
            .unwrap_or("")),
    );
    let mut mission_ids = package
        .keys(CAMPAIGN_TABLE, MISSIONS_CONTAINER)
        .unwrap_or_default();
    mission_ids.sort();
    for id in mission_ids {
        object_mut(root, "missions")
            .entry(id)
            .or_insert_with(|| json!(0));
    }
    Ok(())
}

/// 登录/同步刷新：官方开放时间表与周预算变化合并成一次 campaignsV2 写入。
pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<bool, RuleError> {
    let mut root = root_value(state);
    let before = root.clone();
    let return_window = return_training_window(state, now);
    refresh_root(&mut root, package, now, return_window)?;
    refresh_missions(&mut root, package, now);
    let seeded = seed_unlocked_campaigns(state, package, now, &root)?;
    let returned = refresh_return_training(state, now, return_window)?;
    let projected = root != before && state.set_value(&["campaignsV2"], root)?;
    Ok(seeded || returned || projected)
}

fn seed_unlocked_campaigns(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    root: &Value,
) -> Result<bool, RuleError> {
    let mut stages = std::collections::BTreeMap::new();
    for (key, kind) in [
        ("permanent", CampaignStageKind::Permanent),
        ("training", CampaignStageKind::Training),
    ] {
        if let Some(list) = root
            .get("open")
            .and_then(|open| open.get(key))
            .and_then(Value::as_array)
        {
            for id in list.iter().filter_map(Value::as_str) {
                stages.insert(id.to_string(), kind);
            }
        }
    }
    if let Some(id) = root
        .get("open")
        .and_then(|open| open.get("rotate"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
    {
        stages.insert(id.to_string(), CampaignStageKind::Rotate);
    }
    let mut changed = false;
    for (stage_id, kind) in stages {
        if state.contains(&["dungeon", "stages", &stage_id])
            || check_campaign_unlock(state, package, kind, &stage_id).is_err()
            || crate::battle::stage_not_open_yet(package, &stage_id, now)
        {
            continue;
        }
        // 与 battle::default_stage_state 一致，只补缺失图，不覆盖旧进度或战斗计数。
        changed |= state.set_value(
            &["dungeon", "stages", &stage_id],
            json!({
                "stageId": stage_id, "practiceTimes": 0, "completeTimes": 0, "startTimes": 0,
                "state": 0, "hasBattleReplay": 0, "noCostCnt": 0,
            }),
        )?;
    }
    Ok(changed)
}

fn commit_root(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    root: Value,
) -> Result<(), RuleError> {
    seed_unlocked_campaigns(state, package, now, &root)?;
    let return_window = return_training_window(state, now);
    refresh_return_training(state, now, return_window)?;
    state.set_value(&["campaignsV2"], root)?;
    Ok(())
}

fn rotation_active(package: &Package, now: i64, stage_id: &str) -> bool {
    let Some(list) =
        campaign_root(package).and_then(|root| root.list("CampaignRotateStageOpenTimes"))
    else {
        return false;
    };
    (0..list.len())
        .filter_map(|index| list.table(index))
        .any(|entry| entry.str("StageId") == Some(stage_id) && in_period(entry, now))
}

fn contains_stage(root: &Value, key: &str, stage_id: &str) -> bool {
    root.get("open")
        .and_then(|open| open.get(key))
        .and_then(Value::as_array)
        .map(|list| list.iter().any(|value| value.as_str() == Some(stage_id)))
        .unwrap_or(false)
}

fn stage_kind(
    root: &Value,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> Result<CampaignStageKind, RuleError> {
    campaign(package, stage_id)?;
    let kind = if contains_stage(root, "permanent", stage_id) {
        CampaignStageKind::Permanent
    } else if root
        .get("open")
        .and_then(|open| open.get("rotate"))
        .and_then(Value::as_str)
        == Some(stage_id)
        && rotation_active(package, now, stage_id)
    {
        CampaignStageKind::Rotate
    } else if contains_stage(root, "training", stage_id) {
        CampaignStageKind::Training
    } else {
        return Err(RuleError::bad_request("剿灭关卡当前未开放"));
    };
    // 是否开放由时间表决定；存在但为空的 GainLadders 使用客户端的零收益默认值。
    gain_ladders(package, stage_id, kind)?;
    Ok(kind)
}

fn check_campaign_unlock(
    state: &mut PlayerState,
    package: &Package,
    kind: CampaignStageKind,
    stage_id: &str,
) -> Result<(), RuleError> {
    let constants = campaign_root(package)
        .and_then(|root| root.table("CampaignConstTable"))
        .ok_or_else(|| RuleError::bad_request("剿灭解锁配置缺失"))?;
    let fields: &[&str] = if kind == CampaignStageKind::Permanent {
        &["SystemPreposedStage"]
    } else {
        &["SystemPreposedStage", "RotatePreposedStage"]
    };
    for field in fields {
        let required_stage = constants.str(field).unwrap_or("");
        // dungeon.stages 使用 PlayerStageState，PASS=2 / COMPLETE=3。
        if required_stage.is_empty()
            || state
                .get_i64(&["dungeon", "stages", required_stage, "state"])
                .unwrap_or(0)
                < 2
        {
            return Err(RuleError::bad_request("剿灭前置主线尚未通关"));
        }
    }
    // 客户端以 dungeon.stages 的存在表示已解锁；服务端按真实条件判断，旧档缺键由刷新补齐。
    let stage = crate::battle::resolve_stage(package, stage_id)
        .ok_or_else(|| RuleError::bad_request("剿灭关卡配置缺失"))?;
    if !crate::battle::stage_conditions_satisfied(state, &stage.unlock_conditions) {
        return Err(RuleError::bad_request("剿灭关卡前置条件尚未完成"));
    }
    Ok(())
}

/// 只读检查存档开放列表及轮换时间；不会把历史突破纪录当作开战资格。
pub fn validate_campaign_stage(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
) -> Result<CampaignStageKind, RuleError> {
    let mut root = root_value(state);
    refresh_root(&mut root, package, now, return_training_window(state, now))?;
    let kind = stage_kind(&root, package, now, stage_id)?;
    check_campaign_unlock(state, package, kind, stage_id)?;
    Ok(kind)
}

fn instance_max_kills(root: &Value, stage_id: &str) -> i64 {
    root.get("instances")
        .and_then(|instances| instances.get(stage_id))
        .and_then(|instance| instance.get("maxKills"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0)
}

fn mission_cfg(package: &Package, mission_id: &str, small_scale: bool) -> Option<(i64, i64)> {
    let record = package.record(CAMPAIGN_TABLE, MISSIONS_CONTAINER, mission_id)?;
    let target = record
        .list("Param")?
        .str(usize::from(small_scale))?
        .parse::<i64>()
        .ok()?;
    (target > 0).then_some((target, record.i64("BreakFeeAdd").unwrap_or(0).max(0)))
}

fn refresh_missions_for(root: &mut Value, package: &Package, stage_id: &str) {
    let Some(data) = package.record(CAMPAIGN_TABLE, CAMPAIGNS_CONTAINER, stage_id) else {
        return;
    };
    let small_scale = data.i64("IsSmallScale").unwrap_or(0) != 0;
    let max_kills = instance_max_kills(root, stage_id);
    let mut ids = package
        .keys(CAMPAIGN_TABLE, MISSIONS_CONTAINER)
        .unwrap_or_default();
    ids.sort();
    for id in ids {
        let Some((target, _)) = mission_cfg(package, &id, small_scale) else {
            continue;
        };
        let status = root
            .get("missions")
            .and_then(|missions| missions.get(&id))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if status == 0 && max_kills >= target {
            object_mut(root, "missions").insert(id, json!(1));
        }
    }
}

fn refresh_missions(root: &mut Value, package: &Package, now: i64) {
    let stage_id = root
        .get("open")
        .and_then(|open| open.get("rotate"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if rotation_active(package, now, &stage_id) {
        refresh_missions_for(root, package, &stage_id);
    }
}

/// 新版战斗结算入口；kind 必须来自本次开战快照，防止跨轮换重分类。
pub fn accrue_campaign_result(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    kind: CampaignStageKind,
    kills: i64,
    eligible_for_sweep: bool,
) -> Result<i64, RuleError> {
    let kills = kills.clamp(0, campaign_max_kills(package, stage_id)?);
    let gain = campaign_gain(package, stage_id, kind, kills)?;
    let mut root = root_value(state);
    refresh_root(&mut root, package, now, return_training_window(state, now))?;
    let instances = object_mut(&mut root, "instances");
    let instance = instances
        .entry(stage_id.to_string())
        .or_insert_with(|| json!({"maxKills":0,"rewardStatus":[]}));
    if !instance.is_object() {
        *instance = json!({"maxKills":0,"rewardStatus":[]});
    }
    let recorded = instance
        .get("maxKills")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if kills > recorded {
        instance["maxKills"] = json!(kills);
    }
    if kind == CampaignStageKind::Rotate {
        refresh_missions_for(&mut root, package, stage_id);
    }
    if eligible_for_sweep && kind != CampaignStageKind::Training {
        let sweep = object_mut(&mut root, "sweepMaxKills");
        let recorded = sweep.get(stage_id).and_then(Value::as_i64).unwrap_or(0);
        if kills > recorded {
            sweep.insert(stage_id.to_string(), json!(kills));
        }
    }
    let fee = add_fee(&mut root, package, gain.diamond_shd);
    commit_root(state, package, now, root)?;
    Ok(fee)
}

pub fn accrue_kills_with_sweep(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    kills: i64,
    eligible_for_sweep: bool,
) -> Result<i64, RuleError> {
    let kind = validate_campaign_stage(state, package, now, stage_id)?;
    accrue_campaign_result(
        state,
        package,
        now,
        stage_id,
        kind,
        kills,
        eligible_for_sweep,
    )
}

/// 无本次助战/代理信息的调用保守地只更新突破纪录，不开放扫荡纪录。
pub fn accrue_kills(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    kills: i64,
) -> Result<i64, RuleError> {
    accrue_kills_with_sweep(state, package, now, stage_id, kills, false)
}

/// 领取一次性突破物品，并永久提高周上限；同一请求内重复索引只处理一次。
pub fn break_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    index_list: &[i64],
) -> Result<BreakRewardOutcome, RuleError> {
    let ladders = legacy::ladders(package, stage_id)?;
    let mut root = root_value(state);
    refresh_root(&mut root, package, now, return_training_window(state, now))?;
    let max_kills = instance_max_kills(&root, stage_id);
    let instances = object_mut(&mut root, "instances");
    let instance = instances
        .entry(stage_id.to_string())
        .or_insert_with(|| json!({"maxKills":0,"rewardStatus":[]}));
    if !instance.is_object() {
        *instance = json!({"maxKills":0,"rewardStatus":[]});
    }
    if !instance
        .get("rewardStatus")
        .map(Value::is_array)
        .unwrap_or(false)
    {
        instance["rewardStatus"] = json!([]);
    }
    let status = instance["rewardStatus"].as_array_mut().expect("array");
    status.resize(status.len().max(ladders.len()), json!(0));
    let wanted: Vec<usize> = if index_list.is_empty() {
        (0..ladders.len()).collect()
    } else {
        index_list
            .iter()
            .filter_map(|index| usize::try_from(*index).ok())
            .filter(|index| *index < ladders.len())
            .collect()
    };
    let mut rewards = Vec::new();
    let mut fee = 0i64;
    let mut newly_claimed = false;
    for index in wanted {
        if status[index].as_i64().unwrap_or(0) != 0 || max_kills < ladders[index].kill_cnt {
            continue;
        }
        status[index] = json!(1);
        fee = fee.saturating_add(ladders[index].fee_add.max(0));
        rewards.extend(ladders[index].rewards.iter().cloned());
        newly_claimed = true;
    }
    let all_claimed = !ladders.is_empty()
        && status[..ladders.len()]
            .iter()
            .all(|value| value.as_i64() == Some(1));
    let fee_add = increase_total(&mut root, package, fee);
    commit_root(state, package, now, root)?;
    let items = grant_rewards(state, Some(package), now, &rewards)?;
    if newly_claimed && all_claimed {
        crate::mission::on_complete_break_reward(state, package)?;
    }
    Ok(BreakRewardOutcome {
        fee_add,
        items,
        all_claimed,
    })
}

/// 委托任务同样增加周上限；Param[0]/[1] 分别为普通/小型轮换委托门槛。
pub fn ex_mission_reward(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    mission_id: &str,
) -> Result<i64, RuleError> {
    let Some((_, fee)) = mission_cfg(package, mission_id, false) else {
        return Ok(0);
    };
    let mut root = root_value(state);
    refresh_root(&mut root, package, now, return_training_window(state, now))?;
    refresh_missions(&mut root, package, now);
    let status = root
        .get("missions")
        .and_then(|missions| missions.get(mission_id))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let fee_add = if status == 1 {
        object_mut(&mut root, "missions").insert(mission_id.to_string(), json!(2));
        increase_total(&mut root, package, fee)
    } else {
        0
    };
    commit_root(state, package, now, root)?;
    Ok(fee_add)
}

#[derive(Debug, Clone, Default)]
pub struct SweepOutcome {
    pub result: i64,
    pub current_fee_before: i64,
    pub current_fee_after: i64,
    pub diamond_rewards: Vec<GrantedItem>,
    pub rewards: Vec<GrantedItem>,
    pub ap_return: i64,
    pub exp_gain: i64,
    pub gold_gain: i64,
}

fn reject_sweep(before: i64) -> SweepOutcome {
    SweepOutcome {
        result: 1,
        current_fee_before: before,
        current_fee_after: before,
        ..SweepOutcome::default()
    }
}

fn valid_agent_instance(state: &mut PlayerState, item_id: &str, inst: &str, now: i64) -> bool {
    let count = state
        .get_i64(&["consumable", item_id, inst, "count"])
        .unwrap_or(0);
    let expires = state
        .get_i64(&["consumable", item_id, inst, "ts"])
        .unwrap_or(-1);
    count > 0 && (expires <= 0 || expires > now)
}

fn agent_instance(
    state: &mut PlayerState,
    item_id: &str,
    inst_id: Option<i64>,
    now: i64,
) -> Option<String> {
    if let Some(inst_id) = inst_id {
        if inst_id < 0 {
            return None;
        }
        let mut inst = inst_id.to_string();
        if inst_id == 0 && !state.contains(&["consumable", item_id, "0"]) {
            inst.clear();
        }
        return valid_agent_instance(state, item_id, &inst, now).then_some(inst);
    }
    let mut keys = state.object_keys(&["consumable", item_id])?;
    keys.sort_by_key(|key| {
        let expires = state
            .get_i64(&["consumable", item_id, key, "ts"])
            .unwrap_or(-1);
        (if expires > 0 { expires } else { i64::MAX }, key.clone())
    });
    keys.into_iter()
        .find(|inst| valid_agent_instance(state, item_id, inst, now))
}

/// 代理指挥只接受当前常驻/轮换委托及合格的 sweepMaxKills 纪录；收益与返还读官方阶梯。
pub fn battle_sweep(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    item_id: &str,
    inst_id: Option<i64>,
) -> Result<SweepOutcome, RuleError> {
    let mut root = root_value(state);
    refresh_root(&mut root, package, now, return_training_window(state, now))?;
    let (before, _, remaining) = budget(&root, package, now);
    let Ok(kind) = stage_kind(&root, package, now, stage_id) else {
        return Ok(reject_sweep(before));
    };
    if check_campaign_unlock(state, package, kind, stage_id).is_err() {
        return Ok(reject_sweep(before));
    }
    let sweep_start = campaign_root(package)
        .and_then(|root| root.table("CampaignConstTable"))
        .and_then(|table| table.i64("SweepStartTime"))
        .unwrap_or(i64::MAX);
    if kind == CampaignStageKind::Training || now < sweep_start || remaining <= 0 {
        return Ok(reject_sweep(before));
    }
    let kills = root
        .get("sweepMaxKills")
        .and_then(|sweep| sweep.get(stage_id))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if kills <= 0
        || crate::item::item_type_name(package, item_id).as_deref() != Some("EXTERMINATION_AGENT")
    {
        return Ok(reject_sweep(before));
    }
    let Some(inst) = agent_instance(state, item_id, inst_id, now) else {
        return Ok(reject_sweep(before));
    };
    let Some(stage) = package.record("stage_table", "Stages", stage_id) else {
        return Ok(reject_sweep(before));
    };
    let ap_cost = stage.i64("ApCost").unwrap_or(0).max(0);
    if legacy::effective_ap(state, now) < ap_cost {
        return Ok(reject_sweep(before));
    }
    let gains = gain_ladders(package, stage_id, kind)?;
    let Some(mut gain) = gains
        .iter()
        .rev()
        .find(|gain| gain.kill_cnt <= kills)
        .copied()
    else {
        return Ok(reject_sweep(before));
    };
    if gain.diamond_shd <= 0 {
        return Ok(reject_sweep(before));
    }
    // 本周只需较低收益档即可封顶时，按该档返还理智，避免仍收取全歼理智。
    if let Some(lower) = gains
        .iter()
        .find(|candidate| candidate.kill_cnt <= gain.kill_cnt && candidate.diamond_shd >= remaining)
    {
        gain = *lower;
    }
    let gained = gain.diamond_shd.min(remaining);
    let ap_return = gain.ap_return.min(ap_cost);
    let owned = state
        .get_i64(&["consumable", item_id, &inst, "count"])
        .unwrap_or(0);
    state.set_i64(&["consumable", item_id, &inst, "count"], owned - 1)?;
    if ap_cost > 0 {
        crate::item::grant_ap(state, now, ap_return - ap_cost)?;
        crate::mission::on_cost_ap(state, package, ap_cost - ap_return)?;
    }
    crate::mission::on_collection_battle(state, package, now, &crate::mission::CollectionBattle {
        stage_id,
        started_at: now,
        ap_spent: ap_cost - ap_return,
        rank: 3,
        kills,
        campaign: true,
        squad: &Value::Null,
    })?;
    ensure_week(&mut root, package, now);
    add_fee(&mut root, package, gained);
    commit_root(state, package, now, root)?;
    let diamond_rewards = grant_rewards(
        state,
        Some(package),
        now,
        &[RewardBundle::new("4003", gained, "DIAMOND_SHD")],
    )?;
    let rewards = grant_rewards(
        state,
        Some(package),
        now,
        &[RewardBundle::new("4001", gain.gold_gain, "GOLD")],
    )?;
    crate::battle::grant_player_exp(state, Some(package), gain.exp_gain)?;
    Ok(SweepOutcome {
        result: 0,
        current_fee_before: before,
        current_fee_after: before.saturating_add(gained),
        diamond_rewards,
        rewards,
        ap_return,
        exp_gain: gain.exp_gain,
        gold_gain: gain.gold_gain,
    })
}

/// 旧版 WAL 恢复专用。保持历史扣费、发奖和任务刷新语义，不用于新请求。
pub mod legacy {
    //! /campaignV2/* —— 剿灭作战（每周合成玉、突破奖励、委托任务、扫荡）。
    //!
    //! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/campaignV2：
    //!
    //! - 每周合成玉上限 = 存档 campaignsV2.campaignTotalFee（缺省 1800），每击杀 / 每档
    //!   breakFeeAdd 记 1 合成玉（DIAMOND_SHD 4003），每周一 04:00（UTC+8）重置；
    //! - getBreakReward：campaign_table.Campaigns[stageId].BreakLadders 逐档结算，
    //!   rewardStatus[index]=1 幂等，indexList 为空 = 一键领取全部已达标档，
    //!   档位 breakFeeAdd 计入本周进度（受剩余额度封顶）；
    //! - getExMissionReward：campaign_table.CampaignMissions 的 param[0] 为单次歼灭数门槛，
    //!   missions[id] 0（未达成）/1（待领）/2（已领）；battleFinish 缺失时改为领取前惰性刷新
    //!   0 → 1（跨全部委托取最大 maxKills），领取后置 2 并把 breakFeeAdd 计入本周进度；
    //! - battleSweep：需要该委托已有历史歼灭记录（maxKills > 0）、携带代理指挥卡
    //!   （EXTERMINATION_AGENT 消耗品实例）且理智足够；成功后扣 1 张卡、扣 StageTable.ApCost
    //!   理智，按 min(maxKills, 本周剩余额度) 发合成玉；任一前提不满足 → result=1 的空响应
    //!   （不消耗、不发奖）。
    //!
    //! 已知取舍（docs/design.md）：参考实现先扣卡后扣理智、不校验理智余额；本实现改为
    //! 「卡与理智都校验通过才消耗」，失败时不产生半结算。battleStart/battleFinish 需要战斗
    //! 内核，不在本模块范围。

    use dtnext_data::{Package, Record};
    use dtnext_state::PlayerState;
    use serde_json::{json, Map, Value};

    use crate::grant::{grant_rewards, RewardBundle};
    use crate::{GrantedItem, RuleError};

    const CAMPAIGN_TABLE: &str = "campaign_table";
    const CAMPAIGNS_CONTAINER: &str = "Campaigns";
    const MISSIONS_CONTAINER: &str = "CampaignMissions";
    const STAGE_TABLE: &str = "stage_table";
    const STAGES_CONTAINER: &str = "Stages";
    const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
    const AGENT_ITEM_TYPE: &str = "EXTERMINATION_AGENT";
    const DIAMOND_SHD_ID: &str = "4003";
    const DIAMOND_SHD_TYPE: &str = "DIAMOND_SHD";
    /// 每周上限缺省值（官服存档 campaignTotalFee=1800）。
    const DEFAULT_TOTAL_FEE: i64 = 1800;
    /// 周刷新边界：官方每周一 04:00（UTC+8）→ 平移 4h 后按 UTC ISO 周比较。
    const WEEK_REFRESH_OFFSET_SECS: i64 = 4 * 3600;

    // ---------------------------------------------------------------------------
    // 内容包读取
    // ---------------------------------------------------------------------------

    fn enum_type(package: &Package, value: i64) -> String {
        package
            .enum_name(ITEM_TYPE_ENUM, value)
            .unwrap_or("MATERIAL")
            .to_string()
    }

    fn bundle_of(package: &Package, bundle: Record<'_>) -> RewardBundle {
        RewardBundle {
            id: bundle.str("Id").unwrap_or("").to_string(),
            count: bundle.i64("Count").unwrap_or(0),
            item_type: enum_type(package, bundle.i64("Type").unwrap_or(0)),
        }
    }

    fn bundles_of(package: &Package, list: Option<dtnext_data::List<'_>>) -> Vec<RewardBundle> {
        let Some(list) = list else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(list.len());
        for index in 0..list.len() {
            if let Some(bundle) = list.table(index) {
                out.push(bundle_of(package, bundle));
            }
        }
        out
    }

    /// 一档突破奖励。
    pub(super) struct Ladder {
        pub(super) kill_cnt: i64,
        pub(super) fee_add: i64,
        pub(super) rewards: Vec<RewardBundle>,
    }

    pub(super) fn ladders(package: &Package, stage_id: &str) -> Result<Vec<Ladder>, RuleError> {
        let record = package
            .record(CAMPAIGN_TABLE, CAMPAIGNS_CONTAINER, stage_id)
            .ok_or_else(|| RuleError::bad_request(format!("未知剿灭委托：{stage_id}")))?;
        let Some(list) = record.list("BreakLadders") else {
            return Ok(Vec::new());
        };
        let mut out = Vec::with_capacity(list.len());
        for index in 0..list.len() {
            let Some(entry) = list.table(index) else {
                continue;
            };
            out.push(Ladder {
                kill_cnt: entry.i64("KillCnt").unwrap_or(0),
                fee_add: entry.i64("BreakFeeAdd").unwrap_or(0),
                rewards: bundles_of(package, entry.list("Rewards")),
            });
        }
        Ok(out)
    }

    /// 委托任务配置：单次歼灭门槛 + 计入本周进度的合成玉。
    fn mission_cfg(package: &Package, mission_id: &str) -> Option<(i64, i64)> {
        let record = package.record(CAMPAIGN_TABLE, MISSIONS_CONTAINER, mission_id)?;
        let target = record
            .list("Param")
            .and_then(|list| list.str(0))
            .and_then(|text| text.parse::<i64>().ok())
            .unwrap_or(0);
        Some((target, record.i64("BreakFeeAdd").unwrap_or(0)))
    }

    // ---------------------------------------------------------------------------
    // campaignsV2 存档操作（整对象读改写：rewardStatus 是数组，属于 Raw 叶子）
    // ---------------------------------------------------------------------------

    fn root_value(state: &mut PlayerState) -> Value {
        match state.get(&["campaignsV2"]) {
            Some(value) if value.is_object() => value,
            _ => Value::Object(Map::new()),
        }
    }

    fn write_root(state: &mut PlayerState, root: &Value) -> Result<bool, RuleError> {
        Ok(state.set_value(&["campaignsV2"], root.clone())?)
    }

    fn objects<'a>(root: &'a mut Value, key: &str) -> &'a mut Map<String, Value> {
        if !root.is_object() {
            *root = Value::Object(Map::new());
        }
        let map = root.as_object_mut().expect("ensured object");
        map.entry(key.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !map[key].is_object() {
            map.insert(key.to_string(), Value::Object(Map::new()));
        }
        map.get_mut(key)
            .and_then(Value::as_object_mut)
            .expect("ensured object")
    }

    fn total_fee(root: &Value) -> i64 {
        match root.get("campaignTotalFee").and_then(Value::as_i64) {
            Some(value) if value > 0 => value,
            _ => DEFAULT_TOTAL_FEE,
        }
    }

    fn current_fee(root: &Value) -> i64 {
        root.get("campaignCurrentFee")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    /// 平移后的 ISO 周序号（周一为一周起点）。
    fn week_key(ts: i64) -> i64 {
        let days = (ts + WEEK_REFRESH_OFFSET_SECS).div_euclid(86400);
        (days + 3).div_euclid(7)
    }

    fn is_stale_week(last_refresh: i64, now: i64) -> bool {
        last_refresh <= 0 || week_key(last_refresh) != week_key(now)
    }

    /// 确保 campaignsV2 结构存在并按周重置；返回是否发生了写入。
    fn ensure_week(root: &mut Value, now: i64) -> bool {
        let mut changed = false;
        {
            let map = objects(root, "instances");
            let _ = map;
        }
        if total_fee(root)
            != root
                .get("campaignTotalFee")
                .and_then(Value::as_i64)
                .unwrap_or(0)
        {
            root.as_object_mut()
                .expect("root object")
                .insert("campaignTotalFee".to_string(), json!(DEFAULT_TOTAL_FEE));
            changed = true;
        }
        if root
            .get("campaignCurrentFee")
            .and_then(Value::as_i64)
            .is_none()
        {
            root.as_object_mut()
                .expect("root object")
                .insert("campaignCurrentFee".to_string(), json!(0));
            changed = true;
        }
        let last = root
            .get("lastRefreshTs")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if is_stale_week(last, now) {
            root.as_object_mut()
                .expect("root object")
                .insert("campaignCurrentFee".to_string(), json!(0));
            root.as_object_mut()
                .expect("root object")
                .insert("lastRefreshTs".to_string(), json!(now));
            changed = true;
        }
        changed
    }

    /// 只读周预算：跨周时本周已累计视为 0（不写档）。
    fn budget_read(root: &Value, now: i64) -> (i64, i64, i64) {
        let total = total_fee(root);
        let last = root
            .get("lastRefreshTs")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let before = if is_stale_week(last, now) {
            0
        } else {
            current_fee(root)
        };
        (before, total, (total - before).max(0))
    }

    fn instance_max_kills(root: &Value, stage_id: &str) -> i64 {
        root.get("instances")
            .and_then(|value| value.get(stage_id))
            .and_then(|value| value.get("maxKills"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    /// 历史最高单次歼灭数（跨全部委托）。
    fn overall_max_kills(root: &Value) -> i64 {
        root.get("instances")
            .and_then(Value::as_object)
            .map(|instances| {
                instances
                    .values()
                    .filter_map(|entry| entry.get("maxKills").and_then(Value::as_i64))
                    .max()
                    .unwrap_or(0)
            })
            .unwrap_or(0)
    }

    /// 把已达标但仍是 0 的委托任务置 1（参考实现由 battleFinish 触发）。
    fn refresh_missions(root: &mut Value, package: &Package) -> bool {
        let max_kills = overall_max_kills(root);
        let ids = package
            .keys(CAMPAIGN_TABLE, MISSIONS_CONTAINER)
            .unwrap_or_default();
        let mut achieved: Vec<(String, i64)> = Vec::new();
        for id in ids {
            let Some((target, _)) = mission_cfg(package, &id) else {
                continue;
            };
            if target <= 0 || max_kills < target {
                continue;
            }
            let current = root
                .get("missions")
                .and_then(|value| value.get(&id))
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if current == 0 {
                achieved.push((id, target));
            }
        }
        if achieved.is_empty() {
            return false;
        }
        let missions = objects(root, "missions");
        for (id, _) in achieved {
            missions.insert(id, json!(1));
        }
        true
    }

    fn add_fee(root: &mut Value, gain: i64) -> i64 {
        if gain <= 0 {
            return 0;
        }
        let current = current_fee(root);
        let remaining = (total_fee(root) - current).max(0);
        let added = gain.min(remaining);
        if added > 0 {
            root.as_object_mut()
                .expect("root object")
                .insert("campaignCurrentFee".to_string(), json!(current + added));
        }
        added
    }

    /// 剿灭战斗结算：累计单次歼灭数、刷新委托任务、把击杀计入本周合成玉进度。
    ///
    /// 参考实现 app/game/modules/campaignV2/accrue.ts 的 `accrueCampaignKills`：
    /// 每周上限 campaignTotalFee（缺省 1800），跨周先重置；击杀数同时写入
    /// `instances[stageId].maxKills`（取最大值）并触发委托任务 0→1 刷新。
    /// 返回实际计入本周进度（= 应发放 4003 合成玉）的数量，发放在调用方。
    pub fn accrue_kills(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage_id: &str,
        kills: i64,
    ) -> Result<i64, RuleError> {
        let kills = kills.max(0);
        let mut root = root_value(state);
        let changed = ensure_week(&mut root, now);
        {
            let instances = objects(&mut root, "instances");
            instances
                .entry(stage_id.to_string())
                .or_insert_with(|| json!({ "maxKills": 0, "rewardStatus": [] }));
            let inst = instances
                .get_mut(stage_id)
                .and_then(Value::as_object_mut)
                .expect("ensured campaign instance");
            let recorded = inst.get("maxKills").and_then(Value::as_i64).unwrap_or(0);
            if kills > recorded {
                inst.insert("maxKills".to_string(), json!(kills));
            }
        }
        let refreshed = refresh_missions(&mut root, package);
        let gained = if kills > 0 {
            add_fee(&mut root, kills)
        } else {
            0
        };
        if changed || refreshed || kills > 0 {
            write_root(state, &root)?;
        }
        Ok(gained)
    }

    // ---------------------------------------------------------------------------
    // 端点实现
    // ---------------------------------------------------------------------------

    /// getBreakReward 的结果。
    #[derive(Debug, Clone, Default)]
    pub struct BreakRewardOutcome {
        pub fee_add: i64,
        pub items: Vec<GrantedItem>,
        pub all_claimed: bool,
    }

    /// /campaignV2/getBreakReward：按档位领取突破奖励。
    pub fn break_reward(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage_id: &str,
        index_list: &[i64],
    ) -> Result<BreakRewardOutcome, RuleError> {
        let ladders = ladders(package, stage_id)?;
        let mut root = root_value(state);
        let mut changed = ensure_week(&mut root, now);
        let max_kills;
        let status: Vec<i64>;
        {
            let instances = objects(&mut root, "instances");
            instances
                .entry(stage_id.to_string())
                .or_insert_with(|| json!({ "maxKills": 0, "rewardStatus": [] }));
            let inst = instances
                .get_mut(stage_id)
                .and_then(Value::as_object_mut)
                .expect("ensured campaign instance");
            if inst.get("maxKills").and_then(Value::as_i64).is_none() {
                inst.insert("maxKills".to_string(), json!(0));
            }
            max_kills = inst.get("maxKills").and_then(Value::as_i64).unwrap_or(0);
            if !inst
                .get("rewardStatus")
                .map(Value::is_array)
                .unwrap_or(false)
            {
                inst.insert("rewardStatus".to_string(), json!([]));
            }
            let list = inst
                .get_mut("rewardStatus")
                .and_then(Value::as_array_mut)
                .expect("ensured rewardStatus");
            while list.len() < ladders.len() {
                list.push(json!(0));
            }
            status = list
                .iter()
                .map(|value| value.as_i64().unwrap_or(0))
                .collect();
        }
        let wanted: Vec<usize> = if index_list.is_empty() {
            (0..ladders.len())
                .filter(|index| max_kills >= ladders[*index].kill_cnt)
                .collect()
        } else {
            index_list
                .iter()
                .map(|index| *index as usize)
                .filter(|index| *index < ladders.len())
                .collect()
        };
        let mut rewards: Vec<RewardBundle> = Vec::new();
        let mut fee_gain = 0i64;
        let mut claimed = vec![false; ladders.len()];
        for index in wanted {
            if status[index] != 0 || max_kills < ladders[index].kill_cnt {
                continue;
            }
            claimed[index] = true;
            fee_gain += ladders[index].fee_add;
            rewards.extend(ladders[index].rewards.iter().cloned());
            changed = true;
        }
        {
            let instances = objects(&mut root, "instances");
            let inst = instances
                .get_mut(stage_id)
                .and_then(Value::as_object_mut)
                .expect("ensured campaign instance");
            let list = inst
                .get_mut("rewardStatus")
                .and_then(Value::as_array_mut)
                .expect("ensured rewardStatus");
            for (index, flag) in claimed.iter().enumerate() {
                if *flag {
                    list[index] = json!(1);
                }
            }
        }
        let fee_add = add_fee(&mut root, fee_gain);
        let all_claimed = !ladders.is_empty()
            && root
                .get("instances")
                .and_then(|value| value.get(stage_id))
                .and_then(|value| value.get("rewardStatus"))
                .and_then(Value::as_array)
                .map(|list| list.iter().all(|value| value.as_i64() == Some(1)))
                .unwrap_or(false);
        if changed {
            write_root(state, &root)?;
        }
        let items = grant_rewards(state, Some(package), now, &rewards)?;
        if fee_add > 0 {
            let fee = [RewardBundle::new(DIAMOND_SHD_ID, fee_add, DIAMOND_SHD_TYPE)];
            grant_rewards(state, Some(package), now, &fee)?;
        }
        // 任务事件：领取全部突破奖励（参考实现 campaign-sweep.ts 在 allClaimed 时 emit CompleteBreakReward）。
        if all_claimed {
            crate::mission::on_complete_break_reward(state, package)?;
        }
        Ok(BreakRewardOutcome {
            fee_add,
            items,
            all_claimed,
        })
    }

    /// /campaignV2/getExMissionReward：领取委托任务奖励，返回计入本周进度的合成玉。
    pub fn ex_mission_reward(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        mission_id: &str,
    ) -> Result<i64, RuleError> {
        let Some((_, fee)) = mission_cfg(package, mission_id) else {
            return Ok(0);
        };
        let mut root = root_value(state);
        let mut changed = ensure_week(&mut root, now);
        changed |= refresh_missions(&mut root, package);
        let status = root
            .get("missions")
            .and_then(|value| value.get(mission_id))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if status != 1 {
            if changed {
                write_root(state, &root)?;
            }
            return Ok(0);
        }
        {
            let missions = objects(&mut root, "missions");
            missions.insert(mission_id.to_string(), json!(2));
        }
        let fee_add = add_fee(&mut root, fee);
        write_root(state, &root)?;
        if fee_add > 0 {
            let fee = [RewardBundle::new(DIAMOND_SHD_ID, fee_add, DIAMOND_SHD_TYPE)];
            grant_rewards(state, Some(package), now, &fee)?;
        }
        Ok(fee_add)
    }

    /// battleSweep 的结果（响应里本模块负责的字段）。
    #[derive(Debug, Clone, Default)]
    pub struct SweepOutcome {
        pub result: i64,
        pub current_fee_before: i64,
        pub current_fee_after: i64,
        pub diamond_rewards: Vec<GrantedItem>,
    }

    impl SweepOutcome {
        fn reject(before: i64) -> Self {
            Self {
                result: 1,
                current_fee_before: before,
                current_fee_after: before,
                diamond_rewards: Vec::new(),
            }
        }
    }

    /// 自然恢复后的理智（不写档）。
    pub(super) fn effective_ap(state: &mut PlayerState, now: i64) -> i64 {
        let mut cur = state.get_i64(&["status", "ap"]).unwrap_or(0);
        let max = state.get_i64(&["status", "maxAp"]).unwrap_or(0);
        let last = state.get_i64(&["status", "lastApAddTime"]).unwrap_or(now);
        if max > 0 && cur < max {
            let natural = (now - last).div_euclid(360).max(0);
            cur = cur.saturating_add(natural).min(max);
        }
        cur
    }

    /// 选中的代理指挥卡实例（请求 instId 优先，否则取第一个仍有存量的实例）。
    fn agent_instance(
        state: &mut PlayerState,
        item_id: &str,
        inst_id: Option<i64>,
    ) -> Option<String> {
        if let Some(inst) = inst_id {
            let key = inst.to_string();
            let count = state
                .get_i64(&["consumable", item_id, key.as_str(), "count"])
                .unwrap_or(0);
            if count > 0 {
                return Some(key);
            }
            return None;
        }
        let keys = state.object_keys(&["consumable", item_id])?;
        for key in keys {
            let count = state
                .get_i64(&["consumable", item_id, key.as_str(), "count"])
                .unwrap_or(0);
            if count > 0 {
                return Some(key);
            }
        }
        None
    }

    /// /campaignV2/battleSweep：消耗代理指挥卡与理智，按历史最高歼灭数结算合成玉。
    pub fn battle_sweep(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage_id: &str,
        item_id: &str,
        inst_id: Option<i64>,
    ) -> Result<SweepOutcome, RuleError> {
        let root = root_value(state);
        let (before, _total, _remaining) = budget_read(&root, now);
        let max_kills = instance_max_kills(&root, stage_id);
        let stage = package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id);
        if stage.is_none() || max_kills <= 0 {
            return Ok(SweepOutcome::reject(before));
        }
        let stage = stage.expect("checked Some");
        if item_id.is_empty() {
            return Ok(SweepOutcome::reject(before));
        }
        if crate::item::item_type_name(package, item_id).as_deref() != Some(AGENT_ITEM_TYPE) {
            return Ok(SweepOutcome::reject(before));
        }
        let Some(inst) = agent_instance(state, item_id, inst_id) else {
            return Ok(SweepOutcome::reject(before));
        };
        let ap_cost = stage.i64("ApCost").unwrap_or(0).max(0);
        if ap_cost > 0 && effective_ap(state, now) < ap_cost {
            return Ok(SweepOutcome::reject(before));
        }
        // 前提全部满足后才开始写档：先扣卡，再扣理智。
        let owned = state
            .get_i64(&["consumable", item_id, inst.as_str(), "count"])
            .unwrap_or(0);
        state.set_i64(
            &["consumable", item_id, inst.as_str(), "count"],
            owned.saturating_sub(1),
        )?;
        if ap_cost > 0 {
            crate::item::grant_ap(state, now, -ap_cost)?;
        }
        let mut root = root_value(state);
        ensure_week(&mut root, now);
        let current = current_fee(&root);
        let gained = max_kills.min((total_fee(&root) - current).max(0));
        let after = current + gained;
        root.as_object_mut()
            .expect("root object")
            .insert("campaignCurrentFee".to_string(), json!(after));
        write_root(state, &root)?;
        let diamond_rewards = if gained > 0 {
            let rewards = [RewardBundle::new(DIAMOND_SHD_ID, gained, DIAMOND_SHD_TYPE)];
            grant_rewards(state, Some(package), now, &rewards)?
        } else {
            Vec::new()
        };
        Ok(SweepOutcome {
            result: 0,
            current_fee_before: current,
            current_fee_after: after,
            diamond_rewards,
        })
    }
}
