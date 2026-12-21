use super::*;

fn stash_recruit_pool(detail: &Record<'_>, theme: &str, pool_id: &str) -> Vec<String> {
    let prefix = format!("{theme}_recruit_ticket_");
    let special_only = matches!(pool_id, "pool_recruit_band_23_2" | "pool_recruit_spband");
    let mut pool = detail.records("StashableTickets")
        .filter_map(|entry| entry.str("Key"))
        .filter(|id| id.starts_with(&prefix))
        .filter(|id| !special_only || id.ends_with("_sp"))
        .map(str::to_owned)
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
    let inventory = &current["inventory"];
    let Some(relics) = inventory.get("relic").and_then(Value::as_object) else {
        return Ok(false);
    };
    let mut entries: Vec<_> = relics.iter().collect();
    entries.sort_by(|left, right| left.0.cmp(right.0));
    let limit = crate::rlv2::training_effects::stash_limit(detail, theme, inventory, 0).max(0) as usize;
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
                let Some(stashed_id) = stashed_ticket_id(detail, &ticket_id)? else {
                    continue;
                };
                stash.push(json!(stashed_id));
                changed = true;
            }
        }
    }
    if changed {
        current["inventory"]["stashRecruit"] = Value::Array(stash);
    }
    Ok(changed)
}

fn stashed_ticket_id<'a>(detail: &Record<'a>, ticket_id: &str) -> Result<Option<&'a str>, RuleError> {
    let Some(entry) = detail.list("StashableTickets")
        .and_then(|rows| rows.find_by_str("Key", ticket_id))
    else {
        return Ok(None);
    };
    let id = entry.table("Value").and_then(|value| value.str("StashedTicketId"))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::internal(format!("缺少招募券 {ticket_id} 的暂存映射")))?;
    Ok(Some(id))
}

pub(in crate::rlv2) fn stashed_ticket_count(current: &Value) -> usize {
    current
        .pointer("/inventory/stashRecruit")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

pub fn stash_recruit_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    ticket_index: &str,
) -> Result<bool, RuleError> {
    change_ticket(state, |state, current| {
        let theme = ticket_theme(current)?;
        let detail = common::theme_detail(pkg, theme)?;
        let inventory = &current["inventory"];
        let Some(ticket) = inventory["recruit"].get(ticket_index) else {
            return Ok(false);
        };
        let status = ticket["state"].as_i64()
            .ok_or_else(|| RuleError::internal("招募券状态缺失或无效"))?;
        if status >= 2 || matches!(ticket["from"].as_str(), Some("initial" | "stash")) {
            return Ok(false);
        }
        let id = ticket["id"].as_str().ok_or_else(|| RuleError::internal("招募券编号缺失"))?;
        let Some(stashed_id) = stashed_ticket_id(&detail, id)? else {
            return Ok(false);
        };
        let limit = if matches!(theme, "rogue_5" | "rogue_6") {
            crate::rlv2::training_effects::stash_limit(&detail, theme, inventory, 0)
        } else {
            detail.table("GameConst").and_then(|row| row.i64("RecruitStashMaxNum")).unwrap_or(0)
        };
        if stashed_ticket_count(current) >= limit.max(0) as usize {
            return Ok(false);
        }
        let stash = &mut current["inventory"]["stashRecruit"];
        match stash {
            Value::Null => *stash = json!([stashed_id]),
            Value::Array(items) => items.push(json!(stashed_id)),
            _ => return Err(RuleError::internal("暂存招募券列表无效")),
        }
        retire_ticket(state, current, ticket_index)?;
        Ok(true)
    })
}

pub fn use_stashed_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    change_ticket(state, |state, current| {
        let theme = ticket_theme(current)?;
        let detail = common::theme_detail(pkg, theme)?;
        let needs_event = matches!(theme, "rogue_5" | "rogue_6");
        let mut player = current["player"].take();
        let pending = if needs_event {
            let Some(events) = player["pending"].as_array_mut() else {
                return Ok(false);
            };
            if events.first().is_none_or(|event| event["type"] != "USE_STASHED_TICKET") {
                return Ok(false);
            }
            if id.is_empty() {
                events.remove(0);
                let next = if events.is_empty() { "WAIT_MOVE" } else { "PENDING" };
                player["state"] = json!(next);
                state.set_value(&["rlv2", "current", "player"], player)?;
                return Ok(true);
            }
            let count = events[0]["content"]["useStashedTicket"]["count"].as_i64()
                .ok_or_else(|| RuleError::internal("暂存招募券使用次数缺失"))?;
            if count <= 0 {
                return Ok(false);
            }
            Some((events, count))
        } else {
            None
        };

        let original = current["inventory"]["recruit"][id]["id"].as_str().map(str::to_owned);
        let Some(stash) = current.pointer_mut("/inventory/stashRecruit").and_then(Value::as_array_mut) else {
            return Ok(false);
        };
        let position = |key: &str| stash.iter().position(|ticket| ticket.as_str() == Some(key));
        let (stored_id, index) = if let Some(index) = position(id) {
            (id, index)
        } else {
            let Some(original) = original else { return Ok(false) };
            let Some(mapped) = stashed_ticket_id(&detail, &original)? else { return Ok(false) };
            let Some(index) = position(mapped) else { return Ok(false) };
            (mapped, index)
        };
        stash.remove(index);
        if let Some((events, count)) = pending {
            if count == 1 || stash.is_empty() {
                events.remove(0);
            } else {
                events[0]["content"]["useStashedTicket"]["count"] = json!(count - 1);
            }
            // 旧存档可能从待办队列推导下一事件编号，先反映本次用券。
            state.set_value(&["rlv2", "current", "player"], &player)?;
        }
        current["player"] = player;
        let index = add_recruit_ticket_entry(current, stored_id, now, TicketSource::Stash)?;
        activation::activate_and_save(state, pkg, now, &index, current)
    })
}
