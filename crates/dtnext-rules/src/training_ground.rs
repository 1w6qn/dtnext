//! 训练场（trainingGround 2 端点）。
//!
//! 客户端 `TrainingCampBattleFinishRequest` 继承 `CommonFinishBattleRequest`，因此结算必须
//! 解析加密 data，不能沿用参考服「只认上下文就发首通」的简化逻辑。关卡与奖励来自内容包
//! `story_review_meta_table.TrainingCampData`：入口使用 Consts.UnlockStageId，关卡来自
//! StageData，首通奖励来自 Consts.RewardItem。
//!
//! 开战快照写入隐藏 `dnExt.trainingGround.pending`，含 stageId/battleId/loginTime/ts；结算
//! 同时核对战报 battleId 与外层 battleData.isCheat（存在时），completeState=1 只结束战斗，
//! 2/3 才判定通关并发一次首通奖励。缺失、损坏或不匹配的战报不消费凭证。
//! 首通进度、奖励和凭证消费都在状态副本上完成后一次提交；WAL 仍按落定的 first/items 恢复。

use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::{grant_rewards, RewardBundle};
use crate::{GrantedItem, RuleError};

pub const STORY_REVIEW_META_TABLE: &str = "story_review_meta_table";
pub const STORY_REVIEW_META_ROOT_CLASS: &str = "clz_Torappu_StoryReviewMetaTable";
pub const TRAINING_CAMP_DATA: &str = "TrainingCampData";
pub const STAGE_DATA: &str = "StageData";
pub const CONSTS: &str = "Consts";
pub const REWARD_ITEM: &str = "RewardItem";
pub const ITEM_TYPE_ENUM: &str = "enum__Torappu_ItemType";
/// 玩家存档里的训练场分区。
pub const PARTITION: &str = "trainingGround";
/// battleStart 写入、battleFinish 消费的战斗凭证键（落在 `dnExt.trainingGround.pending`）。
pub const PENDING_BATTLE: &str = "pending";
/// 已通关的 stage.state（四份真实存档实证：通关 = 3）。
pub const CLEARED_STATE: i64 = 3;

/// 训练场关卡行（TrainingCampData.StageData 的窄视图）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrainingCampStage {
    pub stage_id: String,
    pub code: String,
    pub name: String,
}

/// 训练场静态表：关卡表 + 首通奖励。
#[derive(Debug, Clone, Default)]
pub struct TrainingGroundTables {
    stages: BTreeMap<String, TrainingCampStage>,
    reward: Option<RewardBundle>,
    unlock_stage_id: String,
}

impl TrainingGroundTables {
    /// 从内容包加载（缺表/缺字段时给空表，端点退化为所有关卡被拒）。
    pub fn load(package: &Package) -> Self {
        let mut tables = Self::default();
        let Some(root) = package.root_record(STORY_REVIEW_META_TABLE, STORY_REVIEW_META_ROOT_CLASS)
        else {
            return tables;
        };
        let Some(camp) = root.table(TRAINING_CAMP_DATA) else {
            return tables;
        };
        if let Some(consts) = camp.table(CONSTS) {
            tables.unlock_stage_id = consts.str("UnlockStageId").unwrap_or("").to_string();
            if let Some(bundle) = consts.table(REWARD_ITEM) {
                let reward = reward_bundle(package, bundle);
                if !reward.id.is_empty() && reward.count > 0 {
                    tables.reward = Some(reward);
                }
            }
        }
        if let Some(list) = camp.list(STAGE_DATA) {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else { continue };
                let Some(value) = entry.table("Value") else { continue };
                let stage_id = value
                    .str("StageId")
                    .or_else(|| entry.str("Key"))
                    .unwrap_or("")
                    .to_string();
                if stage_id.is_empty() {
                    continue;
                }
                let stage = TrainingCampStage {
                    stage_id: stage_id.clone(),
                    code: value.str("Code").unwrap_or("").to_string(),
                    name: value.str("Name").unwrap_or("").to_string(),
                };
                tables.stages.insert(stage_id, stage);
            }
        }
        tables
    }

    /// 已收录的关卡数。
    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }

    /// 关卡是否收录在本族表里（未收录一律拒绝开战）。
    pub fn has_stage(&self, stage_id: &str) -> bool {
        self.stages.contains_key(stage_id)
    }

    /// 取关卡行。
    pub fn stage(&self, stage_id: &str) -> Option<&TrainingCampStage> {
        self.stages.get(stage_id)
    }

    /// 首通奖励配置。
    pub fn reward(&self) -> Option<&RewardBundle> {
        self.reward.as_ref()
    }

    /// 训练场入口要求通关的主线关卡；空值表示内容包未配置门槛。
    pub fn unlock_stage_id(&self) -> &str {
        &self.unlock_stage_id
    }
}

