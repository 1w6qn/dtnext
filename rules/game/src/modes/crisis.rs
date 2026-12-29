use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::prelude::*;

use crate::ext::{ext_get, ext_remove};
use super::{json_i64, json_str};

pub mod shop;
mod tables;
mod v1;
mod v2;

pub use tables::CrisisTables;
pub use v1::*;
pub use v2::*;

const ONE_DAY_SECONDS: i64 = 86_400;
const V1_PENDING: &[&str] = &["crisis", "v1Pending"];
const V2_PENDING: &[&str] = &["crisis", "v2Pending"];

fn unlocked(state: &mut PlayerState) -> bool {
    stage_cleared(state, "main_02-10")
}

#[derive(Default)]
struct PendingBattles {
    v1: bool,
    v2_login: Option<i64>,
}

// V1 凭证随登录会话失效。V2 允许重新登录后开新战，但原凭证仍能结算。
fn retain_current_battles(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
) -> RuleResult<PendingBattles> {
    let mut active = PendingBattles::default();
    if let Some(pending) = ext_get(state, V1_PENDING) {
        active.v1 = v1::pending_current(state, tables, now, pending);
        if !active.v1 {
            ext_remove(state, V1_PENDING)?;
        }
    }
    if let Some(pending) = ext_get(state, V2_PENDING) {
        active.v2_login = v2::pending_login(tables, now, pending);
        if active.v2_login.is_none() {
            ext_remove(state, V2_PENDING)?;
        }
    }
    Ok(active)
}

fn abandoned(report: &Value) -> bool {
    ["giveUp", "interrupt"]
        .iter()
        .any(|flag| report[*flag].as_bool() == Some(true) || report[*flag].as_i64() == Some(1))
}

fn child<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|child| child.is_object())
}

fn ensure_obj_child<'a>(parent: &'a mut Value, key: &str) -> &'a mut Value {
    if !parent.is_object() {
        *parent = json!({});
    }
    let child = &mut parent[key];
    if !child.is_object() {
        *child = json!({});
    }
    child
}

fn empty_shop() -> Value {
    json!({ "coin": 0, "info": [], "progressInfo": {} })
}
