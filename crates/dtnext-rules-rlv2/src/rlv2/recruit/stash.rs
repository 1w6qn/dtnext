//! 暂存招募券、跨层返还与重新启用。

use super::*;

fn stash_recruit_pool(detail: &Record<'_>, theme: &str, pool_id: &str) -> Vec<String> {
    let Some(tickets) = detail.list("StashableTickets") else {
        return Vec::new();
    };
    let special_only = matches!(pool_id, "pool_recruit_band_23_2" | "pool_recruit_spband");
    let mut pool = (0..tickets.len())
        .filter_map(|index| tickets.table(index)?.str("Key").map(str::to_owned))
        .filter(|id| id.starts_with(&format!("{theme}_recruit_ticket_")))
        .filter(|id| !special_only || id.ends_with("_sp"))
        .collect::<Vec<_>>();
    pool.sort();
    pool
}

pub(in crate::rlv2) fn reward_stashed_recruit_on_floor(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    zone: i64,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(theme) = current.pointer("/game/theme").and_then(Value::as_str) else {
        return Ok(false);
    };
    if theme != "rogue_5" {
        return Ok(false);
    }
    let mut inventory = current
        .get("inventory")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let Some(relics) = inventory.get("relic").and_then(Value::as_object) else {
        return Ok(false);
    };
    let mut entries: Vec<_> = relics.iter().collect();
    entries.sort_by(|left, right| left.0.cmp(right.0));
    let limit = crate::rlv2::training_effects::stash_limit(detail, theme, &inventory, 0).max(0) as usize;
    let mut stash = inventory
        .get("stashRecruit")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if stash.len() >= limit {
        return Ok(false);
    }
    let pool_config = active_pool_config(state, theme)?;
    let mut changed = false;
    for (slot, relic) in entries {
        if relic["used"].as_bool() == Some(true) {
            continue;
        }
        let Some(id) = relic["id"].as_str() else {
            continue;
        };
        let Some(buffs) = relic_buffs(pkg, theme, id) else {
            continue;
        };
        for (buff_index, buff) in buffs.iter().enumerate() {
            if buff.key != "zone_into_reward_stash_recruit" {
                continue;
            }
            let Some(pool_id) = buff.text("id") else {
                continue;
            };
            let pool = stash_recruit_pool(detail, theme, &pool_id);
            let count = buff
                .num("count")
                .map(|count| {
                    if count.is_finite() {
                        (count.max(0.0) as usize).min(15)
                    } else {
                        0
                    }
                })
                .unwrap_or(1);
            if count == 0 {
                continue;
            }
            for draw in 0..count {
                if stash.len() >= limit {
                    break;
                }
                let Some(ticket_id) = pick_pool_n(
                    seed(
                        now,
                        theme,
                        &format!("floor-stash|{zone}|{slot}|{buff_index}|{draw}"),
                    ),
                    &pool,
                    1,
                    pool_config.as_ref(),
                    PoolKind::RecruitTicket,
                )
                .into_iter()
                .next() else {
                    break;
                };
                let Some(stashed_id) = stashed_ticket_id(detail, &ticket_id) else {
                    continue;
                };
                stash.push(json!(stashed_id));
                changed = true;
            }
        }
    }
    if changed {
        inventory["stashRecruit"] = Value::Array(stash);
        current["inventory"] = inventory;
    }
    Ok(changed)
}

fn stashed_ticket_id(detail: &Record<'_>, ticket_id: &str) -> Option<String> {
    if let Some(tickets) = detail.list("StashableTickets") {
    for index in 0..tickets.len() {
            let Some(entry) = tickets.table(index) else {
                continue;
            };
        if entry.str("Key") != Some(ticket_id) {
            continue;
        }
        let value = entry.table("Value")?;
            if let Some(id) = value
            .str("StashedTicketId")
            .or_else(|| value.str("stashedTicketId"))
            {
                return Some(id.to_string());
    }
        }
    }
    let fallback = format!("{ticket_id}_candle");
    recruit_ticket_info(detail, &fallback).map(|_| fallback)
}

pub(in crate::rlv2) fn stashed_ticket_count(current: &Value) -> usize {
    current
        .pointer("/inventory/stashRecruit")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// 将未使用的非初始招募券收纳到后续对局可用的存票区。
pub fn stash_recruit_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    ticket_index: &str,
) -> Result<bool, RuleError> {
    let mut candidate = state.fork();
    let changed = stash_recruit_ticket_inner(&mut candidate, pkg, ticket_index)?;
    if changed {
        *state = candidate;
    }
    Ok(changed)
}

