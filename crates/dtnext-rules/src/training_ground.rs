//! 训练场（trainingGround 2 端点）。
//!
//! 语义按参考实现 app/game/modules/activities/trainingGround/ 与 activities/shared/activity-battle.ts：
//! - battleStart：请求只带 stageId（TrainingCampStartBattleRequest { stageId }）。关卡表不在 StageTable，
//!   而在 story_review_meta_table.TrainingCampData.StageData（ch_1..ch_7，无解锁前置、无理智/掉落）。
//!   缺 stageId 或未收录关卡一律回被拒骨架（result=1、battleId 空串），不落凭证；合法关卡记
//!   battle 凭证（battleId/stageId/ts）并回规范开战骨架（其余字段恒 0/false）。
//! - battleFinish：请求只带 data / battleData.isCheat（加密 battleId，客户端也可能给扁平 isCheat）。
//!   归属经 decrypt_is_cheat 还原 battleId 后与凭证比对（训练场结算请求与战报都没有 stageId，
//!   归属只能来自 battleStart 落库的凭证）。命中后消费凭证：首通写
//!   trainingGround.stages[stageId] = { stageId, state: 3, rts: now } 并发放
//!   TrainingCampData.Consts.rewardItem（本仓数据为 4003 合成玉×200）；重复通关幂等
//!   （空 firstRewards、不重复发奖）。无凭证 / 凭证不匹配 / 缺奖励配置一律回空 firstRewards
//!   的空增响应，不写状态。
//!
//! 与参考实现的差异：① 参考实现把 BattleInfo 落在账号库（battle_infos 表），本仓没有独立
//!   账号库，凭证写进玩家存档的 trainingGround.pendingBattle（客户端忽略未知附加键，WAL 可
//!   确定性重放）；② 训练场是上下文结算族（不需要战报内容），故不解析 data（坏战报不影响
//!   结算，与参考实现的 context-only 规则一致）；③ 缺奖励配置时参考实现留凭证不结算，本仓
//!   同样不消费凭证。

use std::collections::BTreeMap;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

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
/// battleStart 写入、battleFinish 消费的战斗凭证键（存档附加键，客户端忽略）。
pub const PENDING_BATTLE: &str = "pendingBattle";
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
}

/// battleStart 结果（battleId 由调用方生成；被拒时为空串）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrainingGroundStart {
    pub result: i64,
    pub battle_id: String,
}

/// battleFinish 结果。
#[derive(Debug, Clone, Default)]
pub struct TrainingGroundFinish {
    /// 是否命中战斗凭证（false = 空增量响应，不写存档）。
    pub applied: bool,
    pub stage_id: Option<String>,
    /// 是否首通（true 才写 state=3、rts 并发奖）。
    pub first: bool,
    pub items: Vec<GrantedItem>,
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
) -> Result<(), RuleError> {
    let mut root = partition(state);
    if let Some(map) = root.as_object_mut() {
        map.insert(
            PENDING_BATTLE.to_string(),
            json!({ "stageId": stage_id, "battleId": battle_id, "ts": now }),
        );
    }
    store(state, root)?;
    Ok(())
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
    if requested.is_empty() || !tables.has_stage(requested) {
        return Ok(TrainingGroundStart {
            result: 1,
            battle_id: String::new(),
        });
    }
    write_pending(state, now, requested, battle_id)?;
    Ok(TrainingGroundStart {
        result: 0,
        battle_id: battle_id.to_string(),
    })
}

/// battleStart 的 WAL 重放（不查静态表：缺表也要能把凭证复原）。
pub fn battle_start_replay(
    state: &mut PlayerState,
    now: i64,
    stage_id: &str,
    battle_id: &str,
) -> Result<(), RuleError> {
    write_pending(state, now, stage_id, battle_id)
}

/// /trainingGround/battleFinish：按凭证归属结算首通。
pub fn battle_finish(
    state: &mut PlayerState,
    tables: &TrainingGroundTables,
    is_cheat: Option<&str>,
    now: i64,
) -> Result<TrainingGroundFinish, RuleError> {
    let Some(battle_id) = is_cheat.and_then(decrypt_is_cheat) else {
        return Ok(TrainingGroundFinish::default());
    };
    let mut root = partition(state);
    let pending = root.get(PENDING_BATTLE).cloned();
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
    if pending_battle != battle_id {
        return Ok(TrainingGroundFinish::default());
    }
    // 训练场是上下文结算族：缺奖励配置时按参考实现的 guard 分支不结算、不消费凭证。
    let Some(reward) = tables.reward().cloned() else {
        return Ok(TrainingGroundFinish::default());
    };
    if let Some(map) = root.as_object_mut() {
        map.remove(PENDING_BATTLE);
    }
    let first = {
        let stages = ensure_object_child(&mut root, "stages");
        let previous = stages
            .get(&stage_id)
            .and_then(|value| value.get("state"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if previous != CLEARED_STATE {
            if let Some(map) = stages.as_object_mut() {
                map.insert(
                    stage_id.clone(),
                    json!({ "stageId": stage_id, "state": CLEARED_STATE, "rts": now }),
                );
            }
            true
        } else {
            false
        }
    };
    store(state, root)?;
    let items = if first {
        grant_rewards(state, None, now, &[reward])?
    } else {
        Vec::new()
    };
    Ok(TrainingGroundFinish {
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
    let mut root = partition(state);
    if let Some(map) = root.as_object_mut() {
        map.remove(PENDING_BATTLE);
    }
    if first {
        let stages = ensure_object_child(&mut root, "stages");
        if let Some(map) = stages.as_object_mut() {
            map.insert(
                stage_id.to_string(),
                json!({ "stageId": stage_id, "state": CLEARED_STATE, "rts": now }),
            );
        }
    }
    store(state, root)?;
    if first && !items.is_empty() {
        grant_rewards(state, None, now, items)?;
    }
    Ok(())
}

