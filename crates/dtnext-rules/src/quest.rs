//! /quest/* —— 编队、剧情/隐藏关卡、特殊关卡与主线奖励结算。
//!
//! 语义以客户端协议/状态模型及官方内容包为准：
//!
//! - squadFormation：编队及非空槽位干员必须存在，保留 null 空槽并写强类型归一化后的 slots；
//! - changeSquadName：编队存在则写 name；
//! - unlockHideStage：仅接受 ActivityTable.HiddenStageData 中的隐藏关，入口及全部任务完成才确认 unlock；
//! - finishStoryStage：只接受 `StageData.IsStoryOnly` 且前置/开放条件满足的剧情关；
//!   拒绝时不写档、不发奖，按 SpecialStoryStageRewardResponse 只回 rewards 与 delta；
//!   开放窗口未到的剧情关同样拒绝；首通把 state 置 3 并发放 `StageDropInfo.DisplayDetailRewards`
//!   中 DropType∈{1,8} 的首通掉落（st_/act*_st0x 剧情关实测为 4002 至纯源石 ×1），
//!   解锁链扫描已接入（crate::battle::scan_unlock_chain，只从本次结算关卡出发）；
//! - getCowLevelReward：奖励声明在 StageTable.Stages[id].S_extraInfo[0].Rewards，
//!   物品类型由 ItemTable.Items[id].ItemType 权威取值；任一物品缺定义整批拒发（fail-closed，
//!   不写已领标记）；只有 cowLevel[id].fts > 0 且 rts <= 0 才可领取，只更新 rts；
//! - getMainlineRecordRewards：ZoneTable.ZoneRecordGroupedData[zoneId].Records[]，
//!   按请求中的 BindStageId 独立校验通关/附加任务并发奖，领取键为 mainline.record[stageId]；
//!   历史错误 recordId 标记保留并阻止对应整节点重复发放；
//! - getMainlineCache：把 mainline.cache 发放并清空（脏条目跳过，不吞其余缓存）。

use std::collections::HashSet;

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::grant::{grant_rewards, grant_rewards_with_chars, GrantOutcome, RewardBundle};
use crate::{GrantedItem, RuleError};

const STAGE_TABLE: &str = "stage_table";
const STAGE_CONTAINER: &str = "Stages";
const ITEM_TABLE: &str = "item_table";
const ITEM_CONTAINER: &str = "Items";
const ZONE_TABLE: &str = "zone_table";
const ZONE_ROOT_CLASS: &str = "clz_Torappu_ZoneTable";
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

/// 请求/存档使用 C# int；缺省值仅用于客户端合法省略的字段，不吞掉错误类型。
fn slot_skill_index(item: &Value) -> Result<i64, RuleError> {
    let value = match item.get("skillIndex") {
        None => 0,
        Some(value) => value
            .as_i64()
            .ok_or_else(|| RuleError::bad_request("skillIndex 必须是整数"))?,
    };
    if i32::try_from(value).is_err() {
        return Err(RuleError::bad_request("skillIndex 超出客户端整数范围"));
    }
    Ok(value)
}

fn slot_string(item: &Value, field: &str) -> Result<Option<String>, RuleError> {
    match item.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok((!text.is_empty()).then(|| text.clone())),
        Some(_) => Err(RuleError::bad_request(format!(
            "{field} 必须是字符串或 null"
        ))),
    }
}

/// RequestSquadSlot.Patch / PlayerSquadTmpl 仅含 skillIndex 与 currentEquip。
/// 不把任意 JSON 写进强类型模板字典，否则后续同步会导致客户端反序列化失败。
fn slot_templates(item: &Value) -> Result<Option<Value>, RuleError> {
    let templates = match item.get("tmpl") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(map)) => map,
        Some(_) => return Err(RuleError::bad_request("tmpl 必须是对象或 null")),
    };
    let mut normalized = Map::new();
    for (id, template) in templates {
        if id.is_empty() || !template.is_object() {
            return Err(RuleError::bad_request("tmpl 必须由非空模板 id 映射到对象"));
        }
        normalized.insert(
            id.clone(),
            json!({
                "skillIndex": slot_skill_index(template)?,
                "currentEquip": slot_string(template, "currentEquip")?,
            }),
        );
    }
    Ok(Some(Value::Object(normalized)))
}

