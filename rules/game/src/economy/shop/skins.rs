use super::*;

/// 普通时装按本期货架编号；凭证时装使用原槽位。
pub(super) fn skin_goods(
    rows: &[Value],
    package: Option<&Package>,
    voucher_only: bool,
    now: i64,
) -> Vec<Value> {
    rows.iter()
        .filter(|good| good_window_open(good, now))
        .filter(|good| !voucher_only || good.field_bool("isRedeem") == Some(true))
        .filter(|good| {
            good.field_str("skinId")
                .is_some_and(|id| skin_exists(package, id))
        })
        .cloned()
        .enumerate()
        .map(|(index, mut good)| {
            if !voucher_only {
                good["slotId"] = json!(index + 1);
            }
            if let Some(fields) = good.as_object_mut() {
                fields.remove("firstSaleAvatar");
            }
            good
        })
        .collect()
}

// QCObject 没有已拥有标记，已持有的时装须在货架投影时排除。
pub(super) fn voucher_skin_offer_visible(
    good: &Value,
    package: Option<&Package>,
    state: &mut PlayerState,
) -> bool {
    let item = &good["item"];
    item["type"] != "CHAR_SKIN"
        || item["id"]
            .as_str()
            .is_some_and(|id| voucher_skin_can_acquire(package, state, id))
}

pub(crate) fn voucher_skin_can_acquire(
    package: Option<&Package>,
    state: &mut PlayerState,
    id: &str,
) -> bool {
    !id.is_empty() && skin_exists(package, id) && !state.owns_skin(id)
}

pub(crate) fn skin_exists(package: Option<&Package>, skin_id: &str) -> bool {
    match package {
        Some(package) => package
            .record(SKIN_TABLE, SKIN_CONTAINER, skin_id)
            .is_some(),
        None => true,
    }
}
