use std::collections::HashSet;

use crate::{persist, ShardWorker};
use dtnext_core::operations::squad::{EditError, EditResult, EditSquad};
use serde_json::{json, Map, Value};

fn form_settings(source: &Value) -> Value {
    json!({
        "skillIndex": source["defaultSkillIndex"].as_i64()
            .filter(|i| i32::try_from(*i).is_ok()).unwrap_or(0),
        "currentEquip": source["currentEquip"].as_str(),
    })
}

fn new_slot(id: i32, operator: &Value) -> Value {
    let mut slot = form_settings(operator);
    slot["charInstId"] = json!(id);
    let forms: Map<String, Value> = operator["tmpl"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, form)| !key.is_empty() && form.is_object())
        .map(|(key, form)| (key.clone(), form_settings(form)))
        .collect();
    if !forms.is_empty() {
        if let Some(active) = operator["currentTmpl"]
            .as_str()
            .filter(|key| forms.contains_key(*key))
        {
            slot["currentTmpl"] = json!(active);
            slot["skillIndex"] = forms[active]["skillIndex"].clone();
            slot["currentEquip"] = forms[active]["currentEquip"].clone();
        }
        slot["tmpl"] = Value::Object(forms);
    }
    slot
}

fn same_members(left: &[Option<i32>], right: &[Option<i32>]) -> bool {
    (0..left.len().max(right.len()))
        .all(|index| left.get(index).copied().flatten() == right.get(index).copied().flatten())
}

impl ShardWorker {
    pub(super) fn control_edit_squad(
        &mut self,
        uid: &str,
        now: i64,
        squad_id: i64,
        edit: EditSquad,
    ) -> EditResult {
        if crate::validate_control_token(uid, "uid").is_err()
            || squad_id < 0
            || edit.slots.len() > 12
        {
            return Err(EditError::Invalid);
        }
        if self.store.is_none() {
            return Err(EditError::Unavailable);
        }
        if !self.known_player(uid).map_err(|_| EditError::Unavailable)? {
            return Err(EditError::Missing);
        }
        let key = squad_id.to_string();
        let path = ["troop", "squads", key.as_str()];
        let player = &mut self
            .player_mut(uid)
            .map_err(|_| EditError::Unavailable)?
            .player;
        let previous = player.get(&path).ok_or(EditError::Missing)?;
        let previous_slots = previous["slots"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        if let Some(expected) = edit.expected_member_ids {
            if expected.len() > 12 || expected.iter().flatten().any(|id| *id <= 0) {
                return Err(EditError::Invalid);
            }
            let actual = previous_slots
                .iter()
                .map(|slot| {
                    slot["charInstId"]
                        .as_i64()
                        .and_then(|id| i32::try_from(id).ok())
                        .filter(|id| *id > 0)
                })
                .collect::<Vec<_>>();
            if !same_members(&actual, &expected) {
                return Err(EditError::Conflict);
            }
        }
        let mut seen = HashSet::new();
        let mut proposed = Vec::with_capacity(edit.slots.len());
        for (index, slot) in edit.slots.into_iter().enumerate() {
            let Some(slot) = slot else {
                proposed.push(Value::Null);
                continue;
            };
            let id = slot.char_inst_id;
            if id <= 0 || !seen.insert(id) {
                return Err(EditError::Invalid);
            }
            let inst = id.to_string();
            let operator = player
                .get(&["troop", "chars", inst.as_str()])
                .ok_or(EditError::Invalid)?;
            let matches = |value: &Value| value["charInstId"].as_i64() == Some(i64::from(id));
            proposed.push(
                previous_slots
                    .get(index)
                    .filter(|value| matches(value))
                    .or_else(|| previous_slots.iter().find(|value| matches(value)))
                    .cloned()
                    .unwrap_or_else(|| new_slot(id, &operator)),
            );
        }
        // Avoid writing a new WAL record or advancing the formation mission for retries with unchanged slots.
        let slots = Value::Array(proposed);
        if slots == previous["slots"] {
            return Ok(json!({ "squadId": squad_id, "slots": slots, "changed": false }));
        }
        let mut saved = Value::Null;
        self.commit_user_request_checked(
            uid,
            now,
            persist::OP_SQUAD_FORMATION,
            |staged, package| {
                dtnext_rules::squad_formation(&mut staged.player, package, squad_id, &slots)?;
                saved = staged
                    .player
                    .get(&["troop", "squads", key.as_str(), "slots"])
                    .unwrap_or(Value::Null);
                Self::tower_bytes(Vec::new())
            },
        )
        .map_err(|err| {
            if err.status == 400 {
                EditError::Invalid
            } else {
                EditError::Unavailable
            }
        })?;
        Ok(json!({ "squadId": squad_id, "slots": saved, "changed": true }))
    }
}
