//! /quest/* —— 编队、剧情/隐藏关卡、特殊关卡与主线奖励结算。
//!
//! 语义对齐参考实现 D:/develop/DoctorateTs/app/game/modules/quest：
//!
//! - squadFormation：编队必须存在、槽位干员实例必须存在，写归一化后的 slots；
//! - changeSquadName：编队存在则写 name；
//! - unlockHideStage：关卡必须在 StageTable.Stages，写 dungeon.hideStages[id].unlock = 1；
//! - finishStoryStage：只接受 `StageData.IsStoryOnly` 的剧情关（否则 result=1 且不写档）；
//!   开放窗口未到的剧情关同样拒绝；首通把 state 置 3 并发放 `StageDropInfo.DisplayDetailRewards`
//!   中 DropType∈{1,8} 的首通掉落（st_/act*_st0x 剧情关实测为 4002 至纯源石 ×1），
//!   解锁链扫描已接入（crate::battle::scan_unlock_chain，只从本次结算关卡出发）；
//! - getCowLevelReward：奖励声明在 StageTable.Stages[id].S_extraInfo[0].Rewards，
//!   物品类型由 ItemTable.Items[id].ItemType 权威取值；任一物品缺定义整批拒发（fail-closed，
//!   不写已领标记）；dungeon.cowLevel[id] 已存在 → 幂等空奖励；
//! - getMainlineRecordRewards：ZoneTable.ZoneRecordGroupedData[zoneId].Records[]，
//!   节点绑定关全部通关（dungeon.stages[bind].state >= 1）才整节点发奖并写
//!   mainline.record[recordId] = 1；
//! - getMainlineCache：把 mainline.cache 发放并清空（脏条目跳过，不吞其余缓存）。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::{grant_rewards, RewardBundle};
use crate::{GrantedItem, RuleError};

const STAGE_TABLE: &str = "stage_table";
const STAGE_CONTAINER: &str = "Stages";
const ITEM_TABLE: &str = "item_table";
const ITEM_CONTAINER: &str = "Items";
const ZONE_TABLE: &str = "zone_table";
const ZONE_RECORD_CONTAINER: &str = "ZoneRecordGroupedData";
/// ItemBundle.Type 用的枚举（减少重复字面量）。
const ITEM_TYPE_ENUM: &str = crate::item::ITEM_TYPE_ENUM;
/// 干员职业枚举（CharacterData.Profession）。
pub const PROFESSION_ENUM: &str = "enum__Torappu_ProfessionCategory";

// ---------------------------------------------------------------------------
// 编队
// ---------------------------------------------------------------------------

/// 编队槽位（归一化后写回存档的形状，字段对齐客户端 PlayerSquadItem）。
#[derive(Debug, Clone, PartialEq)]
pub struct SquadSlot {
    pub char_inst_id: i64,
    pub skill_index: i64,
    pub current_equip: Option<String>,
    pub current_tmpl: Option<String>,
    pub tmpl: Option<Value>,
}

/// 把请求里的 slots 数组解析成槽位（类型不符 → 400）。
pub fn parse_slots(slots: &Value) -> Result<Vec<SquadSlot>, RuleError> {
    let Some(items) = slots.as_array() else {
        return Err(RuleError::bad_request("slots 必须是数组"));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(char_inst_id) = item.get("charInstId").and_then(Value::as_i64) else {
            return Err(RuleError::bad_request("编队槽位缺少 charInstId"));
        };
        let skill_index = item.get("skillIndex").and_then(Value::as_i64).unwrap_or(0);
        let current_equip = item
            .get("currentEquip")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string);
        let current_tmpl = item
            .get("currentTmpl")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string);
        let tmpl = match item.get("tmpl") {
            Some(Value::Object(map)) => Some(Value::Object(map.clone())),
            _ => None,
        };
        out.push(SquadSlot {
            char_inst_id,
            skill_index,
            current_equip,
            current_tmpl,
            tmpl,
        });
    }
    Ok(out)
}

fn slot_json(slot: &SquadSlot) -> Value {
    let mut map = Map::new();
    map.insert("charInstId".to_string(), json!(slot.char_inst_id));
    map.insert("skillIndex".to_string(), json!(slot.skill_index));
    map.insert(
        "currentEquip".to_string(),
        match &slot.current_equip {
            Some(id) => Value::String(id.clone()),
            None => Value::Null,
        },
    );
    if let Some(current_tmpl) = &slot.current_tmpl {
        map.insert("currentTmpl".to_string(), Value::String(current_tmpl.clone()));
    }
    if let Some(tmpl) = &slot.tmpl {
        map.insert("tmpl".to_string(), tmpl.clone());
    }
    Value::Object(map)
}

