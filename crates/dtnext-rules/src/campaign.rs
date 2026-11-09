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
struct Ladder {
    kill_cnt: i64,
    fee_add: i64,
    rewards: Vec<RewardBundle>,
}

fn ladders(package: &Package, stage_id: &str) -> Result<Vec<Ladder>, RuleError> {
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
    if total_fee(root) != root.get("campaignTotalFee").and_then(Value::as_i64).unwrap_or(0) {
        root.as_object_mut()
            .expect("root object")
            .insert("campaignTotalFee".to_string(), json!(DEFAULT_TOTAL_FEE));
        changed = true;
    }
    if root.get("campaignCurrentFee").and_then(Value::as_i64).is_none() {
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
        if !inst.get("rewardStatus").map(Value::is_array).unwrap_or(false) {
            inst.insert("rewardStatus".to_string(), json!([]));
        }
        let list = inst
            .get_mut("rewardStatus")
            .and_then(Value::as_array_mut)
            .expect("ensured rewardStatus");
        while list.len() < ladders.len() {
            list.push(json!(0));
        }
        status = list.iter().map(|value| value.as_i64().unwrap_or(0)).collect();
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
        let fee = [RewardBundle::new(
            DIAMOND_SHD_ID,
            fee_add,
            DIAMOND_SHD_TYPE,
        )];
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
        let fee = [RewardBundle::new(
            DIAMOND_SHD_ID,
            fee_add,
            DIAMOND_SHD_TYPE,
        )];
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
fn effective_ap(state: &mut PlayerState, now: i64) -> i64 {
    let mut cur = state.get_i64(&["status", "ap"]).unwrap_or(0);
    let max = state.get_i64(&["status", "maxAp"]).unwrap_or(0);
    let last = state
        .get_i64(&["status", "lastApAddTime"])
        .unwrap_or(now);
    if max > 0 && cur < max {
        let natural = (now - last).div_euclid(360).max(0);
        cur = cur.saturating_add(natural).min(max);
    }
    cur
}

/// 选中的代理指挥卡实例（请求 instId 优先，否则取第一个仍有存量的实例）。
fn agent_instance(state: &mut PlayerState, item_id: &str, inst_id: Option<i64>) -> Option<String> {
    if let Some(inst) = inst_id {
        let key = inst.to_string();
        let count = state.get_i64(&["consumable", item_id, key.as_str(), "count"]).unwrap_or(0);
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
        let rewards = [RewardBundle::new(
            DIAMOND_SHD_ID,
            gained,
            DIAMOND_SHD_TYPE,
        )];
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
