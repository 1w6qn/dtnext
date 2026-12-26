//! 通用存档设置回放；实际活动邀请由各组队服务处理。

use dtnext_rules_core::prelude::*;

pub fn switch_invite_accept(
    state: &mut PlayerState,
    invite_type: &str,
    invite_id: &str,
    operate: i64,
) -> RuleResult<bool> {
    if invite_type.is_empty() || invite_id.is_empty() {
        return Ok(false);
    }
    let close = operate == 0;
    let path = ["invite", invite_type];
    let changed = match state.object_row(&path) {
        Some(row) if !row.is_object() => state.set_value_with_delta_root(
            &["invite"], &[invite_type], json!({ (invite_id): { "closeAccept": close } }),
        )?,
        Some(row) if row.member(invite_id).is_some_and(|entry| !entry.is_object()) =>
            state.set_value_with_delta_root(&["invite"], &[invite_type, invite_id], json!({ "closeAccept": close }))?,
        _ => state.set_value_with_delta_root(&["invite"], &[invite_type, invite_id, "closeAccept"], json!(close))?,
    };
    Ok(changed)
}