/// 把请求里的 slots 数组解析成槽位（类型不符 → 400），保留有位置语义的 null 空槽。
pub fn parse_slots(slots: &Value) -> Result<Vec<Option<SquadSlot>>, RuleError> {
    let Some(items) = slots.as_array() else {
        return Err(RuleError::bad_request("slots 必须是数组"));
    };
    if items.len() > 12 {
        return Err(RuleError::bad_request("编队最多包含 12 个槽位"));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if item.is_null() {
            out.push(None);
            continue;
        }
        out.push(Some(parse_squad_slot(item)?));
    }
    Ok(out)
}

pub fn parse_squad_slot(item: &Value) -> Result<SquadSlot, RuleError> {
    let Some(char_inst_id) = item.get("charInstId").and_then(Value::as_i64) else {
        return Err(RuleError::bad_request("编队槽位缺少 charInstId"));
    };
    if i32::try_from(char_inst_id).is_err() {
        return Err(RuleError::bad_request("charInstId 超出客户端整数范围"));
    }
    let skill_index = slot_skill_index(item)?;
    let current_equip = slot_string(item, "currentEquip")?;
    let current_tmpl = slot_string(item, "currentTmpl")?;
    let tmpl = slot_templates(item)?;
    if let Some(id) = &current_tmpl {
        if tmpl.as_ref().and_then(|templates| templates.get(id)).is_none() {
            return Err(RuleError::bad_request("currentTmpl 缺少对应 tmpl 配置"));
        }
    }
    Ok(SquadSlot {
        char_inst_id,
        skill_index,
        current_equip,
        current_tmpl,
        tmpl,
    })
}

pub(crate) fn slot_json(slot: &SquadSlot) -> Value {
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
        map.insert(
            "currentTmpl".to_string(),
            Value::String(current_tmpl.clone()),
        );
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
    apply_squad_formation(state, package, squad_id, &slots, true)
}

fn apply_squad_formation(
    state: &mut PlayerState,
    package: Option<&Package>,
    squad_id: i64,
    slots: &[Option<SquadSlot>],
    reject_duplicates: bool,
) -> Result<bool, RuleError> {
    let key = squad_id.to_string();
    if state.get(&["troop", "squads", key.as_str()]).is_none() {
        return Err(RuleError::bad_request(format!("编队不存在：{squad_id}")));
    }
    let mut seen = HashSet::new();
    for slot in slots.iter().flatten() {
        if reject_duplicates && !seen.insert(slot.char_inst_id) {
            return Err(RuleError::bad_request(format!(
                "编队包含重复干员实例: {}",
                slot.char_inst_id
            )));
        }
        let inst = slot.char_inst_id.to_string();
        if !state.contains(&["troop", "chars", inst.as_str()]) {
            return Err(RuleError::bad_request(format!(
                "未知干员实例: {}",
                slot.char_inst_id
            )));
        }
    }
    let value = Value::Array(
        slots
            .iter()
            .map(|slot| slot.as_ref().map(slot_json).unwrap_or(Value::Null))
            .collect(),
    );
    let mut draft = state.fork();
    draft.set_value(&["troop", "squads", key.as_str(), "slots"], value)?;
    // 任务事件：保存编队（SquadFormation），每次成功保存计 1。
    if let Some(package) = package {
        crate::mission::on_squad_formation(&mut draft, package)?;
    }
    *state = draft;
    Ok(true)
}

/// /quest/changeSquadName：编队存在 → 写 name。
pub fn change_squad_name(
    state: &mut PlayerState,
    package: Option<&Package>,
    squad_id: i64,
    name: &str,
) -> Result<bool, RuleError> {
    if name.trim().is_empty() {
        return Err(RuleError::bad_request("编队名不能为空白"));
    }
    apply_squad_name(state, package, squad_id, name)
}