/// /quest/squadFormation：编队存在 + 干员实例存在 → 写归一化槽位。
pub fn squad_formation(
    state: &mut PlayerState,
    package: Option<&Package>,
    squad_id: i64,
    slots_json: &Value,
) -> Result<bool, RuleError> {
    let slots = parse_slots(slots_json)?;
    let key = squad_id.to_string();
    if state.get(&["troop", "squads", key.as_str()]).is_none() {
        return Err(RuleError::bad_request(format!("编队不存在：{squad_id}")));
    }
    for slot in &slots {
        let inst = slot.char_inst_id.to_string();
        if !state.contains(&["troop", "chars", inst.as_str()]) {
            return Err(RuleError::bad_request(format!(
                "未知干员实例: {}",
                slot.char_inst_id
            )));
        }
    }
    let value = Value::Array(slots.iter().map(slot_json).collect());
    state.set_value(&["troop", "squads", key.as_str(), "slots"], value)?;
    // 任务事件：保存编队（SquadFormation），每次成功保存计 1。
    if let Some(package) = package {
        crate::mission::on_squad_formation(state, package)?;
    }
    Ok(true)
}

/// /quest/changeSquadName：编队存在 → 写 name。
pub fn change_squad_name(
    state: &mut PlayerState,
    package: Option<&Package>,
    squad_id: i64,
    name: &str,
) -> Result<bool, RuleError> {
    let key = squad_id.to_string();
    if state.get(&["troop", "squads", key.as_str()]).is_none() {
        return Err(RuleError::bad_request(format!("编队不存在：{squad_id}")));
    }
    let changed = state.set_value(
        &["troop", "squads", key.as_str(), "name"],
        Value::String(name.to_string()),
    )?;
    // 任务事件：编队改名（ChangeSquadName），每次成功改名计 1。
    if let Some(package) = package {
        crate::mission::on_change_squad_name(state, package)?;
    }
    Ok(changed)
}

// ---------------------------------------------------------------------------
// 关卡存在性与隐藏关卡
// ---------------------------------------------------------------------------

fn stage_record<'a>(package: &'a Package, stage_id: &str) -> Option<Record<'a>> {
    package.record(STAGE_TABLE, STAGE_CONTAINER, stage_id)
}

/// 关卡 id 是否能在 StageTable 解析（fail-closed 判据）。
pub fn stage_known(package: Option<&Package>, stage_id: &str) -> bool {
    match package {
        Some(package) => stage_record(package, stage_id).is_some(),
        None => false,
    }
}

/// /quest/unlockHideStage：写 dungeon.hideStages[id].unlock = 1。
pub fn unlock_hide_stage(
    state: &mut PlayerState,
    package: Option<&Package>,
    stage_id: &str,
) -> Result<bool, RuleError> {
    if !stage_known(package, stage_id) {
        return Err(RuleError::bad_request(format!("未知关卡: {stage_id}")));
    }
    let changed = state.set_i64(&["dungeon", "hideStages", stage_id, "unlock"], 1)?;
    Ok(changed)
}

// ---------------------------------------------------------------------------
// 内容包奖励读取
// ---------------------------------------------------------------------------

/// ItemTable.Items[id].ItemType → 物品类型枚举名（内容包权威来源）。
fn item_table_type(package: &Package, item_id: &str) -> Option<String> {
    let record = package.record(ITEM_TABLE, ITEM_CONTAINER, item_id)?;
    let raw = record.i64("ItemType")?;
    package.enum_name(ITEM_TYPE_ENUM, raw).map(str::to_string)
}

/// ItemBundle 记录 → 可发放奖励（物品类型优先 ItemTable，回退记录里的数值枚举）。
fn bundle_from_record(package: &Package, record: &Record) -> Option<RewardBundle> {
    let id = record.str("Id").unwrap_or("").to_string();
    if id.is_empty() {
        return None;
    }
    let count = record.i64("Count").unwrap_or(1).max(1);
    let item_type = item_table_type(package, &id).or_else(|| {
        record
            .i64("Type")
            .and_then(|raw| package.enum_name(ITEM_TYPE_ENUM, raw))
            .map(str::to_string)
    })?;
    Some(RewardBundle::new(id, count, item_type))
}

