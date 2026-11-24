use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub(super) fn current_theme(state: &mut PlayerState) -> Option<String> {
    state
        .get(&["rlv2", "current", "game", "theme"])
        .and_then(|value| value.as_str().map(str::to_string))
        .filter(|theme| !theme.is_empty())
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
