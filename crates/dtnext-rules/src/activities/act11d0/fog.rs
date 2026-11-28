use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};

use crate::battle::{default_stage_state, STAGE_TABLE};
use crate::item::ITEM_TYPE_ENUM;
use crate::RuleError;

const FOG_TABLE: &str = "StageFogInfo";
pub const WARRANT_ID: &str = "act11d0_token_warrant";

fn lock_id(stage_id: &str) -> Option<&'static str> {
    match stage_id {
        "act11d0_s01" => Some("act11d0_lock01"),
        "act11d0_s02" => Some("act11d0_lock02"),
        _ => None,
    }
}

pub fn is_fog_stage(stage_id: &str) -> bool {
    lock_id(stage_id).is_some()
}

fn unlocked(state: &mut PlayerState, stage_id: &str) -> bool {
    // StageDataUtil 以普通关卡条目是否存在判定迷雾状态。
    state.contains(&["dungeon", "stages", stage_id])
}

pub fn require_unlocked(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let normal_stage = stage_id.strip_suffix("#f#").unwrap_or(stage_id);
    if is_fog_stage(normal_stage)
        && super::active_id(package, now).is_some()
        && !unlocked(state, normal_stage)
    {
        return Err(RuleError::bad_request("关卡迷雾尚未解锁"));
    }
    Ok(())
}

fn fog_record<'a>(package: &'a Package, lock: &str) -> Result<Record<'a>, RuleError> {
    package
        .record(STAGE_TABLE, FOG_TABLE, lock)
        .ok_or_else(|| RuleError::internal("关卡迷雾配置缺失"))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnlockReceipt {
    stage_id: String,
    warrants_left: i64,
}

pub fn prepare_unlock(
    state: &mut PlayerState,
    package: &Package,
    stage_id: &str,
    now: i64,
) -> Result<Option<UnlockReceipt>, RuleError> {
    let Some(lock) = lock_id(stage_id) else {
        // 其他活动的同一路由仍返回原有空增量。
        let known = package
            .keys(STAGE_TABLE, FOG_TABLE)
            .into_iter()
            .flatten()
            .any(|lock| {
                package
                    .record(STAGE_TABLE, FOG_TABLE, &lock)
                    .and_then(|record| record.str("StageId"))
                    == Some(stage_id)
            });
        return if known {
            Ok(None)
        } else {
            Err(RuleError::bad_request("未知的迷雾关卡"))
        };
    };
    if super::active_id(package, now).is_none() {
        return Err(RuleError::bad_request("限时活动关卡未开放"));
    }
    if unlocked(state, stage_id) {
        return Ok(None);
    }

    let record = fog_record(package, lock)?;
    let cost = record.i64("UnlockItemNum").unwrap_or_default();
    let item_type = record
        .i64("UnlockItemType")
        .and_then(|kind| package.enum_name(ITEM_TYPE_ENUM, kind));
    let Some(prerequisite) = record.str("PreposedStageId").filter(|id| !id.is_empty()) else {
        return Err(RuleError::internal("关卡迷雾前置配置缺失"));
    };
    if record.str("StageId") != Some(stage_id)
        || record.str("UnlockItemId") != Some(WARRANT_ID)
        || item_type != Some("MATERIAL")
        || cost <= 0
    {
        return Err(RuleError::internal("关卡迷雾配置无效"));
    }
    if let Some(previous_lock) = record.str("PreposedLockId").filter(|id| !id.is_empty()) {
        let previous = fog_record(package, previous_lock)?;
        let previous_stage = previous
            .str("StageId")
            .ok_or_else(|| RuleError::internal("前置迷雾关卡配置缺失"))?;
        if !unlocked(state, previous_stage) {
            return Err(RuleError::bad_request("前置关卡迷雾尚未解锁"));
        }
    }
    if state
        .get_i64(&["dungeon", "stages", prerequisite, "state"])
        .unwrap_or(0)
        < 2
    {
        return Err(RuleError::bad_request("迷雾关卡的前置关卡尚未通关"));
    }

    let balance = state.inventory_count(WARRANT_ID);
    if balance < cost {
        return Err(RuleError::bad_request("沃伦姆德搜查令不足"));
    }
    Ok(Some(UnlockReceipt {
        stage_id: stage_id.to_owned(),
        warrants_left: balance - cost,
    }))
}

impl UnlockReceipt {
    pub fn apply(&self, state: &mut PlayerState) -> Result<(), RuleError> {
        if !is_fog_stage(&self.stage_id) || self.warrants_left < 0 {
            return Err(RuleError::internal("迷雾解锁回执无效"));
        }
        if !unlocked(state, &self.stage_id) {
            state.set_i64(&["inventory", WARRANT_ID], self.warrants_left)?;
            state.set_value(
                &["dungeon", "stages", &self.stage_id],
                default_stage_state(&self.stage_id),
            )?;
        }
        Ok(())
    }
}