fn stash_recruit_ticket_inner(
    state: &mut PlayerState,
    pkg: &Package,
    ticket_index: &str,
) -> Result<bool, RuleError> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(mut ticket) = recruit.get(ticket_index).cloned() else {
        return Ok(false);
    };
    let state_value = ticket.get("state").and_then(Value::as_i64).unwrap_or(0);
    if state_value >= 2 || ticket.get("from").and_then(Value::as_str) == Some("initial") {
        return Ok(false);
    }
    let ticket_id = ticket.get("id").and_then(Value::as_str).unwrap_or_default();
    let Some(stashed_id) = stashed_ticket_id(&detail, ticket_id) else {
        return Ok(false);
    };
    if ticket["from"].as_str() == Some("stash") {
        return Ok(false);
    }
    let limit = if matches!(theme.as_str(), "rogue_5" | "rogue_6") {
        crate::rlv2::training_effects::stash_limit(&detail, &theme, &inventory, 0)
    } else {
        detail
            .table("GameConst")
            .and_then(|row| row.i64("RecruitStashMaxNum"))
            .unwrap_or(0)
    }
    .max(0) as usize;
    let mut stash = inventory
        .get("stashRecruit")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if limit == 0 || stash.len() >= limit {
        return Ok(false);
    }
    stash.push(json!(stashed_id));
    inventory["stashRecruit"] = Value::Array(stash);
    ticket["state"] = json!(3);
    ticket["list"] = json!([]);
    recruit.insert(ticket_index.to_string(), ticket);
    finish_ticket_recruit_effects(state, ticket_index, None, false)?;
    inventory["recruit"] = Value::Object(recruit);
    current["inventory"] = inventory;
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    remove_recruit_pending(&mut player, ticket_index);
    current["player"] = player;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    state.set_value(&["rlv2", "current", "player"], current["player"].clone())?;
    Ok(true)
}

/// 取出一张存票并立即激活；候选使用业务时间确定性生成。
pub fn use_stashed_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let mut candidate = state.fork();
    let changed = use_stashed_ticket_inner(&mut candidate, pkg, now, id)?;
    if changed {
        *state = candidate;
    }
    Ok(changed)
}

fn use_stashed_ticket_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let theme = common::require_theme(state)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let pending_use = if matches!(theme.as_str(), "rogue_5" | "rogue_6") {
        let Some(events) = current
            .pointer_mut("/player/pending")
            .and_then(Value::as_array_mut)
        else {
            return Ok(false);
        };
        if events.first().and_then(|event| event["type"].as_str()) != Some("USE_STASHED_TICKET") {
            return Ok(false);
        }
        if id.is_empty() {
            events.remove(0);
            let has_pending = !events.is_empty();
            current["player"]["state"] = json!(if has_pending { "PENDING" } else { "WAIT_MOVE" });
            state.set_value(&["rlv2", "current", "player"], current["player"].take())?;
            return Ok(true);
        }
        let count = events[0]["content"]["useStashedTicket"]["count"]
            .as_i64()
            .unwrap_or(0);
        if count <= 0 {
            return Ok(false);
        }
        Some(count)
    } else {
        None
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let stash = inventory
        .get("stashRecruit")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (stored_id, position) =
        if let Some(position) = stash.iter().position(|ticket| ticket.as_str() == Some(id)) {
        (id.to_string(), position)
    } else {
        let Some(ticket) = inventory
            .get("recruit")
            .and_then(|value| value.get(id))
            .and_then(Value::as_object)
        else {
            return Ok(false);
        };
        let ticket_id = ticket.get("id").and_then(Value::as_str).unwrap_or_default();
        let Some(mapped_id) = stashed_ticket_id(&detail, ticket_id) else {
            return Ok(false);
        };
            let Some(position) = stash
                .iter()
                .position(|ticket| ticket.as_str() == Some(&mapped_id))
        else {
            return Ok(false);
        };
        (mapped_id, position)
    };
    let Some(info) = recruit_ticket_info(&detail, &stored_id) else {
        return Ok(false);
    };
    let can_activate = info
        .list("ProfessionList")
        .is_some_and(|list| !list.is_empty() && profession_mask(&list) != 0)
        && info.list("RarityList").is_some();
    if !can_activate {
        return Ok(false);
    }
    let mut remaining = stash;
    remaining.remove(position);
    if let Some(count) = pending_use {
        let events = current["player"]["pending"]
            .as_array_mut()
            .expect("用券事件已校验");
        if count <= 1 || remaining.is_empty() {
            events.remove(0);
        } else {
            events[0]["content"]["useStashedTicket"]["count"] = json!(count - 1);
        }
        state.set_value(&["rlv2", "current", "player"], current["player"].clone())?;
    }
    inventory["stashRecruit"] = Value::Array(remaining);
    current["inventory"] = inventory;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;

    let ticket_index = add_recruit_ticket_entry(&mut current, &stored_id, now);
    if let Some(ticket) = current
        .get_mut("inventory")
        .and_then(|value| value.get_mut("recruit"))
        .and_then(|value| value.get_mut(&ticket_index))
    {
        ticket["from"] = json!("stash");
        ticket["needAssist"] = json!(theme != "rogue_5");
    }
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    active_recruit_ticket(state, pkg, now, &ticket_index)
}
