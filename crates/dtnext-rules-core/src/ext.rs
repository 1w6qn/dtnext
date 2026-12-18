//! 服务端扩展路径。客户端全量状态和增量均不包含该分区。


use dtnext_state::PlayerState;
use serde::{de::DeserializeOwned, Serialize};
use serde_json::Value;

pub const EXT: &str = dtnext_state::EXT_PARTITION;

fn with_ext_path<T>(path: &[&str], visit: impl FnOnce(&[&str]) -> T) -> T {
    let mut keys = [EXT; 8];
    if path.len() < keys.len() {
        keys[1..=path.len()].copy_from_slice(path);
        visit(&keys[..=path.len()])
    } else {
        let mut keys = Vec::with_capacity(path.len() + 1);
        keys.push(EXT);
        keys.extend_from_slice(path);
        visit(&keys)
    }
}

/// 读 `dnExt` 下的路径（不存在返回 None）。
pub fn ext_get(state: &mut PlayerState, path: &[&str]) -> Option<Value> {
    with_ext_path(path, |keys| state.get(keys))
}

/// 写 `dnExt` 下的路径（中间缺失的键按空对象补齐）。
pub fn ext_set(
    state: &mut PlayerState,
    path: &[&str],
    value: Value,
) -> Result<bool, crate::RuleError> {
    Ok(with_ext_path(path, |keys| state.set_value(keys, value))?)
}

/// 缺失时返回 None，已有记录解码失败则上报存档错误。
pub fn ext_read<T: DeserializeOwned>(
    state: &mut PlayerState,
    path: &[&str],
) -> Result<Option<T>, crate::RuleError> {
    Ok(ext_get(state, path).map(serde_json::from_value).transpose()?)
}

pub fn ext_write(
    state: &mut PlayerState,
    path: &[&str],
    record: &impl Serialize,
) -> Result<bool, crate::RuleError> {
    ext_set(state, path, serde_json::to_value(record)?)
}

/// 删除 `dnExt` 下的路径。
pub fn ext_remove(state: &mut PlayerState, path: &[&str]) -> Result<bool, crate::RuleError> {
    Ok(with_ext_path(path, |keys| state.remove_value(keys))?)
}

pub fn ext_get_str(state: &mut PlayerState, path: &[&str]) -> Option<String> {
    with_ext_path(path, |keys| state.get_str(keys))
}

/// 读 `dnExt` 下的整数。
pub fn ext_get_i64(state: &mut PlayerState, path: &[&str]) -> Option<i64> {
    with_ext_path(path, |keys| state.get_i64(keys))
}

/// 写 `dnExt` 下的整数。
pub fn ext_set_i64(
    state: &mut PlayerState,
    path: &[&str],
    value: i64,
) -> Result<bool, crate::RuleError> {
    ext_set(state, path, serde_json::Value::from(value))
}

/// `dnExt` 下某个对象的键列表（缺省为空）。
pub fn ext_object_keys(state: &mut PlayerState, path: &[&str]) -> Vec<String> {
    match ext_get(state, path) {
        Some(Value::Object(map)) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

pub const ONBOARDING_PHASE: &[&str] = &["onboarding", "phase"];
pub const ONBOARDING_STARTED: i64 = 2;

pub const PENDING_BATTLE: &str = "pendingBattle";

/// 最近一次开战凭证（不随结算删除）：battleId → stageId 的反查来源。
pub const LAST_BATTLE: &str = "lastBattle";
