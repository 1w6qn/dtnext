use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::Value;

use crate::{GachaTables, ShopListKind, ShopTables, is_managed_maxed_sandbox};

fn includes_store_goods(kind: ShopListKind) -> bool {
    matches!(kind, ShopListKind::Low | ShopListKind::High | ShopListKind::Classic
        | ShopListKind::Extra | ShopListKind::Lmtgs | ShopListKind::Epgs | ShopListKind::Rep)
}

/// A standalone collectible is not a material/permit, a choice voucher, a
/// bundle, or a progress offer. Do not remove or simulate earning any of those.
fn provided_item(state: &mut PlayerState, package: &Package, good: &Value) -> bool {
    if good.get("progressGoodId").and_then(Value::as_str).is_some_and(|id| !id.is_empty())
        || good.get("items").is_some()
    {
        return false;
    }
    let item = &good["item"];
    let Some(id) = item["id"].as_str().filter(|id| !id.is_empty()) else {
        return false;
    };
    if item["count"].as_i64() != Some(1) {
        return false;
    }
    match item["type"].as_str() {
        Some("CHAR") => crate::credit_shop::has_full_potential(state, package, id),
        Some("CHAR_SKIN") => super::skin_exists(Some(package), id)
            && crate::shop_buy::owns_skin(state, id),
        Some("PLAYER_AVATAR") => crate::user_profile::avatar_known(package, id)
            && state.contains(&["avatar", "avatar_icon", id]),
        _ => false,
    }
}

pub(super) fn project_owned_collectibles(
    kind: ShopListKind,
    package: Option<&Package>,
    state: &mut PlayerState,
    reply: &mut Value,
) {
    if !includes_store_goods(kind) && !matches!(kind, ShopListKind::Skin | ShopListKind::VoucherSkin) {
        return;
    }
    let Some(package) = package.filter(|_| is_managed_maxed_sandbox(state)) else {
        return;
    };
    let Some(rows) = reply.get_mut("goodList").and_then(Value::as_array_mut) else {
        return;
    };
    if matches!(kind, ShopListKind::Skin | ShopListKind::VoucherSkin) {
        rows.retain(|row| !row["skinId"].as_str().is_some_and(|id| {
            super::skin_exists(Some(package), id) && crate::shop_buy::owns_skin(state, id)
        }));
    } else {
        rows.retain(|row| !provided_item(state, package, row));
    }
}

pub(crate) fn provided_store_good(
    tables: &ShopTables,
    kind: ShopListKind,
    package: Option<&Package>,
    gacha: Option<&GachaTables>,
    state: &mut PlayerState,
    now: i64,
    good_id: &str,
) -> bool {
    if !includes_store_goods(kind) {
        return false;
    }
    let Some(package) = package.filter(|_| is_managed_maxed_sandbox(state)) else {
        return false;
    };
    let projected;
    let table = if kind == ShopListKind::Lmtgs {
        projected = crate::limited_shop::list_body(tables, gacha, now);
        &projected
    } else if kind == ShopListKind::Rep {
        projected = tables.rep_list_at(now);
        &projected
    } else {
        tables.table(kind)
    };
    table["goodList"].as_array().into_iter().flatten()
        .find(|row| row["goodId"].as_str() == Some(good_id))
        .is_some_and(|row| provided_item(state, package, row))
}
