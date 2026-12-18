//! 回溯内容的开放时间与玩家存档中的解锁标记分开判断。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::tables::{RETRO_ACT_LIST, RETRO_TABLE};

pub fn archive_open(package: &Package, retro_id: &str, now: i64) -> bool {
    package
        .record(RETRO_TABLE, RETRO_ACT_LIST, retro_id)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| start > 0 && now >= start)
}

pub fn block_open(state: &mut PlayerState, retro_id: &str) -> bool {
    flag(state, &["retro", "block", retro_id, "open"])
}

/// 旧档也使用数字标记，沿用非零整数视为已开启或已领取的口径。
pub fn flag(state: &mut PlayerState, path: &[&str]) -> bool {
    match state.get(path) {
        Some(Value::Bool(value)) => value,
        Some(Value::Number(value)) => value.as_i64().is_some_and(|value| value != 0),
        _ => false,
    }
}