/// battleStart 结果（battleId 由调用方生成；被拒时为空串）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrainingGroundStart {
    pub result: i64,
    pub battle_id: String,
    /// 战报解密密钥的登录时间快照，随 START WAL 保存。
    pub login_time: i64,
}

/// battleFinish 结果。
#[derive(Debug, Clone)]
pub struct TrainingGroundFinish {
    /// 通用战斗响应结果：0=已结算，1=无效上下文/战报。
    pub result: i64,
    /// 是否命中战斗凭证（false = 空增量响应，不写存档）。
    pub applied: bool,
    pub stage_id: Option<String>,
    /// 是否首通（true 才写 state=3、rts 并发奖）。
    pub first: bool,
    pub items: Vec<GrantedItem>,
}

impl Default for TrainingGroundFinish {
    fn default() -> Self {
        Self {
            result: 1,
            applied: false,
            stage_id: None,
            first: false,
            items: Vec::new(),
        }
    }
}

fn enum_type(package: &Package, ty: i64) -> String {
    package
        .enum_name(ITEM_TYPE_ENUM, ty)
        .unwrap_or("MATERIAL")
        .to_string()
}

fn reward_bundle(package: &Package, bundle: Record<'_>) -> RewardBundle {
    RewardBundle {
        id: bundle.str("Id").unwrap_or("").to_string(),
        count: bundle.i64("Count").unwrap_or(0),
        item_type: enum_type(package, bundle.i64("Type").unwrap_or(0)),
    }
}

/// 读整个 trainingGround 分区（缺失/非对象时给空对象）。
fn partition(state: &mut PlayerState) -> Value {
    match state.get(&[PARTITION]) {
        Some(value) if value.is_object() => value,
        _ => json!({}),
    }
}

/// 写回整个 trainingGround 分区。
fn store(state: &mut PlayerState, value: Value) -> Result<bool, RuleError> {
    Ok(state.set_value(&[PARTITION], value)?)
}

/// 取/建对象子键。
fn ensure_object_child<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    if !value.get(key).map(Value::is_object).unwrap_or(false) {
        if let Some(map) = value.as_object_mut() {
            map.insert(key.to_string(), json!({}));
        }
    }
    value.get_mut(key).expect("child just ensured")
}

/// 解密 battleData.isCheat（客户端 encryptIsCheat：battleId 每字节 +7 后 base64）。
///
/// 非法 base64 / 非 UTF-8 解回 None（结算按无上下文处理，不抛错）。
pub fn decrypt_is_cheat(is_cheat: &str) -> Option<String> {
    let decoded = BASE64.decode(is_cheat.trim()).ok()?;
    let bytes: Vec<u8> = decoded.iter().map(|value| value.wrapping_sub(7)).collect();
    String::from_utf8(bytes).ok()
}

/// 记录战斗凭证（battleStart / 重放共用）。
fn write_pending(
    state: &mut PlayerState,
    now: i64,
    stage_id: &str,
    battle_id: &str,
    login_time: Option<i64>,
) -> Result<i64, RuleError> {
    let login_time = login_time.unwrap_or_else(|| crate::tower::login_time_of(state));
    ext_set(
        state,
        &["trainingGround", PENDING_BATTLE],
        json!({ "stageId": stage_id, "battleId": battle_id, "loginTime": login_time, "ts": now }),
    )?;
    Ok(login_time)
}

/// /trainingGround/battleStart：校验关卡后记录战斗凭证。
pub fn battle_start(
    state: &mut PlayerState,
    tables: &TrainingGroundTables,
    now: i64,
    stage_id: Option<&str>,
    battle_id: &str,
) -> Result<TrainingGroundStart, RuleError> {
    let requested = stage_id.unwrap_or("").trim();
    let unlock_stage = tables.unlock_stage_id();
    let unlocked = unlock_stage.is_empty()
        || state
            .get_i64(&["dungeon", "stages", unlock_stage, "state"])
            .is_some_and(|value| value >= 2);
    if requested.is_empty() || !tables.has_stage(requested) || !unlocked || battle_id.is_empty() {
        return Ok(TrainingGroundStart {
            result: 1,
            battle_id: String::new(),
            login_time: 0,
        });
    }
    let login_time = write_pending(state, now, requested, battle_id, None)?;
    Ok(TrainingGroundStart {
        result: 0,
        battle_id: battle_id.to_string(),
        login_time,
    })
}

/// battleStart 的 WAL 重放（不查静态表：缺表也要能把凭证复原）。
pub fn battle_start_replay(
    state: &mut PlayerState,
    now: i64,
    stage_id: &str,
    battle_id: &str,
    login_time: Option<i64>,
) -> Result<(), RuleError> {
    write_pending(state, now, stage_id, battle_id, login_time)?;
    Ok(())
}