/// 读一段 ItemBundle 列表（缺字段的记录跳过）。
fn bundles_of(package: &Package, list: Option<dtnext_data::List<'_>>) -> Vec<RewardBundle> {
    let Some(list) = list else { return Vec::new() };
    let mut out = Vec::new();
    for index in 0..list.len() {
        if let Some(record) = list.table(index) {
            if let Some(bundle) = bundle_from_record(package, &record) {
                out.push(bundle);
            }
        }
    }
    out
}

/// 剧情首通奖励的掉落类型（`StageDropInfo.DisplayDetailRewards[].DropType`，与战斗内核
/// FIRST_CLEAR_DROP_TYPES 同口径：1 = 固定首通、8 = 首通源石）。
const STORY_FIRST_CLEAR_DROP_TYPES: [i64; 2] = [1, 8];

/// 剧情关首通奖励：`StageDropInfo.DisplayDetailRewards` 中 DropType∈{1,8} 的条目（各 1 件）。
///
/// 内容包实测（2.7.71）：208 个 `IsStoryOnly` 关卡里 197 个的首通掉落恰为「4002 至纯源石 ×1」
/// （`st_*` 与 `act*_st0x` 剧情关），其余 11 个 `spst_*` 特殊关没有 DisplayDetailRewards，
/// 奖励写在 `S_extraInfo[0].Rewards` 里、走 `/quest/getCowLevelReward` 发放，这里不重复发。
///
/// 旧实现读的是 `SixStarDisplayRewardList`（六星关展示奖励，90 关全是 main_15-* 及其 `#s`），
/// 与剧情关无关；缺表时还回退「源石 4002 ×1」，于是任意关卡都能靠 finishStoryStage 白拿源石。
fn story_rewards(package: &Package, stage_id: &str) -> Vec<RewardBundle> {
    let Some(record) = stage_record(package, stage_id) else {
        return Vec::new();
    };
    let Some(detail) = record
        .table("StageDropInfo")
        .and_then(|info| info.list("DisplayDetailRewards"))
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for index in 0..detail.len() {
        let Some(entry) = detail.table(index) else {
            continue;
        };
        if !STORY_FIRST_CLEAR_DROP_TYPES.contains(&entry.i64("DropType").unwrap_or(0)) {
            continue;
        }
        if let Some(bundle) = bundle_from_record(package, &entry) {
            if bundle.count > 0 {
                out.push(bundle);
            }
        }
    }
    out
}

/// 把 ItemBundle 形状的请求/存档条目归一成可发放奖励（type 可缺失，回退 ItemTable）。
fn normalize_bundle(package: Option<&Package>, item: &Value) -> Option<RewardBundle> {
    let id = item.get("id").and_then(Value::as_str)?.to_string();
    if id.is_empty() {
        return None;
    }
    let count = item.get("count").and_then(Value::as_i64).unwrap_or(1);
    let count = if count > 0 { count } else { 1 };
    let declared = match item.get("type") {
        Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
        _ => None,
    };
    let item_type = match declared {
        Some(text) => text,
        None => item_table_type(package?, &id)?,
    };
    Some(RewardBundle::new(id, count, item_type))
}

// ---------------------------------------------------------------------------
// 剧情关卡结算
// ---------------------------------------------------------------------------

/// 剧情关卡结算结果。
#[derive(Debug, Clone, Default)]
pub struct FinishStoryOutcome {
    /// 业务结果字段（0 = 成功；1 = 未知关卡，不写档）。
    pub result: i64,
    /// 本次入账奖励（响应 rewards）。
    pub rewards: Vec<GrantedItem>,
    /// 本次结算新解锁的关卡 id（StageTable.UnlockCondition 链扫描结果）。
    pub unlock_stages: Vec<String>,
    /// 是否写过存档（决定 delta 是否有内容）。
    pub changed: bool,
}

