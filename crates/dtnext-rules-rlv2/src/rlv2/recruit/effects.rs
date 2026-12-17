//! 按券保留一次性效果，招募结束后再结算。

use super::*;

const RECRUIT_EFFECT_STATE: &[&str] = &["rlv2", "run", "recruitEffects"];

pub(super) fn unavailable_once_relics(state: &mut PlayerState, ticket_index: &str) -> Vec<String> {
    let effects = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE).unwrap_or_else(|| json!({}));
    let mut slots = effects["onceSpent"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if let Some(reservations) = effects["onceReserved"].as_object() {
        for (reserved_ticket, reserved_slots) in reservations {
            if reserved_ticket == ticket_index {
                continue;
            }
            slots.extend(
                reserved_slots
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
    }
    slots.sort();
    slots.dedup();
    slots
}

pub(super) fn reserved_limited_direct_tickets(state: &mut PlayerState, ticket_index: &str) -> i64 {
    crate::ext::ext_get(state, RECRUIT_EFFECT_STATE)
        .and_then(|effects| {
            effects
                .get("limitedDirect")
                .and_then(Value::as_object)
                .map(|tickets| {
                    tickets
                        .iter()
                        .filter(|(ticket, options)| {
                            ticket.as_str() != ticket_index
                                && options
                                    .as_array()
                                    .is_some_and(|options| !options.is_empty())
                        })
                        .count() as i64
                })
        })
        .unwrap_or(0)
}

pub(super) fn save_ticket_recruit_effects(
    state: &mut PlayerState,
    ticket_index: &str,
    once_slots_by_option: &BTreeMap<String, Vec<String>>,
    limited_direct_options: &[String],
    replace_prefix: Option<&str>,
) -> Result<bool, RuleError> {
    if replace_prefix.is_none()
        && once_slots_by_option.is_empty()
        && limited_direct_options.is_empty()
    {
        return Ok(false);
    }
    let mut effects = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE).unwrap_or_else(|| {
        json!({
            "onceSpent": [],
            "onceReserved": {},
            "onceOptions": {},
            "limitedDirect": {},
        })
    });
    let before = effects.clone();
    let mut once_options = effects["onceOptions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut ticket_options = once_options
        .get(ticket_index)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(prefix) = replace_prefix {
        ticket_options.retain(|option, _| !option.starts_with(prefix));
    }
    for (option, slots) in once_slots_by_option {
        let mut option_slots = ticket_options
            .get(option)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for slot in slots {
            if !option_slots
                .iter()
                .any(|value| value.as_str() == Some(slot))
            {
                option_slots.push(json!(slot));
            }
        }
        ticket_options.insert(option.clone(), Value::Array(option_slots));
    }
    let mut reserved_slots = BTreeSet::new();
    for slots in ticket_options.values().filter_map(Value::as_array) {
        reserved_slots.extend(slots.iter().filter_map(Value::as_str).map(str::to_owned));
    }
    if ticket_options.is_empty() {
        once_options.remove(ticket_index);
    } else {
        once_options.insert(ticket_index.to_owned(), Value::Object(ticket_options));
    }
    effects["onceOptions"] = Value::Object(once_options);

    let mut reservations = effects["onceReserved"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if reserved_slots.is_empty() {
        reservations.remove(ticket_index);
    } else {
        reservations.insert(
            ticket_index.to_owned(),
            Value::Array(reserved_slots.into_iter().map(Value::String).collect()),
        );
    }
    effects["onceReserved"] = Value::Object(reservations);

    let mut limited_direct = effects["limitedDirect"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut options = limited_direct
        .get(ticket_index)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(prefix) = replace_prefix {
        options.retain(|value| {
            !value
                .as_str()
                .is_some_and(|option| option.starts_with(prefix))
        });
    }
    for option in limited_direct_options {
        if !options.iter().any(|value| value.as_str() == Some(option)) {
            options.push(json!(option));
        }
    }
    if options.is_empty() {
        limited_direct.remove(ticket_index);
    } else {
        limited_direct.insert(ticket_index.to_owned(), Value::Array(options));
    }
    effects["limitedDirect"] = Value::Object(limited_direct);
    if before == effects {
        return Ok(false);
    }
    crate::ext::ext_set(state, RECRUIT_EFFECT_STATE, effects)?;
    Ok(true)
}

pub(super) fn finish_ticket_recruit_effects(
    state: &mut PlayerState,
    ticket_index: &str,
    option_id: Option<&str>,
    recruited: bool,
) -> Result<(), RuleError> {
    let Some(mut effects) = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE) else {
        return Ok(());
    };
    let once_slots = option_id
        .and_then(|option| {
            effects["onceOptions"]
                .get(ticket_index)
                .and_then(|options| options.get(option))
        })
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut once_spent = effects["onceSpent"].as_array().cloned().unwrap_or_default();
    if recruited {
        for slot in once_slots {
            if !once_spent.iter().any(|value| value == &slot) {
                once_spent.push(slot);
            }
        }
        effects["onceSpent"] = Value::Array(once_spent);
    }
    if let Some(reservations) = effects["onceReserved"].as_object_mut() {
        reservations.remove(ticket_index);
    }
    if let Some(options) = effects["onceOptions"].as_object_mut() {
        options.remove(ticket_index);
    }
    let limited_direct = effects["limitedDirect"]
        .get(ticket_index)
        .and_then(Value::as_array)
        .is_some_and(|options| {
            recruited
                && option_id.is_some_and(|option_id| {
                    options
                        .iter()
                        .any(|value| value.as_str() == Some(option_id))
                })
        });
    if let Some(options) = effects["limitedDirect"].as_object_mut() {
        options.remove(ticket_index);
    }
    crate::ext::ext_set(state, RECRUIT_EFFECT_STATE, effects)?;
    if limited_direct {
        let used = crate::ext::ext_get_i64(state, crate::rlv2::blackstream_bands::DIRECT_RECRUITS_USED)
            .unwrap_or(0);
        crate::ext::ext_set_i64(
            state,
            crate::rlv2::blackstream_bands::DIRECT_RECRUITS_USED,
            used.saturating_add(1),
        )?;
    }
    Ok(())
}