/// /trainingGround/battleFinish：按凭证归属结算首通。
pub fn battle_finish(
    state: &mut PlayerState,
    tables: &TrainingGroundTables,
    data: Option<&str>,
    is_cheat: Option<&str>,
    now: i64,
) -> Result<TrainingGroundFinish, RuleError> {
    let pending = ext_get(state, &["trainingGround", PENDING_BATTLE]);
    let stage_id = pending
        .as_ref()
        .and_then(|value| value.get("stageId"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let pending_battle = pending
        .as_ref()
        .and_then(|value| value.get("battleId"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let Some(stage_id) = stage_id else {
        return Ok(TrainingGroundFinish::default());
    };
    if pending_battle.is_empty() || !tables.has_stage(&stage_id) {
        return Ok(TrainingGroundFinish::default());
    }
    if is_cheat.is_some_and(|value| decrypt_is_cheat(value).as_deref() != Some(pending_battle)) {
        return Ok(TrainingGroundFinish::default());
    }
    let Some(data) = data.filter(|value| !value.is_empty()) else {
        return Ok(TrainingGroundFinish::default());
    };
    let login_time = pending
        .as_ref()
        .and_then(|value| value.get("loginTime"))
        .and_then(Value::as_i64)
        .unwrap_or_else(|| crate::tower::login_time_of(state));
    let Ok(report) = crate::tower::decrypt_battle_data(data, login_time) else {
        return Ok(TrainingGroundFinish::default());
    };
    let complete_state = report.get("completeState").and_then(Value::as_i64);
    if report.get("battleId").and_then(Value::as_str) != Some(pending_battle)
        || !complete_state.is_some_and(|value| (1..=CLEARED_STATE).contains(&value))
    {
        return Ok(TrainingGroundFinish::default());
    }
    let mut root = partition(state);
    let previous = root
        .get("stages")
        .and_then(|value| value.get(&stage_id))
        .and_then(|value| value.get("state"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let first = complete_state.is_some_and(|value| value >= 2) && previous != CLEARED_STATE;
    let rewards = if first {
        let Some(reward) = tables.reward().cloned() else {
            return Ok(TrainingGroundFinish::default());
        };
        vec![reward]
    } else {
        Vec::new()
    };
    // 首通不能把超出整数余额上限的奖励当作足额发放并消费凭证。
    for reward in &rewards {
        if let Some(field) = crate::item::status_field(&reward.item_type) {
            let held = state.get_i64(&["status", field]).unwrap_or(0);
            if held.checked_add(reward.count).is_none() {
                return Err(RuleError::bad_request("训练场奖励超过余额上限"));
            }
        }
    }
    let mut draft = state.fork();
    let items = grant_rewards(&mut draft, None, now, &rewards)?;
    // 管道未实际发货时不吞首通；例如内容包改为需要额外上下文的奖励类型。
    if first && items.is_empty() {
        return Ok(TrainingGroundFinish::default());
    }
    if first {
        let stages = ensure_object_child(&mut root, "stages");
        if let Some(map) = stages.as_object_mut() {
            map.insert(
                stage_id.clone(),
                json!({ "stageId": stage_id, "state": CLEARED_STATE, "rts": now }),
            );
        }
        store(&mut draft, root)?;
    }
    ext_remove(&mut draft, &["trainingGround", PENDING_BATTLE])?;
    *state = draft;
    Ok(TrainingGroundFinish {
        result: 0,
        applied: true,
        stage_id: Some(stage_id),
        first,
        items,
    })
}

/// battleFinish 的 WAL 重放（不查静态表；发奖按 payload 里的 items 复原）。
pub fn battle_finish_replay(
    state: &mut PlayerState,
    now: i64,
    stage_id: &str,
    first: bool,
    items: &[RewardBundle],
) -> Result<(), RuleError> {
    // 旧 op193 的 first/items 是当时已提交结果，不能用新胜负规则重判历史奖励。
    let mut draft = state.fork();
    let mut root = partition(&mut draft);
    ext_remove(&mut draft, &["trainingGround", PENDING_BATTLE])?;
    if first {
        let stages = ensure_object_child(&mut root, "stages");
        if let Some(map) = stages.as_object_mut() {
            map.insert(
                stage_id.to_string(),
                json!({ "stageId": stage_id, "state": CLEARED_STATE, "rts": now }),
            );
        }
        store(&mut draft, root)?;
    }
    if first && !items.is_empty() {
        grant_rewards(&mut draft, None, now, items)?;
    }
    *state = draft;
    Ok(())
}