/// /quest/finishStoryStage：剧情关首通置 state=3 并发首通奖励（幂等：已通关不再发奖）。
///
/// 身份与开放窗口两道门（内容包第一权威）：
/// - `StageData.IsStoryOnly == true`：客户端 `SpecialStoryStageRewardRequest`（特殊剧情关卡
///   奖励）只对剧情关发起；208 关带该标记（`st_*` 43 + `act*_st0x` 活动剧情关 + `spst_*`
///   特殊关 + `a003_st*`），旧实现只查「关卡存在于 StageTable」，于是任意一关都能被
///   finishStoryStage 直接置 state=3 并白拿源石（battle.md DEV-6）。**不用 `st_` 前缀判定**：
///   带标记的 208 关里只有 43 关以 `st_` 开头，按前缀会误杀活动剧情关；
/// - 开放窗口：窗口整段在未来的剧情关同样拒绝（与 battleStart 同口径）。
///
/// 拒绝形态：result=1 空壳、不写档、不发奖（与未知关卡一致）。
pub fn finish_story_stage(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
) -> Result<FinishStoryOutcome, RuleError> {
    let Some(package) = package else {
        return Ok(FinishStoryOutcome {
            result: 1,
            ..Default::default()
        });
    };
    let Some(record) = stage_record(package, stage_id) else {
        return Ok(FinishStoryOutcome {
            result: 1,
            ..Default::default()
        });
    };
    if record.bool("IsStoryOnly") != Some(true) {
        return Ok(FinishStoryOutcome {
            result: 1,
            ..Default::default()
        });
    }
    if crate::battle::stage_not_open_yet(package, stage_id, now) {
        return Ok(FinishStoryOutcome {
            result: 1,
            ..Default::default()
        });
    }
    let current = state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0);
    if current == 3 {
        return Ok(FinishStoryOutcome::default());
    }
    if state.get(&["dungeon", "stages", stage_id]).is_some() {
        state.set_i64(&["dungeon", "stages", stage_id, "state"], 3)?;
    } else {
        // 逐叶子写：set_value(Value::Object) 在状态层会落成 Raw 字节叶子，
        // 之后无法再按嵌套路径读取（新关卡第二次首通调用会命不中 current）。
        state.set_value(
            &["dungeon", "stages", stage_id, "stageId"],
            Value::String(stage_id.to_string()),
        )?;
        state.set_i64(&["dungeon", "stages", stage_id, "practiceTimes"], 0)?;
        state.set_i64(&["dungeon", "stages", stage_id, "completeTimes"], 0)?;
        state.set_i64(&["dungeon", "stages", stage_id, "startTimes"], 0)?;
        state.set_i64(&["dungeon", "stages", stage_id, "hasBattleReplay"], 0)?;
        // 真实官服存档：34 个 st_ 条目与 87 个活动剧情关条目的 noCostCnt 全为 0。
        state.set_i64(&["dungeon", "stages", stage_id, "noCostCnt"], 0)?;
        state.set_i64(&["dungeon", "stages", stage_id, "state"], 3)?;
    }
    // 解锁链：剧情关结算即 COMPLETE，锚点档位按 3 计算（参考实现 finishStoryStage 恒传 3）。
    let unlock_stages = crate::battle::scan_unlock_chain(state, package, stage_id, 3)?;
    let rewards = grant_rewards(state, Some(package), now, &story_rewards(package, stage_id))?;
    Ok(FinishStoryOutcome {
        result: 0,
        rewards,
        unlock_stages,
        changed: true,
    })
}

// ---------------------------------------------------------------------------
// 特殊关卡（牛关）奖励
// ---------------------------------------------------------------------------

/// /quest/getCowLevelReward：按 S_extraInfo[0].Rewards 发奖并写 dungeon.cowLevel。
pub fn cow_level_reward(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(package) = package else {
        return Ok(Vec::new());
    };
    let Some(record) = stage_record(package, stage_id) else {
        return Ok(Vec::new());
    };
    let Some(extra_info) = record.list("S_extraInfo") else {
        return Ok(Vec::new());
    };
    let Some(first) = extra_info.table(0) else {
        return Ok(Vec::new());
    };
    let Some(reward_list) = first.list("Rewards") else {
        return Ok(Vec::new());
    };
    let mut rewards = Vec::with_capacity(reward_list.len());
    for index in 0..reward_list.len() {
        let Some(bundle) = reward_list.table(index) else {
            continue;
        };
        let id = bundle.str("Id").unwrap_or("").to_string();
        if id.is_empty() {
            continue;
        }
        let Some(item_type) = item_table_type(package, &id) else {
            // fail-closed：任一物品缺定义整批拒发，不写已领标记。
            tracing::warn!(stage_id, item = %id, "cow level reward item is missing from ItemTable; skipped");
            return Ok(Vec::new());
        };
        let count = bundle.i64("Count").unwrap_or(0);
        rewards.push(RewardBundle::new(id, count, item_type));
    }
    if rewards.is_empty() {
        return Ok(Vec::new());
    }
    if state
        .get(&["dungeon", "cowLevel", stage_id])
        .is_some()
    {
        return Ok(Vec::new());
    }
    let val: Vec<Value> = rewards.iter().map(|_| json!(true)).collect();
    state.set_value(
        &["dungeon", "cowLevel", stage_id],
        json!({
            "id": stage_id,
            "type": "STAGE",
            "val": val,
            "fts": now,
            "rts": now,
            "unlockTs": now,
            "rewardTs": now,
        }),
    )?;
    grant_rewards(state, Some(package), now, &rewards)
}

