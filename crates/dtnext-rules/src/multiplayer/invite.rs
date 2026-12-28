use dtnext_rules_core::prelude::*;
use dtnext_rules_core::ext::{ext_get_i64, ext_set_i64};

pub(super) fn accepts(args: &Value, error: &'static str) -> RuleResult<bool> {
    match args["operate"].as_i64() {
        Some(0) => Ok(false),
        Some(1) => Ok(true),
        _ => Err(RuleError::bad_request(error)),
    }
}

pub(super) struct Inbox<'a> {
    path: [&'a str; 3],
    pub entry: Value,
    rows: Vec<Value>,
}

impl<'a> Inbox<'a> {
    pub fn load(
        state: &mut PlayerState, id: &'a str, init: impl FnOnce(Option<Value>) -> Value,
        keep: impl FnMut(&Value) -> bool,
    ) -> Self {
        let path = ["invite", "ACTIVITY", id];
        let mut entry = init(state.get(&path));
        let mut rows = entry.get_mut("inviteList").and_then(Value::as_array_mut)
            .map(std::mem::take).unwrap_or_default();
        rows.retain(keep);
        Self { path, entry, rows }
    }

    pub fn receive(
        mut self, state: &mut PlayerState, from: &str, room: &str, now: i64, cooldown: i64,
        counter: &[&str], sent: &[&str], overflow: &'static str,
    ) -> RuleResult<i64> {
        if ext_get_i64(state, sent).is_some_and(|last| last.saturating_add(cooldown) > now) {
            return Ok(1);
        }
        let index = ext_get_i64(state, counter).unwrap_or(0).checked_add(1)
            .filter(|&index| index <= i64::from(i32::MAX)).or_internal(overflow)?;
        self.rows.retain(|row| row["uid"] != from);
        if self.rows.len() >= 50 {
            return Ok(2);
        }
        self.rows.push(json!({"uid":from, "idx":index, "ts":now, "msg":[room]}));
        ext_set_i64(state, counter, index)?;
        ext_set_i64(state, sent, now)?;
        self.save(state)?;
        Ok(0)
    }

    pub fn process(
        &mut self, from: &str, index: i64, accept: bool, valid_room: impl FnOnce(&Value) -> RuleResult<bool>,
    ) -> RuleResult<i64> {
        let Some(offset) = self.rows.iter().position(|row| row["uid"] == from && row["idx"] == index)
        else { return Ok(2) };
        let row = self.rows.remove(offset);
        Ok(if !accept || valid_room(&row["msg"][0])? { 0 } else { 2 })
    }

    pub fn save(mut self, state: &mut PlayerState) -> RuleResult {
        self.entry["newInvite"] = json!(!self.rows.is_empty());
        self.entry["inviteList"] = Value::Array(self.rows);
        state.set_value(&self.path, self.entry)?;
        Ok(())
    }
}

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
