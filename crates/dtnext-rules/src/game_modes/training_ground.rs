// TrainingCampBattleFinishRequest 继承 CommonFinishBattleRequest。首通须核验战报，只有开战凭证不能发奖。

use std::collections::BTreeMap;

use dtnext_data::Package;
use dtnext_rules_core::reward::RewardBundle;
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use dtnext_rules_core::report::decrypt_is_cheat;
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards;
use crate::{GrantedItem, RuleError};

pub use dtnext_rules_core::tables::{STORY_REVIEW_META_TABLE, STORY_REVIEW_META_ROOT_CLASS};
pub const TRAINING_CAMP_DATA: &str = "TrainingCampData";
pub const STAGE_DATA: &str = "StageData";
pub const CONSTS: &str = "Consts";
pub const REWARD_ITEM: &str = "RewardItem";
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
pub const PARTITION: &str = "trainingGround";
pub const PENDING_BATTLE: &str = "pending";
/// 已通关的 stage.state（四份真实存档实证：通关 = 3）。
pub const CLEARED_STATE: i64 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrainingCampStage {
    pub stage_id: String,
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct TrainingGroundTables {
    stages: BTreeMap<String, TrainingCampStage>,
    reward: Option<RewardBundle>,
    unlock_stage_id: String,
}

impl TrainingGroundTables {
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
                let reward = RewardBundle::from_record(package, bundle);
                if !reward.id.is_empty() && reward.count > 0 {
                    tables.reward = Some(reward);
                }
            }
        }
        if let Some(list) = camp.list(STAGE_DATA) {
            for index in 0..list.len() {
                let Some(entry) = list.table(index) else {
                    continue;
                };
                let Some(value) = entry.table("Value") else {
                    continue;
                };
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

    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }

    pub fn has_stage(&self, stage_id: &str) -> bool {
        self.stages.contains_key(stage_id)
    }

    pub fn stage(&self, stage_id: &str) -> Option<&TrainingCampStage> {
        self.stages.get(stage_id)
    }

    pub fn reward(&self) -> Option<&RewardBundle> {
        self.reward.as_ref()
    }

    pub fn unlock_stage_id(&self) -> &str {
        &self.unlock_stage_id
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrainingGroundStart {
    pub result: i64,
    pub battle_id: String,
    /// 解密战报使用开战时的登录时间。
    pub login_time: i64,
}

#[derive(Debug, Clone)]
pub struct TrainingGroundFinish {
    pub result: i64,
    pub applied: bool,
    pub stage_id: Option<String>,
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

fn partition(state: &mut PlayerState) -> Value {
    match state.get(&[PARTITION]) {
        Some(value) if value.is_object() => value,
        _ => json!({}),
    }
}

fn store(state: &mut PlayerState, value: Value) -> Result<bool, RuleError> {
    Ok(state.set_value(&[PARTITION], value)?)
}

fn ensure_object_child<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    if !value.get(key).map(Value::is_object).unwrap_or(false) {
        if let Some(map) = value.as_object_mut() {
            map.insert(key.to_string(), json!({}));
        }
    }
    value.get_mut(key).expect("child just ensured")
}

// 仅新建满档模板可直接生成训练进度，首通仍须实际发奖。
pub(crate) fn seed_template_completion(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let tables = TrainingGroundTables::load(package);
    if tables.stages.is_empty() || !entry_unlocked(state, &tables) {
        return Ok(());
    }
    let Some(reward) = tables.reward() else {
        return Ok(());
    };
    let mut draft = state.fork();
    let mut root = partition(&mut draft);
    for id in tables.stages.keys() {
        if stage_cleared(&root, id) {
            continue;
        }
        if grant_first_clear_reward(&mut draft, now, reward)?.is_empty() {
            return Err(RuleError::internal("训练场模板的首通奖励未实际发放"));
        }
        record_first_clear(&mut root, id, now);
    }
    store(&mut draft, root)?;
    *state = draft;
    Ok(())
}

fn entry_unlocked(state: &mut PlayerState, tables: &TrainingGroundTables) -> bool {
    let unlock_stage = tables.unlock_stage_id();
    unlock_stage.is_empty()
        || state
            .get_i64(&["dungeon", "stages", unlock_stage, "state"])
            .is_some_and(|value| value >= 2)
}

fn stage_cleared(root: &Value, stage_id: &str) -> bool {
    root.get("stages")
        .and_then(|value| value.get(stage_id))
        .and_then(|value| value.get("state"))
        .and_then(Value::as_i64)
        == Some(CLEARED_STATE)
}

fn record_first_clear(root: &mut Value, stage_id: &str, now: i64) {
    let stages = ensure_object_child(root, "stages");
    if let Some(map) = stages.as_object_mut() {
        map.insert(
            stage_id.to_string(),
            json!({ "stageId": stage_id, "state": CLEARED_STATE, "rts": now }),
        );
    }
}

fn grant_first_clear_reward(
    draft: &mut PlayerState,
    now: i64,
    reward: &RewardBundle,
) -> Result<Vec<GrantedItem>, RuleError> {
    // A clamped balance must not be counted as a complete first-clear grant.
    if let Some(field) = dtnext_rules_core::item::status_field(&reward.item_type) {
        let held = draft.get_i64(&["status", field]).unwrap_or(0);
        if held.checked_add(reward.count).is_none() {
            return Err(RuleError::bad_request("训练场奖励超过余额上限"));
        }
    }
    grant_rewards(draft, None, now, std::slice::from_ref(reward))
}

fn write_pending(
    state: &mut PlayerState,
    now: i64,
    stage_id: &str,
    battle_id: &str,
    login_time: Option<i64>,
) -> Result<i64, RuleError> {
    let login_time = login_time.unwrap_or_else(|| dtnext_rules_core::report::login_time_of(state));
    ext_set(
        state,
        &["trainingGround", PENDING_BATTLE],
        json!({ "stageId": stage_id, "battleId": battle_id, "loginTime": login_time, "ts": now }),
    )?;
    Ok(login_time)
}

pub fn battle_start(
    state: &mut PlayerState,
    tables: &TrainingGroundTables,
    now: i64,
    stage_id: Option<&str>,
    battle_id: &str,
) -> Result<TrainingGroundStart, RuleError> {
    let requested = stage_id.unwrap_or("").trim();
    if requested.is_empty()
        || !tables.has_stage(requested)
        || !entry_unlocked(state, tables)
        || battle_id.is_empty()
    {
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
        .unwrap_or_else(|| dtnext_rules_core::report::login_time_of(state));
    let Ok(report) = dtnext_rules_core::report::decrypt_battle_data(data, login_time) else {
        return Ok(TrainingGroundFinish::default());
    };
    let complete_state = report.get("completeState").and_then(Value::as_i64);
    if report.get("battleId").and_then(Value::as_str) != Some(pending_battle)
        || !complete_state.is_some_and(|value| (1..=CLEARED_STATE).contains(&value))
    {
        return Ok(TrainingGroundFinish::default());
    }
    let mut root = partition(state);
    let first = complete_state.is_some_and(|value| value >= 2) && !stage_cleared(&root, &stage_id);
    let mut draft = state.fork();
    let items = if first {
        let Some(reward) = tables.reward() else {
            return Ok(TrainingGroundFinish::default());
        };
        grant_first_clear_reward(&mut draft, now, reward)?
    } else {
        Vec::new()
    };
    // 管道未实际发货时不吞首通；例如内容包改为需要额外上下文的奖励类型。
    if first && items.is_empty() {
        return Ok(TrainingGroundFinish::default());
    }
    if first {
        record_first_clear(&mut root, &stage_id, now);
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

#[cfg(test)]
mod template_tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with real CN 2.8.01 data"]
    fn maxed_template_training_ground_projects_authored_first_clears_once() -> Result<(), RuleError> {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE").expect("e79 package");
        let package = Package::open(path)?;
        let now = 1_797_744_000;
        let tables = TrainingGroundTables::load(&package);
        let reward = tables.reward().expect("native reward");
        assert_eq!(tables.stage_count(), 7);
        assert_eq!((reward.id.as_str(), reward.count), ("4003", 200));
        let field = dtnext_rules_core::item::status_field(&reward.item_type).unwrap();

        let mut ordinary = crate::save_template(crate::SaveTemplate::NewPlayer, Some(&package), now)?;
        let ordinary_balance = ordinary.get_i64(&["status", field]);
        seed_template_completion(&mut ordinary, &package, now)?;
        assert_eq!(ordinary.get_i64(&["status", field]), ordinary_balance);
        assert_ne!(
            ordinary.get_i64(&[PARTITION, "stages", "ch_6", "state"]),
            Some(CLEARED_STATE)
        );

        let mut full = crate::save_template(crate::SaveTemplate::Maxed, Some(&package), now)?;
        let mut bytes = Vec::new();
        full.write_client_user_into(&mut bytes);
        let user: Value = serde_json::from_slice(&bytes).unwrap();
        let stages = user[PARTITION]["stages"].as_object().expect("client stages");
        assert_eq!(stages.len(), tables.stage_count());
        for id in tables.stages.keys() {
            assert_eq!(stages[id], json!({"stageId": id, "state": CLEARED_STATE, "rts": now}));
        }
        assert!(ext_get(&mut full, &[PARTITION, PENDING_BATTLE]).is_none());
        let old_balance = full.get_i64(&["status", field]).unwrap();
        seed_template_completion(&mut full, &package, now + 1)?;
        assert_eq!(full.get_i64(&["status", field]), Some(old_balance));
        assert_eq!(full.get_i64(&[PARTITION, "stages", "ch_6", "rts"]), Some(now));

        let mut partial = full.fork();
        let mut partial_root = partition(&mut partial);
        ensure_object_child(&mut partial_root, "stages")
            .as_object_mut().unwrap().remove("ch_6");
        store(&mut partial, partial_root)?;
        seed_template_completion(&mut partial, &package, now + 2)?;
        assert_eq!(partial.get_i64(&["status", field]), Some(old_balance + reward.count));
        assert_eq!(partial.get_i64(&[PARTITION, "stages", "ch_6", "state"]), Some(CLEARED_STATE));
        assert_eq!(partial.get_i64(&[PARTITION, "stages", "ch_6", "rts"]), Some(now + 2));
        assert_eq!(partial.get_i64(&[PARTITION, "stages", "ch_7", "rts"]), Some(now));
        Ok(())
    }
}