// ---------------------------------------------------------------------------
// 主线记录奖励与主线缓存
// ---------------------------------------------------------------------------

/// /quest/getMainlineRecordRewards：按请求关卡所属 zone 发主线记录奖励。
pub fn mainline_record_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_ids: &[String],
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(package) = package else {
        return Ok(Vec::new());
    };
    let mut zone_ids: Vec<String> = Vec::new();
    for stage_id in stage_ids {
        let Some(record) = stage_record(package, stage_id) else {
            continue;
        };
        let Some(zone_id) = record.str("ZoneId") else {
            continue;
        };
        if zone_id.is_empty() || zone_ids.iter().any(|known| known == zone_id) {
            continue;
        }
        zone_ids.push(zone_id.to_string());
    }
    let mut rewards: Vec<RewardBundle> = Vec::new();
    let mut claimed: Vec<String> = Vec::new();
    for zone_id in &zone_ids {
        let Some(grouped) = package.record(ZONE_TABLE, ZONE_RECORD_CONTAINER, zone_id) else {
            continue;
        };
        let Some(records) = grouped.list("Records") else {
            continue;
        };
        for index in 0..records.len() {
            let Some(node) = records.table(index) else {
                continue;
            };
            let record_id = node.str("RecordId").unwrap_or("").to_string();
            if record_id.is_empty()
                || state
                    .get_i64(&["mainline", "record", record_id.as_str()])
                    .is_some()
                || claimed.iter().any(|known| known == &record_id)
            {
                continue;
            }
            let Some(entries) = node.list("Rewards") else {
                continue;
            };
            let mut bind_ids: Vec<String> = Vec::new();
            let mut node_rewards: Vec<RewardBundle> = Vec::new();
            let mut resolvable = true;
            for entry_index in 0..entries.len() {
                let Some(entry) = entries.table(entry_index) else {
                    continue;
                };
                let bind_id = entry.str("BindStageId").unwrap_or("").to_string();
                if bind_id.is_empty() {
                    continue;
                }
                bind_ids.push(bind_id);
                for bundle in bundles_of(package, entry.list("RecordReward")) {
                    node_rewards.push(bundle);
                }
            }
            if bind_ids.is_empty() || node_rewards.is_empty() {
                continue;
            }
            if !bind_ids.iter().any(|bind| {
                stage_ids
                    .iter()
                    .any(|requested| requested == bind)
            }) {
                continue;
            }
            for bind_id in &bind_ids {
                let cleared = state
                    .get_i64(&["dungeon", "stages", bind_id.as_str(), "state"])
                    .unwrap_or(0);
                if cleared < 1 {
                    resolvable = false;
                    break;
                }
            }
            if !resolvable {
                continue;
            }
            claimed.push(record_id);
            rewards.extend(node_rewards);
        }
    }
    for record_id in &claimed {
        state.set_i64(&["mainline", "record", record_id.as_str()], 1)?;
    }
    grant_rewards(state, Some(package), now, &rewards)
}

/// /quest/getMainlineCache：发 mainline.cache 并清空。
pub fn mainline_cache(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(Value::Array(entries)) = state.get(&["mainline", "cache"]) else {
        return Ok(Vec::new());
    };
    let mut rewards = Vec::new();
    for entry in &entries {
        if let Some(bundle) = normalize_bundle(package, entry) {
            rewards.push(bundle);
        }
    }
    state.set_value(&["mainline", "cache"], Value::Array(Vec::new()))?;
    grant_rewards(state, package, now, &rewards)
}

// ---------------------------------------------------------------------------
// 助战：干员职业
// ---------------------------------------------------------------------------

/// 干员职业名（CharacterData.Profession → PIONEER / WARRIOR ...）。
pub fn char_profession(package: &Package, char_id: &str) -> Option<String> {
    let record = package.record("character_table", "Characters", char_id)?;
    let raw = record.i64("Profession")?;
    package.enum_name(PROFESSION_ENUM, raw).map(str::to_string)
}