fn apply_squad_name(
    state: &mut PlayerState,
    package: Option<&Package>,
    squad_id: i64,
    name: &str,
) -> Result<bool, RuleError> {
    let key = squad_id.to_string();
    if state.get(&["troop", "squads", key.as_str()]).is_none() {
        return Err(RuleError::bad_request(format!("编队不存在：{squad_id}")));
    }
    let mut draft = state.fork();
    let changed = draft.set_value(
        &["troop", "squads", key.as_str(), "name"],
        Value::String(name.to_string()),
    )?;
    // 任务事件：编队改名（ChangeSquadName），每次成功改名计 1。
    if let Some(package) = package {
        crate::mission::on_change_squad_name(&mut draft, package)?;
    }
    *state = draft;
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

/// /quest/unlockHideStage：确认已经满足隐藏任务的关卡。
pub fn unlock_hide_stage(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
) -> Result<bool, RuleError> {
    let Some(package) = package else {
        return Err(RuleError::bad_request("内容包缺失，无法校验隐藏关卡"));
    };
    if !stage_known(Some(package), stage_id) {
        return Err(RuleError::bad_request(format!("未知关卡: {stage_id}")));
    }
    let Some(definition) = package.record("activity_table", "HiddenStageData", stage_id) else {
        return Err(RuleError::bad_request(format!(
            "关卡不是隐藏关: {stage_id}"
        )));
    };
    if state
        .get_i64(&["dungeon", "hideStages", stage_id, "unlock"])
        .unwrap_or(0)
        > 0
    {
        return Ok(false);
    }
    let show_stage = definition.str("ShowStageId").unwrap_or("");
    if show_stage.is_empty()
        || crate::act19side::stage_open(package, stage_id, now) == Some(false)
        || !crate::act19side::player_stage_open(state, package, show_stage, now)
        || state
            .get_i64(&["dungeon", "stages", show_stage, "state"])
            .unwrap_or(0)
            < 2
    {
        return Err(RuleError::bad_request("隐藏关入口尚未开放"));
    }
    let missions = state.get(&["dungeon", "hideStages", stage_id, "missions"]);
    let complete = definition.list("Missions").zip(missions.as_ref().and_then(Value::as_array))
        .is_some_and(|(expected, actual)| {
            expected.len() > 0 && actual.len() == expected.len() && actual.iter().all(|mission| {
                let target = mission.get("target").and_then(Value::as_i64);
                let value = mission.get("value").and_then(Value::as_i64);
                matches!((target, value), (Some(target), Some(value)) if target > 0 && value >= target)
            })
        });
    if !complete {
        return Err(RuleError::bad_request("隐藏关任务尚未全部完成"));
    }
    let mut draft = state.fork();
    draft.set_i64(&["dungeon", "hideStages", stage_id, "unlock"], 1)?;
    if crate::act19side::stage_belongs(stage_id) {
        crate::act19side::seed_stage_entries(&mut draft, package, now)?;
    }
    *state = draft;
    Ok(true)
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

/// 主线记录奖励须完整解析；空展示档位不发奖，坏奖励不允许部分领取后写标记。
fn bundles_of(package: &Package, list: Option<dtnext_data::List<'_>>) -> Option<Vec<RewardBundle>> {
    let Some(list) = list else {
        return Some(Vec::new());
    };
    let mut out = Vec::new();
    for index in 0..list.len() {
        let record = list.table(index)?;
        if record.i64("Count").unwrap_or(0) <= 0 {
            return None;
        }
        out.push(bundle_from_record(package, &record)?);
    }
    Some(out)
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
fn story_rewards(package: &Package, stage_id: &str, now: i64) -> Vec<RewardBundle> {
    let Some(record) = crate::battle::stage_record_at(package, stage_id, now) else {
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
fn normalize_bundle(
    package: Option<&Package>,
    item: &Value,
    legacy_count: bool,
) -> Option<RewardBundle> {
    let id = item.get("id").and_then(Value::as_str)?.to_string();
    if id.is_empty() {
        return None;
    }
    let count = if legacy_count {
        item.get("count")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .max(1)
    } else {
        let count = item.get("count").and_then(Value::as_i64)?;
        if count <= 0 {
            return None;
        }
        count
    };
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
    /// 内部判定码（0 = 成功；1 = 关卡不存在或资格不满足，不写档），不属于客户端响应字段。
    pub result: i64,
    /// 本次入账奖励（响应 rewards）。
    pub rewards: Vec<GrantedItem>,
    /// 本次结算新解锁的关卡 id（内部 StageTable.UnlockCondition 链扫描结果，不单独下发）。
    pub unlock_stages: Vec<String>,
    pub carving_unlock: Option<String>,
    pub firework_unlocks: crate::act38side::Unlocks,
    pub informant_unlock: Option<String>,
    pub newspaper_unlocks: crate::act55side::Unlocks,
    pub activity_push: Vec<Value>,
    /// 是否写过存档（决定 delta 是否有内容）。
    pub changed: bool,
}

/// /quest/finishStoryStage：剧情关首通置 state=3 并发首通奖励（幂等：已通关不再发奖）。
///
/// 身份、开放窗口与前置关卡三道门（内容包第一权威）：
/// - `StageData.IsStoryOnly == true`：客户端 `SpecialStoryStageRewardRequest`（特殊剧情关卡
///   奖励）只对剧情关发起；208 关带该标记（`st_*` 43 + `act*_st0x` 活动剧情关 + `spst_*`
///   特殊关 + `a003_st*`），旧实现只查「关卡存在于 StageTable」，于是任意一关都能被
///   finishStoryStage 直接置 state=3 并白拿源石（battle.md DEV-6）。**不用 `st_` 前缀判定**：
///   带标记的 208 关里只有 43 关以 `st_` 开头，按前缀会误杀活动剧情关；
/// - 开放窗口：窗口整段在未来的剧情关同样拒绝（与 battleStart 同口径）。
///
/// 拒绝时不写档、不发奖（与未知关卡一致）；内部 result=1 只供判断/日志，客户端响应按
/// SpecialStoryStageRewardResponse 仅包含空 rewards 与空 playerDataDelta。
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
    let Some(record) = crate::battle::stage_record_at(package, stage_id, now) else {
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
    let Some((stage, _)) = crate::battle::resolve_player_stage_at(state, package, stage_id, now) else {
        return Ok(FinishStoryOutcome {
            result: 1,
            ..Default::default()
        });
    };
    if !crate::battle::stage_conditions_satisfied(state, &stage.unlock_conditions) {
        return Ok(FinishStoryOutcome {
            result: 1,
            ..Default::default()
        });
    }
    let current = state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0);
    if current == 3 {
        let changed = crate::mainss::record_special_story(state, package, stage_id, now)?;
        return Ok(FinishStoryOutcome { changed, ..Default::default() });
    }
    let mut draft = state.fork();
    if draft.get(&["dungeon", "stages", stage_id]).is_some() {
        draft.set_i64(&["dungeon", "stages", stage_id, "state"], 3)?;
    } else {
        // 逐叶子写：set_value(Value::Object) 在状态层会落成 Raw 字节叶子，
        // 之后无法再按嵌套路径读取（新关卡第二次首通调用会命不中 current）。
        draft.set_value(
            &["dungeon", "stages", stage_id, "stageId"],
            Value::String(stage_id.to_string()),
        )?;
        draft.set_i64(&["dungeon", "stages", stage_id, "practiceTimes"], 0)?;
        draft.set_i64(&["dungeon", "stages", stage_id, "completeTimes"], 0)?;
        draft.set_i64(&["dungeon", "stages", stage_id, "startTimes"], 0)?;
        draft.set_i64(&["dungeon", "stages", stage_id, "hasBattleReplay"], 0)?;
        // 真实官服存档：34 个 st_ 条目与 87 个活动剧情关条目的 noCostCnt 全为 0。
        draft.set_i64(&["dungeon", "stages", stage_id, "noCostCnt"], 0)?;
        draft.set_i64(&["dungeon", "stages", stage_id, "state"], 3)?;
    }
    // 主线指针独立于关卡补建：已入档下关与无反向依赖的跨区起点同样可推进。
    crate::battle::advance_main_stage_progress(&mut draft, package, now, stage_id)?;
    // 解锁链：剧情关结算即 COMPLETE，锚点档位按 3 计算（参考实现 finishStoryStage 恒传 3）。
    let unlock_stages = crate::battle::scan_unlock_chain(&mut draft, package, stage_id, 3, now)?;
    crate::mainss::on_clear(&mut draft, package, stage_id, now, now)?;
    crate::mainss::record_special_story(&mut draft, package, stage_id, now)?;
    if stage.zone_id == crate::activity_checkin::year5::ZONE_ID {
        crate::fifth_anniv::refresh(&mut draft, package, now)?;
    }
    crate::mainline_bp::on_story_clear(&mut draft, package, now, &stage)?;
    crate::mission::main_buff::on_clear(&mut draft, package, now, &stage)?;
    crate::act21side::on_public_stage_clear(&mut draft, package, stage_id, now)?;
    let mut activity_push = crate::act25side::on_stage_clear(&mut draft, package, now, stage_id)?;
    if crate::arkodc::stage_belongs(stage_id) {
        activity_push.extend(crate::arkodc::on_stage_clear(
            &mut draft, package, now, stage_id, current < 2,
        )?);
    }
    if stage_id == "act25side_st04" {
        crate::medal_progress::settle_lone_trail_medals(&mut draft, package, now)?;
    }
    let mut first_rewards = story_rewards(package, stage_id, now);
    crate::mainss::first_rewards(package, stage_id, now, &mut first_rewards);
    crate::story_collection::adjust_first_rewards(package, stage_id, &mut first_rewards);
    let rewards = grant_rewards(
        &mut draft,
        Some(package),
        now,
        &first_rewards,
    )?;
    if stage_id == crate::story_collection::MAIN_ENTRY {
        crate::story_collection::refresh(&mut draft, package, now)?;
    }
    crate::act13d5::on_stage_clear(&mut draft, package, now, stage_id)?;
    crate::act9d0::on_clear(&mut draft, package, now, stage_id)?;
    crate::act9d0::record_participation(&mut draft, package, stage_id, now)?;
    let carving_unlock = crate::act35side::refresh(&mut draft, package, now, Some((stage_id, 0)))?;
    let firework_unlocks = crate::act38side::refresh(&mut draft, package, now, Some(stage_id))?;
    let informant_unlock = crate::act44side::refresh(&mut draft, package, now, Some(stage_id))?;
    let newspaper_unlocks = crate::act55side::refresh(&mut draft, package, now, Some(stage_id))?;
    crate::mission::advance_act55side_missions(&mut draft, package, now, stage_id)?;
    activity_push.extend(crate::act54side::refresh(&mut draft, package, now, Some(stage_id))?.push);
    *state = draft;
    Ok(FinishStoryOutcome {
        result: 0,
        rewards,
        unlock_stages,
        carving_unlock,
        firework_unlocks,
        informant_unlock,
        newspaper_unlocks,
        activity_push,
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
    if crate::mainss::is_special_story(package, stage_id)
        && (crate::mainss::stage_open(package, stage_id, now) != Some(true)
            || !crate::mainss::player_stage_open(state, package, stage_id, now))
    {
        return Ok(Vec::new());
    }
    // fts 是额外解锁条件已达成的凭据；普通前置关通关不等价于特殊条件达成。
    let Some(Value::Object(mut progress)) = state.get(&["dungeon", "cowLevel", stage_id]) else {
        return Ok(Vec::new());
    };
    let unlocked = progress.get("fts").and_then(Value::as_i64).unwrap_or(-1);
    let rewarded = progress.get("rts").and_then(Value::as_i64).unwrap_or(-1);
    if unlocked <= 0 || rewarded > 0 {
        return Ok(Vec::new());
    }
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
            return Ok(Vec::new());
        };
        let id = bundle.str("Id").unwrap_or("").to_string();
        if id.is_empty() {
            return Ok(Vec::new());
        }
        let Some(item_type) = item_table_type(package, &id) else {
            // fail-closed：任一物品缺定义整批拒发，不写已领标记。
            tracing::warn!(stage_id, item = %id, "cow level reward item is missing from ItemTable; skipped");
            return Ok(Vec::new());
        };
        let count = bundle.i64("Count").unwrap_or(0);
        if count <= 0 {
            return Ok(Vec::new());
        }
        rewards.push(RewardBundle::new(id, count, item_type));
    }
    if rewards.is_empty() {
        return Ok(Vec::new());
    }
    let mut draft = state.fork();
    let granted = grant_rewards(&mut draft, Some(package), now, &rewards)?;
    if !granted.is_empty() {
        // 保留原始解锁时间、条件进度 val 与未知字段，只确认领奖时间。
        progress.insert("rts".to_string(), json!(now));
        draft.set_value(&["dungeon", "cowLevel", stage_id], Value::Object(progress))?;
        *state = draft;
    }
    Ok(granted)
}

// ---------------------------------------------------------------------------
// 主线记录奖励与主线缓存
// ---------------------------------------------------------------------------

/// 客户端对普通档位检查关卡通关，对带 ZoneRecordMissionData 的档位额外检查任务完成。
fn mainline_record_available(state: &mut PlayerState, package: &Package, stage_id: &str) -> bool {
    if state
        .get_i64(&["dungeon", "stages", stage_id, "state"])
        .unwrap_or(0)
        < 2
    {
        return false;
    }
    let Some(meta) = package
        .root_record(ZONE_TABLE, ZONE_ROOT_CLASS)
        .and_then(|root| root.table("ZoneMetaData"))
        .and_then(|meta| meta.list("ZoneRecordMissionData"))
    else {
        return false;
    };
    for index in 0..meta.len() {
        let Some(entry) = meta.table(index) else {
            return false;
        };
        if entry.str("Key") != Some(stage_id) {
            continue;
        }
        let Some(def) = entry.table("Value") else {
            return false;
        };
        if def.str("RecordStageId") != Some(stage_id)
            || def.str("MissionId").unwrap_or("").is_empty()
        {
            return false;
        }
        let Some(mission) = state.get(&["mainline", "additionalMission", stage_id]) else {
            return false;
        };
        let target = mission
            .get("process")
            .and_then(|process| process.get("target"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let value = mission
            .get("process")
            .and_then(|process| process.get("value"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        return mission.get("state").and_then(Value::as_i64) == Some(1)
            && target > 0
            && value >= target;
    }
    true
}

/// /quest/getMainlineRecordRewards：每个请求的绑定关卡独立领取，重复 id 只处理一次。
pub fn mainline_record_rewards(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_ids: &[String],
) -> Result<GrantOutcome, RuleError> {
    let Some(package) = package else {
        return Ok(GrantOutcome::default());
    };
    let mut requested = HashSet::new();
    let mut granted = GrantOutcome::default();
    let mut draft = state.fork();
    for stage_id in stage_ids {
        if !requested.insert(stage_id.as_str()) || state.contains(&["mainline", "record", stage_id])
        {
            continue;
        }
        let Some(record) = stage_record(package, stage_id) else {
            continue;
        };
        let Some(zone_id) = record.str("ZoneId") else {
            continue;
        };
        if zone_id.is_empty() || !mainline_record_available(state, package, stage_id) {
            continue;
        }
        let Some(grouped) = package.record(ZONE_TABLE, ZONE_RECORD_CONTAINER, zone_id) else {
            continue;
        };
        let Some(records) = grouped.list("Records") else {
            continue;
        };
        let mut rewards = Vec::new();
        let mut resolvable = true;
        for index in 0..records.len() {
            let Some(node) = records.table(index) else {
                continue;
            };
            let Some(entries) = node.list("Rewards") else {
                continue;
            };
            for entry_index in 0..entries.len() {
                let Some(entry) = entries.table(entry_index) else {
                    continue;
                };
                if entry.str("BindStageId") != Some(stage_id.as_str()) {
                    continue;
                }
                let record_id = node.str("RecordId").unwrap_or("");
                // 旧实现只有在整节点发奖时才写 recordId。保留此凭据，不能再按关卡补发。
                if record_id.is_empty() || state.contains(&["mainline", "record", record_id]) {
                    resolvable = false;
                    break;
                }
                let Some(entry_rewards) = bundles_of(package, entry.list("RecordReward")) else {
                    resolvable = false;
                    break;
                };
                rewards.extend(entry_rewards);
            }
            if !resolvable {
                break;
            }
        }
        if !resolvable || rewards.is_empty() {
            continue;
        }
        let outcome = grant_rewards_with_chars(&mut draft, package, now, &rewards)?;
        if !outcome.items.is_empty() {
            draft.set_i64(&["mainline", "record", stage_id], 1)?;
            crate::grant::merge_items(&mut granted.items, outcome.items);
            granted.reward_items.extend(outcome.reward_items);
        }
    }
    *state = draft;
    Ok(granted)
}

/// /quest/getMainlineCache：发 mainline.cache 并清空。
pub fn mainline_cache(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
) -> Result<Vec<GrantedItem>, RuleError> {
    apply_mainline_cache(state, package, now, false)
}

fn apply_mainline_cache(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    legacy_count: bool,
) -> Result<Vec<GrantedItem>, RuleError> {
    let Some(Value::Array(entries)) = state.get(&["mainline", "cache"]) else {
        return Ok(Vec::new());
    };
    let mut rewards = Vec::new();
    for entry in &entries {
        if let Some(bundle) = normalize_bundle(package, entry, legacy_count) {
            rewards.push(bundle);
        }
    }
    let mut draft = state.fork();
    let granted = grant_rewards(&mut draft, package, now, &rewards)?;
    draft.set_value(&["mainline", "cache"], Value::Array(Vec::new()))?;
    *state = draft;
    Ok(granted)
}

/// questVersion 缺失的请求型 WAL 兼容入口，只保留 2026-11-17 校验收紧前的成功语义。
/// 新请求禁止使用；待旧请求型日志全部由检查点覆盖、无需再恢复时移除。
/// 仍拒绝当时也会拒绝的请求，不重现旧失败请求的部分写入。
pub mod legacy {
    use super::*;

    pub fn squad_formation(
        state: &mut PlayerState,
        package: Option<&Package>,
        squad_id: i64,
        slots: &Value,
    ) -> Result<bool, RuleError> {
        let Some(items) = slots.as_array() else {
            return Err(RuleError::bad_request("slots 必须是数组"));
        };
        let mut parsed = Vec::with_capacity(items.len());
        for item in items {
            // 旧解析器拒绝 null 槽；拒绝记录不能在升级后变成有效编队。
            let Some(char_inst_id) = item.get("charInstId").and_then(Value::as_i64) else {
                return Err(RuleError::bad_request("编队槽位缺少 charInstId"));
            };
            let optional_string = |field| {
                item.get(field)
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .map(str::to_string)
            };
            parsed.push(Some(SquadSlot {
                char_inst_id,
                skill_index: item.get("skillIndex").and_then(Value::as_i64).unwrap_or(0),
                current_equip: optional_string("currentEquip"),
                current_tmpl: optional_string("currentTmpl"),
                tmpl: item.get("tmpl").filter(|value| value.is_object()).cloned(),
            }));
        }
        apply_squad_formation(state, package, squad_id, &parsed, false)
    }

    pub fn change_squad_name(
        state: &mut PlayerState,
        package: Option<&Package>,
        squad_id: i64,
        name: &str,
    ) -> Result<bool, RuleError> {
        apply_squad_name(state, package, squad_id, name)
    }

    pub fn unlock_hide_stage(
        state: &mut PlayerState,
        package: Option<&Package>,
        stage_id: &str,
    ) -> Result<bool, RuleError> {
        if !stage_known(package, stage_id) {
            return Err(RuleError::bad_request(format!("未知关卡: {stage_id}")));
        }
        Ok(state.set_i64(&["dungeon", "hideStages", stage_id, "unlock"], 1)?)
    }

    pub fn mainline_cache(
        state: &mut PlayerState,
        package: Option<&Package>,
        now: i64,
    ) -> Result<Vec<GrantedItem>, RuleError> {
        apply_mainline_cache(state, package, now, true)
    }
}

// ---------------------------------------------------------------------------
// 助战：干员职业
// ---------------------------------------------------------------------------

/// 干员职业名（CharacterData.Profession → PIONEER / WARRIOR ...）。
pub fn squad_operator_ids(
    state: &mut PlayerState,
    squad_id: Option<&str>,
) -> Result<Vec<String>, RuleError> {
    let Some(id) = squad_id.filter(|id| !id.is_empty() && *id != "-1") else {
        return Ok(Vec::new());
    };
    let id = id.parse::<u32>().map_err(|_| RuleError::bad_request("编队编号无效"))?;
    // 模式编队可能由客户端提供额外过滤；本接口只排除普通编队中已知的干员。
    let id = id.to_string();
    let Some(Value::Array(slots)) = state.get(&["troop", "squads", &id, "slots"]) else {
        return Ok(Vec::new());
    };
    let mut excluded = Vec::new();
    for slot in slots {
        let Some(instance) = slot.get("charInstId").and_then(Value::as_i64) else {
            continue;
        };
        let instance = instance.to_string();
        if let Some(Value::String(id)) = state.get(&["troop", "chars", &instance, "charId"]) {
            excluded.push(id);
        }
    }
    Ok(excluded)
}

pub fn char_profession(package: &Package, char_id: &str) -> Option<String> {
    let record = package.record("character_table", "Characters", char_id)?;
    let raw = record.i64("Profession")?;
    package.enum_name(PROFESSION_ENUM, raw).map(str::to_string)
}
