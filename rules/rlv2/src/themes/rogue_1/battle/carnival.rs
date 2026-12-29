use super::*;

const CARNIVAL_RECEIPT: &[&str] = &["rlv2", "run", "castleCarnival"];

pub(crate) fn start_carnival(
    state: &mut PlayerState, current: &Value, zone: i64, node: &str, kind: i64,
) -> RuleResult {
    if kind == 128 && drama_id(current) == 26 {
        crate::ext::ext_set(state, CARNIVAL_RECEIPT, json!({
            "zone": zone.to_string(), "node": node, "gold": 0, "hp": 0, "hope": 0, "claimed": false,
        })).map(|_| ())
    } else {
        crate::ext::ext_remove(state, CARNIVAL_RECEIPT).map(|_| ())
    }
}

fn carnival_receipt(state: &mut PlayerState, current: &Value) -> Option<Value> {
    let cursor = crate::choice::cursor_node(current)?;
    let receipt = crate::ext::ext_get(state, CARNIVAL_RECEIPT)?;
    (receipt.field_str("zone") == Some(cursor.zone_key.as_str())
        && receipt.field_str("node") == Some(cursor.index.as_str())).then_some(receipt)
}

pub(crate) fn carnival_active(state: &mut PlayerState, current: &Value) -> bool {
    carnival_receipt(state, current).is_some_and(|row| row.field_bool("claimed") != Some(true))
}

pub(crate) fn carnival_record_payment(
    state: &mut PlayerState, current: &Value, before: &Value, after: &Value,
) -> RuleResult {
    let Some(mut receipt) = carnival_receipt(state, current)
        .filter(|row| row.field_bool("claimed") != Some(true)) else { return Ok(()); };
    for (key, path) in [("gold", "/gold"), ("hp", "/hp/current")] {
        let (Some(a), Some(b)) = (
            before.pointer(path).and_then(Value::as_i64), after.pointer(path).and_then(Value::as_i64),
        ) else { continue; };
        let paid = a.saturating_sub(b);
        if paid > 0 {
            common::increment(&mut receipt[key], paid);
        }
    }
    // Hope can be charged either against cost or against the maximum.
    let available = |property: &Value| -> Option<i64> {
        let hope = property.get("population")?;
        Some(hope.field_i64("max")?.saturating_sub(hope.field_i64("cost")?).max(0))
    };
    if let (Some(a), Some(b)) = (available(before), available(after)) {
        common::increment(&mut receipt["hope"], a.saturating_sub(b).max(0));
    }
    crate::ext::ext_set(state, CARNIVAL_RECEIPT, receipt).map(|_| ())
}

/// Returns whether the selected native row is a refund command, not a grant
/// of the invisible feature item. Legacy pending scenes have no recoverable
/// receipt for prior choices and may leave without inventing a balance.
pub(crate) fn carnival_redeem(
    state: &mut PlayerState, pkg: &Package, detail: &Record<'_>, current: &Value, player: &mut Value,
    choice: &str,
) -> RuleResult<bool> {
    let Some(row) = detail.dict_record("Choices", choice) else { return Ok(false); };
    let is_refund = row.table("DisplayData").and_then(|data| data.nonempty_str("ItemId"))
        .and_then(|id| relic_buffs(pkg, THEME, id))
        .is_some_and(|buffs| buffs.iter().any(|buff| buff.key == "immediate_reward_node_cost"));
    if !is_refund { return Ok(false); }
    let Some(mut receipt) = carnival_receipt(state, current)
        .filter(|row| row.field_bool("claimed") != Some(true)) else { return Ok(true); };
    match row.nonempty_str("Description") {
        Some("获得消耗的所有源石锭") => {
            add_property_i64(player, "gold", receipt["gold"].i64_or_zero());
        }
        Some("获得消耗的所有目标生命") => {
            add_hp(player, "current", receipt["hp"].i64_or_zero());
            clamp_hp_current(player);
        }
        Some("获得消耗的所有希望及等量上限") => {
            // Available hope is max - cost. Increasing max restores the same
            // amount of available hope; also lowering cost would refund twice.
            if let Some(max) = player.pointer_mut("/property/population/max") {
                common::increment(max, receipt["hope"].i64_or_zero());
            }
        }
        _ => return Err(RuleError::internal("原包幕间余兴返还的资源类型不明确")),
    }
    receipt["claimed"] = json!(true);
    crate::ext::ext_set(state, CARNIVAL_RECEIPT, receipt)?;
    Ok(true)
}
