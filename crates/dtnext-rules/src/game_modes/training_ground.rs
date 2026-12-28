// TrainingCampBattleFinishRequest 继承 CommonFinishBattleRequest。首通须核验战报，只有开战凭证不能发奖。

use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::report::decrypt_is_cheat;
use dtnext_rules_core::tables::STORY_REVIEW_META_TABLE;
use crate::ext::{ext_get, ext_remove, ext_set};
use crate::grant::grant_rewards;
use super::progress;

const PARTITION: &str = "trainingGround";
const PENDING: &[&str] = &[PARTITION, "pending"];
/// 已通关的 stage.state（四份真实存档实证：通关 = 3）。
const CLEARED_STATE: i64 = 3;

#[derive(Debug, Clone, Default)]
pub struct TrainingGroundTables {
    stages: BTreeSet<String>,
    reward: Option<RewardBundle>,
    unlock_stage_id: String,
}

impl TrainingGroundTables {
    pub fn load(package: &Package) -> RuleResult<Self> {
        let Some(root) = package.root(STORY_REVIEW_META_TABLE) else { return Ok(Self::default()) };
        let camp = root.table("TrainingCampData").or_internal("训练场配置缺失")?;
        let consts = camp.table("Consts").or_internal("训练场常量缺失")?;
        let reward = consts.table("RewardItem").or_internal("训练场首通奖励缺失")?;
        let mut tables = Self {
            unlock_stage_id: consts.nonempty_str("UnlockStageId").or_internal("训练场解锁关卡无效")?.to_owned(),
            reward: Some(RewardBundle::try_from_record(package, reward, |id| !id.is_empty())
                .map_err(|_| RuleError::internal("训练场首通奖励无效"))?),
            ..Self::default()
        };
        let stages = camp.list("StageData").or_internal("训练场关卡列表缺失")?;
        for index in 0..stages.len() {
            let entry = stages.table(index).or_internal("训练场关卡记录无效")?;
            let value = entry.table("Value").or_internal("训练场关卡配置缺失")?;
            let id = entry.nonempty_str("Key").or_internal("训练场关卡键无效")?;
            RuleError::internal_if(value.str("StageId") != Some(id), "训练场关卡键与编号不符")?;
            tables.stages.insert(id.to_owned());
        }
        Ok(tables)
    }

    pub fn stage_count(&self) -> usize {
        self.stages.len()
    }

    pub fn reward(&self) -> Option<&RewardBundle> {
        self.reward.as_ref()
    }

    fn entry_unlocked(&self, state: &mut PlayerState) -> bool {
        self.unlock_stage_id.is_empty()
            || dtnext_rules_core::activity::stage_cleared(state, &self.unlock_stage_id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrainingGroundStart {
    pub result: i64,
    pub battle_id: String,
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

// 仅新建满档模板可直接生成训练进度，首通仍须实际发奖。
pub(crate) fn seed_template_completion(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult {
    let tables = TrainingGroundTables::load(package)?;
    if tables.stages.is_empty() || !tables.entry_unlocked(state) {
        return Ok(());
    }
    let reward = some_or!(tables.reward(), return Ok(()));
    state.try_update(|draft| {
        for id in &tables.stages {
            if !stage_cleared(draft, id) {
                let items = grant_first_clear(draft, id, now, reward)?;
                RuleError::internal_if(items.is_empty(), "训练场模板的首通奖励未实际发放")?;
            }
        }
        Ok(())
    })
}

fn stage_cleared(state: &mut PlayerState, stage_id: &str) -> bool {
    state.get_i64(&[PARTITION, "stages", stage_id, "state"]) == Some(CLEARED_STATE)
}

fn grant_first_clear(
    draft: &mut PlayerState,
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
        progress::write(
            draft,
            &[PARTITION, "stages", stage_id],
            json!({ "stageId": stage_id, "state": CLEARED_STATE, "rts": now }),
        )?;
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
    if !tables.stages.contains(requested)
        || !tables.entry_unlocked(state)
        || battle_id.is_empty()
    {
        return Ok(TrainingGroundStart {
            result: 1,
            battle_id: String::new(),
        });
    }
    let login_time = dtnext_rules_core::report::login_time_of(state);
    ext_set(
        state,
        PENDING,
        json!({ "stageId": requested, "battleId": battle_id, "loginTime": login_time, "ts": now }),
    )?;
    Ok(TrainingGroundStart {
        result: 0,
        battle_id: battle_id.to_string(),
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
    let pending = some_or!(ext_get(state, PENDING), return rejected());
    let stage_id = some_or!(pending.field_str("stageId"), return rejected());
    let pending_battle = pending["battleId"].str_or_empty();
    if pending_battle.is_empty() || !tables.stages.contains(stage_id) {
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
    let first = complete_state.is_some_and(|value| value >= 2) && !stage_cleared(state, stage_id);
    let mut draft = state.fork();
    let items = if first {
        let reward = some_or!(tables.reward(), return rejected());
        let items = grant_first_clear(&mut draft, stage_id, now, reward)?;
        if items.is_empty() {
            return rejected();
        }
        items
    } else {
        Vec::new()
    };
    ext_remove(&mut draft, PENDING)?;
    *state = draft;
    Ok(TrainingGroundFinish {
        result: 0,
        applied: true,
        stage_id: Some(stage_id.to_owned()),
        first,
        items,
    })
}
