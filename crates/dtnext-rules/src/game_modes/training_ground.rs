// TrainingCampBattleFinishRequest 继承 CommonFinishBattleRequest。首通须核验战报，只有开战凭证不能发奖。

use std::collections::BTreeMap;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::report::decrypt_is_cheat;
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards;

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
        let root = some_or!(
            package.root_record(STORY_REVIEW_META_TABLE, STORY_REVIEW_META_ROOT_CLASS),
            return tables,
        );
        let camp = some_or!(root.table(TRAINING_CAMP_DATA), return tables);
        if let Some(consts) = camp.table(CONSTS) {
            tables.unlock_stage_id = consts.str("UnlockStageId").unwrap_or("").to_string();
            tables.reward = consts.table(REWARD_ITEM)
                .map(|bundle| RewardBundle::from_record(package, bundle))
                .filter(|reward| !reward.id.is_empty() && reward.count > 0);
        }
        for entry in camp.records(STAGE_DATA) {
            let value = some_or!(entry.table("Value"), continue);
            let id = value.str("StageId").or_else(|| entry.str("Key"));
            let id = some_or!(id.filter(|id| !id.is_empty()), continue);
            tables.stages.insert(id.to_owned(), TrainingCampStage {
                stage_id: id.to_owned(),
                code: value.str("Code").unwrap_or_default().to_owned(),
                name: value.str("Name").unwrap_or_default().to_owned(),
            });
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
    state.get(&[PARTITION]).filter(Value::is_object).unwrap_or_else(|| json!({}))
}

fn store(state: &mut PlayerState, value: Value) -> RuleResult<bool> {
    Ok(state.set_value(&[PARTITION], value)?)
}

// 仅新建满档模板可直接生成训练进度，首通仍须实际发奖。
pub(crate) fn seed_template_completion(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult {
    let tables = TrainingGroundTables::load(package);
    if tables.stages.is_empty() || !entry_unlocked(state, &tables) {
        return Ok(());
    }
    let reward = some_or!(tables.reward(), return Ok(()));
    state.try_update(|draft| {
        let mut root = partition(draft);
        for id in tables.stages.keys() {
            if !stage_cleared(&root, id) {
                let items = grant_first_clear(draft, &mut root, id, now, reward)?;
                RuleError::internal_if(items.is_empty(), "训练场模板的首通奖励未实际发放")?;
            }
        }
        store(draft, root)?;
        Ok(())
    })
}

fn entry_unlocked(state: &mut PlayerState, tables: &TrainingGroundTables) -> bool {
    let unlock_stage = tables.unlock_stage_id();
    unlock_stage.is_empty()
        || dtnext_rules_core::activity::stage_cleared(state, unlock_stage)
}

fn stage_cleared(root: &Value, stage_id: &str) -> bool {
    root["stages"][stage_id]["state"].as_i64() == Some(CLEARED_STATE)
}

fn grant_first_clear(
    draft: &mut PlayerState,
    root: &mut Value,
    stage_id: &str,
    now: i64,
    reward: &RewardBundle,
) -> RuleResult<Vec<GrantedItem>> {
    // A clamped balance must not be counted as a complete first-clear grant.
    if let Some(field) = dtnext_rules_core::item::status_field(&reward.item_type) {
        let held = draft.get_i64(&["status", field]).unwrap_or(0);
        RuleError::reject_if(held.checked_add(reward.count).is_none(), "训练场奖励超过余额上限")?;
    }
    let items = grant_rewards(draft, None, now, std::slice::from_ref(reward))?;
    // 缺少发奖所需上下文时，保留首通资格。
    if !items.is_empty() {
        if !root["stages"].is_object() {
            root["stages"] = json!({});
        }
        root["stages"][stage_id] = json!({ "stageId": stage_id, "state": CLEARED_STATE, "rts": now });
    }
    Ok(items)
}

pub fn battle_start(
    state: &mut PlayerState,
    tables: &TrainingGroundTables,
    now: i64,
    stage_id: Option<&str>,
    battle_id: &str,
) -> RuleResult<TrainingGroundStart> {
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
    let login_time = dtnext_rules_core::report::login_time_of(state);
    ext_set(
        state,
        &[PARTITION, PENDING_BATTLE],
        json!({ "stageId": requested, "battleId": battle_id, "loginTime": login_time, "ts": now }),
    )?;
    Ok(TrainingGroundStart {
        result: 0,
        battle_id: battle_id.to_string(),
        login_time,
    })
}

pub fn battle_finish(
    state: &mut PlayerState,
    tables: &TrainingGroundTables,
    data: Option<&str>,
    is_cheat: Option<&str>,
    now: i64,
) -> RuleResult<TrainingGroundFinish> {
    let rejected = || Ok(TrainingGroundFinish::default());
    let pending = some_or!(ext_get(state, &[PARTITION, PENDING_BATTLE]), return rejected());
    let stage_id = some_or!(pending.field_str("stageId"), return rejected());
    let pending_battle = pending["battleId"].str_or_empty();
    if pending_battle.is_empty() || !tables.has_stage(stage_id) {
        return rejected();
    }
    if is_cheat.is_some_and(|value| decrypt_is_cheat(value).as_deref() != Some(pending_battle)) {
        return rejected();
    }
    let data = some_or!(data.filter(|value| !value.is_empty()), return rejected());
    let login_time = pending.field_i64("loginTime")
        .unwrap_or_else(|| dtnext_rules_core::report::login_time_of(state));
    let Ok(report) = dtnext_rules_core::report::decrypt_battle_data(data, login_time) else {
        return rejected();
    };
    let complete_state = report.field_i64("completeState");
    if report.field_str("battleId") != Some(pending_battle)
        || !complete_state.is_some_and(|value| (1..=CLEARED_STATE).contains(&value))
    {
        return rejected();
    }
    let mut root = partition(state);
    let first = complete_state.is_some_and(|value| value >= 2) && !stage_cleared(&root, stage_id);
    let mut draft = state.fork();
    let items = if first {
        let reward = some_or!(tables.reward(), return rejected());
        let items = grant_first_clear(&mut draft, &mut root, stage_id, now, reward)?;
        if items.is_empty() {
            return rejected();
        }
        store(&mut draft, root)?;
        items
    } else {
        Vec::new()
    };
    ext_remove(&mut draft, &[PARTITION, PENDING_BATTLE])?;
    *state = draft;
    Ok(TrainingGroundFinish {
        result: 0,
        applied: true,
        stage_id: Some(stage_id.to_owned()),
        first,
        items,
    })
}

#[cfg(test)]
mod template_tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE with real CN 2.8.01 data"]
    fn maxed_template_training_ground_projects_authored_first_clears_once() -> RuleResult {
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
        partial_root["stages"].as_object_mut().unwrap().remove("ch_6");
        store(&mut partial, partial_root)?;
        seed_template_completion(&mut partial, &package, now + 2)?;
        assert_eq!(partial.get_i64(&["status", field]), Some(old_balance + reward.count));
        assert_eq!(partial.get_i64(&[PARTITION, "stages", "ch_6", "state"]), Some(CLEARED_STATE));
        assert_eq!(partial.get_i64(&[PARTITION, "stages", "ch_6", "rts"]), Some(now + 2));
        assert_eq!(partial.get_i64(&[PARTITION, "stages", "ch_7", "rts"]), Some(now));
        Ok(())
    }
}
