//! 普通作战状态收据的恢复与跨记录保护；不重新解释奖励或活动规则。

use super::*;
use anyhow::Context as _;
use dtnext_store::wal::Record;
pub(crate) fn is_quest_commit(op: u16) -> bool {
    matches!(op, OP_SQUAD_FORMATION
                | OP_CHANGE_SQUAD_NAME
                | OP_UNLOCK_HIDE_STAGE
                | OP_FINISH_STORY_STAGE
                | OP_GET_MAINLINE_CACHE
                | OP_GET_COW_LEVEL_REWARD
                | OP_GET_MAINLINE_RECORD_REWARDS
                | OP_QUEST_SAVE_REPLAY)
}

pub(crate) fn apply_quest_commit(state: &mut PlayerState, record: &Record) -> anyhow::Result<bool> {
    if !is_quest_commit(record.op) {
        return Ok(false);
    }
    let payload: Value = dtnext_json::from_slice(&record.payload).context("invalid WAL JSON payload")?;
    let parts = payload["partitions"].as_object().context("quest WAL missing partitions")?;
    persist::apply_partitions(state, parts)?;
    Ok(true)
}

/// 普通开战/结算使用共用分区信封；仅本域的内部 operation 由此解释。
pub(crate) fn apply_battle_result(state: &mut PlayerState, payload: &Value) -> anyhow::Result<bool> {
    let Some(operation) = payload["operation"].as_u64() else {
        return Ok(false);
    };
    if operation != u64::from(OP_QUEST_BATTLE_START) && operation != u64::from(OP_QUEST_BATTLE_FINISH) {
        return Ok(false);
    }
    let parts = payload["partitions"].as_object().context("partition commit WAL missing partitions")?;
    persist::apply_partitions(state, parts)?;
    Ok(true)
}
pub(crate) fn overlaps_quest_counters(quest: &Record, medal: &Record) -> bool {
    if medal.op != OP_MEDAL_BATTLE_ACHIEVE
        || quest.op != persist::OP_USER_COMMIT_V2
        || quest.seq.checked_add(1) != Some(medal.seq)
        || quest.ts != medal.ts
        || quest.uid != medal.uid
    {
        return false;
    }
    use serde_json::Value;
    let (Ok(commit), Ok(event)) = (
        dtnext_json::from_slice::<Value>(&quest.payload),
        dtnext_json::from_slice::<Value>(&medal.payload),
    ) else {
        return false;
    };
    if commit["operation"].as_u64() != Some(u64::from(OP_QUEST_BATTLE_FINISH)) {
        return false;
    }
    let Some(totals) = commit.pointer("/partitions/dnExt/medal/counters").and_then(Value::as_object)
    else {
        return false;
    };
    event["counters"].as_array().is_some_and(|counters| {
        counters.iter().any(|row| {
            let (Some(key), Some(increment)) = (row[0].as_str(), row[1].as_i64()) else {
                return false;
            };
            increment > 0 && totals.get(key).and_then(Value::as_i64).is_some_and(|total| total >= increment)
        })
    })
}
