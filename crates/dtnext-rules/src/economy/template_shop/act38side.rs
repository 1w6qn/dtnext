//! 狂欢夜集市使用既有目录。首开返场商品与其他获取渠道共享持有状态。

use dtnext_rules_core::character::char_object;
use dtnext_state::PlayerState;
use serde_json::{json, Map, Value};

use crate::act38side::{shop_currency, ORIGINAL, RERUN};

pub(crate) const ERATO_PROGRESS: &str = "char_erato_progress";
pub(crate) const ERATO_CERT_PROGRESS: &str = "OLD4";
pub(crate) const ERATO: &str = "char_4043_erato";
pub(crate) const PERFUMER_SKIN: &str = "char_181_flower@daily#1";
const ERATO_TOKEN: &str = "p_char_4043_erato";
const LAST_ORDER: i64 = 6;
const CRISIS_PROGRESS: &[&str] = &["crisisV2", "shop", "progressInfo"];
const CLASSIC_CRISIS_PROGRESS: &[&str] = &["crisis", "shop", "progressInfo"];
const CERT_PROGRESS: [&[&str]; 2] = [
    &["shop", "HS", "progressInfo"],
    &["shop", "CLASSIC", "progressInfo"],
];

pub(super) fn edition(shop_id: &str) -> Option<&'static str> {
    [ORIGINAL, RERUN]
        .into_iter()
        .find(|edition| shop_currency(edition).is_some_and(|(shop, _)| shop == shop_id))
}

fn owned_order(state: &mut PlayerState) -> i64 {
    let Some(inst) = state
        .get_i64(&["dexNav", "character", ERATO, "charInstId"])
        .filter(|&inst| inst > 0)
    else {
        return 1;
    };
    let potential = char_object(state, inst)
        .filter(|char| char.get("charId").and_then(Value::as_str) == Some(ERATO))
        .and_then(|char| char.get("potentialRank").and_then(Value::as_i64))
        .unwrap_or(0);
    let tokens = state.inventory_count(ERATO_TOKEN);
    2 + potential.saturating_add(tokens).clamp(0, LAST_ORDER - 1)
}

fn recorded_order(state: &mut PlayerState, path: &[&str], id: &str) -> i64 {
    let Some(progress) = state.get(path) else {
        return 1;
    };
    let Some(entry) = progress.get(id) else {
        return 1;
    };
    if entry.get("count").and_then(Value::as_i64).unwrap_or(0) > 0 {
        return LAST_ORDER + 1;
    }
    entry
        .get("order")
        .and_then(Value::as_i64)
        .unwrap_or(1)
        .clamp(1, LAST_ORDER + 1)
}

fn activity_shop() -> &'static str {
    shop_currency(ORIGINAL).expect("首开货币").0
}

pub(crate) fn erato_order(state: &mut PlayerState) -> i64 {
    let activity_path = ["tshop", activity_shop(), "progressInfo"];
    let mut order = owned_order(state)
        .max(recorded_order(state, &activity_path, ERATO_PROGRESS))
        .max(recorded_order(state, CRISIS_PROGRESS, ERATO_PROGRESS))
        .max(recorded_order(
            state,
            CLASSIC_CRISIS_PROGRESS,
            ERATO_PROGRESS,
        ));
    for path in CERT_PROGRESS {
        order = order.max(recorded_order(state, path, ERATO_CERT_PROGRESS));
    }
    order
}

fn project_order(
    state: &mut PlayerState,
    path: &[&str],
    id: &str,
    projection: &Value,
) -> Result<bool, crate::RuleError> {
    let mut progress = match state.get(path) {
        None => Map::new(),
        Some(Value::Object(progress)) => progress,
        _ => return Ok(false),
    };
    if progress.get(id) == Some(projection) {
        return Ok(false);
    }
    progress.insert(id.to_owned(), projection.clone());
    Ok(state.set_value(path, Value::Object(progress))?)
}

/// 将埃拉托的最高兑换档位投影到各商店的原生 progressInfo。
pub fn refresh_firework_exchange(state: &mut PlayerState) -> Result<bool, crate::RuleError> {
    let order = erato_order(state);
    if order == 1 {
        return Ok(false);
    }
    let projection = json!({
        "order": order.min(LAST_ORDER),
        "count": i64::from(order > LAST_ORDER),
    });
    let mut changed = false;
    for path in CERT_PROGRESS {
        changed |= project_order(state, path, ERATO_CERT_PROGRESS, &projection)?;
    }
    let shop = ["tshop", activity_shop()];
    if state.get(&shop).is_some_and(|shop| shop.is_object()) {
        changed |= project_order(
            state,
            &[shop[0], shop[1], "progressInfo"],
            ERATO_PROGRESS,
            &projection,
        )?;
    }
    if state
        .get(CRISIS_PROGRESS)
        .is_some_and(|progress| progress.get(ERATO_PROGRESS).is_some())
    {
        changed |= project_order(state, CRISIS_PROGRESS, ERATO_PROGRESS, &projection)?;
    }
    Ok(changed)
}
