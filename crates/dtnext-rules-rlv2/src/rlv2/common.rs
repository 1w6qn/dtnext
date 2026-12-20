use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub(super) fn current_theme(state: &mut PlayerState) -> Option<String> {
    state
        .get_str(&["rlv2", "current", "game", "theme"])
        .filter(|theme| !theme.is_empty())
}

pub(super) fn topic_open(state: &mut PlayerState, pkg: &Package, theme: &str, now: i64) -> bool {
    let stage = pkg
        .root_record(super::RLV2_TABLE, "clz_Torappu_RoguelikeTopicTable")
        .and_then(|root| root.table("Constant")?.str("RogueSystemUnlockStage"));
    stage.is_some_and(|stage| dtnext_rules_core::activity::stage_cleared(state, stage)) && pkg
        .record(super::RLV2_TABLE, "Topics", theme)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| now >= start)
}

pub(super) fn enrollment_open(detail: &Record<'_>, enroll: Option<&str>, now: i64) -> bool {
    enroll.filter(|id| !id.is_empty()).is_none_or(|id| {
        detail.dict_record("Enrolls", id)
            .and_then(|row| row.i64("EnrollTime"))
            .is_some_and(|start| now >= start)
    })
}

pub(super) fn challenge_completed(outer: &Value, id: &str) -> bool {
    outer["challenge"]["grade"][id].as_i64() == Some(2)
        || outer["challenge"]["reward"][id].as_i64() == Some(1)
}

fn no_run() -> RuleError {
    RuleError::bad_request("当前没有进行中的集成战略对局")
}

pub(super) fn require_theme(state: &mut PlayerState) -> Result<String, RuleError> {
    current_theme(state).ok_or_else(no_run)
}

pub(super) fn theme_detail<'a>(pkg: &'a Package, theme: &str) -> Result<Record<'a>, RuleError> {
    pkg.record(super::RLV2_TABLE, super::RLV2_DETAILS, theme)
        .ok_or_else(|| RuleError::bad_request(format!("未知集成战略主题：{theme}")))
}

pub(super) fn require_current(state: &mut PlayerState) -> Result<Value, RuleError> {
    state.get(&["rlv2", "current"]).ok_or_else(no_run)
}

pub(super) fn require_player(state: &mut PlayerState) -> Result<Value, RuleError> {
    state.get(&["rlv2", "current", "player"]).ok_or_else(no_run)
}

pub(super) fn player_from_current(current: &Value) -> Result<Value, RuleError> {
    current.get("player").cloned().ok_or_else(no_run)
}

// 无对局的存档仍可含默认 player。仅在入口要求非空闲时校验，保留各阶段自己的状态错误。
pub(super) fn ensure_active(player: &Value) -> Result<(), RuleError> {
    match player.get("state").and_then(Value::as_str) {
        None | Some("") | Some("NONE") => Err(no_run()),
        Some(_) => Ok(()),
    }
}

pub(super) fn pending_slice(player: &Value) -> &[Value] {
    player.get("pending").and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

pub(super) fn pending_events(player: &Value) -> Vec<Value> {
    pending_slice(player).to_vec()
}

pub(super) fn pending_event(event_type: &str, step: i64, content: Value) -> Value {
    json!({
        "index": format!("e_{}", step - 1),
        "type": event_type,
        "content": content,
    })
}

pub(super) fn next_event_index(state: &mut PlayerState) -> Result<i64, RuleError> {
    let current = match crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]) {
        Some(value) => value,
        None => event_seq_from_pending(state).unwrap_or(0),
    };
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], current + 1)?;
    Ok(current)
}

fn event_seq_from_pending(state: &mut PlayerState) -> Option<i64> {
    let pending = state.get(&["rlv2", "current", "player", "pending"])?;
    let max = pending
        .as_array()?
        .iter()
        .filter_map(|event| event.get("index").and_then(Value::as_str))
        .filter_map(|index| index.strip_prefix("e_"))
        .filter_map(|digits| digits.parse::<i64>().ok())
        .max()?;
    Some(max + 1)
}

pub(super) fn set_event_seq(state: &mut PlayerState, value: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], value)?;
    Ok(())
}

pub(super) fn seed(now: i64, theme: &str, key: &str) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for bytes in [
        now.to_le_bytes().as_slice(),
        theme.as_bytes(),
        key.as_bytes(),
    ] {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    hash
}

pub(crate) fn mode_id(mode: &str) -> i64 {
    match mode {
        "EASY" => 1,
        "NORMAL" => 2,
        "HARD" => 3,
        "MONTH_TEAM" => 5,
        "CHALLENGE" => 6,
        _ => 2,
    }
}

pub(crate) fn default_ending(theme: &str) -> String {
    let num = theme.strip_prefix("rogue_").unwrap_or("1");
    let num: i64 = num.parse().unwrap_or(1);
    if num <= 1 {
        "ro_ending_1".to_string()
    } else {
        format!("ro{num}_ending_1")
    }
}

pub(crate) fn run_counter_add(state: &mut PlayerState, path: &[&str], delta: i64) {
    let mut full: Vec<&str> = vec!["rlv2", "run"];
    full.extend_from_slice(path);
    let current = crate::ext::ext_get_i64(state, &full).unwrap_or(0);
    let _ = crate::ext::ext_set_i64(state, &full, current.saturating_add(delta));
}
