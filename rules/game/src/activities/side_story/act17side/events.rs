use super::*;

pub(super) fn choice_status(state: &mut PlayerState, node: &str) -> Vec<Value> {
    state
        .get(&[SAVE, "choices", node])
        .and_then(|value| value.as_array().cloned())
        .unwrap_or_default()
}

pub(super) fn choice_open(state: &mut PlayerState, option: Record<'_>) -> bool {
    let read = |state: &mut PlayerState, event| step(state, "events", event) == READ;
    match option.str("EventId") {
        Some("event2_2" | "event2_5") => read(state, "event2_3"),
        Some("event2_7") => read(state, "event2_4"),
        Some("event2_11") => read(state, "event2_9") && read(state, "event2_12"),
        _ => true,
    }
}

pub(super) fn select_choice(state: &mut PlayerState, group: &Group<'_>, node: &str, index: usize) -> RuleResult {
    let row = *group
        .choices
        .get(node).or_bad_request("愚人号抉择不存在")?;
    let options: Vec<_> = options(row).collect();
    let option = options.get(index).or_bad_request("愚人号抉择选项不存在")?;
    RuleError::reject_if(!choice_open(state, *option), "愚人号抉择选项尚未解锁")?;
    let mut selection = choice_status(state, node);
    selection.resize(options.len(), json!(AVAILABLE));
    if selection[index].as_i64() == Some(DONE) {
        return Ok(());
    }
    let already_selected = selection.iter().enumerate().any(|(i, value)| {
        value.as_i64() == Some(DONE) && options[i].bool("CanRepeat") != Some(true)
    });
    if row.bool("IsDisposable") == Some(true)
        && option.bool("CanRepeat") != Some(true)
        && already_selected
    {
        return Err(RuleError::bad_request("愚人号抉择已完成"));
    }
    selection[index] = json!(DONE);
    state.set_value(&[SAVE, "choices", node], Value::Array(selection))?;
    complete_node(state, node)
}

pub(super) fn read_event(
    state: &mut PlayerState,
    package: &Package,
    group: &Group<'_>,
    now: i64,
    place: Option<&str>,
    node: Option<&str>,
    event: &str,
) -> RuleResult {
    RuleError::reject_if(!group.events.contains_key(event), "愚人号事件不存在")?;
    if step(state, "events", event) >= READ {
        return Ok(());
    }
    if let Some(place) = place {
        let zone = place_zone(group, place)?;
        if !zone_ready(state, group, package, now, zone) || step(state, "places", place) != DONE {
            return Err(RuleError::bad_request("愚人号事件的地点尚未发现"));
        }
        if group.places[place].str("LockEventId") == Some(event) {
            return advance(state, "events", event, READ);
        }
    }
    for (&id, row) in &group.nodes {
        let home = some_or!(row.str("PlaceId"), continue);
        if place.is_some_and(|place| place != home) || node.is_some_and(|node| node != id) {
            continue;
        }
        let primary = group.event_nodes.get(id).and_then(|row| row.str("EventId")) == Some(event);
        let ending = [
            group.event_nodes.get(id),
            group.treasures.get(id),
            group.tech_nodes.get(id),
        ]
        .into_iter()
        .flatten()
        .any(|row| row.str("EndEventId") == Some(event));
        let selected = group.choices.get(id).is_some_and(|row| {
            let status = choice_status(state, id);
            options(*row).enumerate().any(|(index, option)| {
                option.str("EventId") == Some(event)
                    && status.get(index).and_then(Value::as_i64) == Some(DONE)
            })
        });
        if primary || selected || (ending && cleared_node(state, group, id)) {
            require_node(state, group, package, now, home, id)?;
            advance(state, "events", event, READ)?;
            if primary {
                complete_node(state, id)?;
            }
            return Ok(());
        }
    }
    Err(RuleError::bad_request("愚人号事件尚不可阅读"))
}

pub(super) fn open_treasure(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group: &Group<'_>,
    place: &str,
    node: &str,
    treasure: &str,
) -> RuleResult<Vec<Value>> {
    let row = *group.treasures.get(node).or_bad_request("愚人号宝箱与节点不匹配")?;
    let treasure = Treasure::from_row(group.id, row)
        .filter(|entry| entry.id == treasure).or_bad_request("愚人号宝箱与节点不匹配")?;
    RuleError::reject_if(group.nodes.get(node).and_then(|row| row.str("PlaceId")) != Some(place), "愚人号宝箱与地点不匹配")?;
    if treasure.opened(state) {
        return Ok(Vec::new());
    }
    RuleError::reject_if(!missions_ready(state, package, group, row), "愚人号宝箱任务尚未完成")?;
    if matches!(group.source, Source::Activity { end, .. } if now > end) {
        if step(state, "places", place) != DONE || step(state, "nodes", node) < AVAILABLE {
            return Err(RuleError::bad_request("愚人号宝箱尚未发现"));
        }
    } else {
        require_node(state, group, package, now, place, node)?;
    }
    let rewards = if matches!(group.source, Source::Activity { .. }) {
        let list = row.list("RewardList").or_internal("愚人号宝箱缺少奖励")?;
        let rewards = RewardBundle::from_list(package, list)?;
        dtnext_rules_core::reward::replicate_rewards(state, package, group.id, rewards)?
    } else {
        Vec::new()
    };
    let granted = grant_rewards_with_chars(state, package, now, &rewards)?;
    for item in &granted.items {
        crate::activities::missions::on_deepsea_coin_gain(state, package, now, group.id, &item.id, item.count)?;
    }
    advance(state, "treasures", treasure.id, READ)?;
    complete_node(state, node)?;
    Ok(granted.reward_items)
}
