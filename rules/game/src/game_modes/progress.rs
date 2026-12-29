use dtnext_rules_core::prelude::*;
use std::borrow::Borrow;

pub(super) fn array_mut(value: &mut Value) -> &mut Vec<Value> {
    if !value.is_array() {
        *value = json!([]);
    }
    value.as_array_mut().expect("array was initialized")
}

pub(super) fn append_once(target: &mut Value, value: impl Into<Value>) -> bool {
    let entries = array_mut(target);
    let value = value.into();
    if entries.contains(&value) {
        return false;
    }
    entries.push(value);
    true
}

// 这些玩法的存档允许把非对象的进度容器重置为空对象，客户端仍按整分区接收增量。
pub(super) fn write(state: &mut PlayerState, path: &[&str], value: impl Borrow<Value>) -> RuleResult<bool> {
    let root = &path[..1];
    for end in 2..path.len() {
        let Some(parent) = state.object_row(&path[..end]) else { break };
        if !parent.is_object() {
            state.set_value_with_delta_root(root, &path[1..end], json!({}))?;
            break;
        }
    }
    Ok(state.set_value_with_delta_root(root, &path[1..], value)?)
}

pub(super) fn seed(state: &mut PlayerState, path: &[&str], default: impl FnOnce() -> Value) -> RuleResult {
    if !state.contains(path) {
        write(state, path, default())?;
    }
    Ok(())
}
