use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::prelude::*;

use crate::ext::{ext_get, ext_remove};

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

/// 切换目录时释放无法结算的凭证。V1 的私有凭证还会随登录会话及战斗有效期失效。
fn discard_obsolete_pending(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
) -> RuleResult {
    if ext_get(state, V1_PENDING)
        .is_some_and(|pending| !v1::pending_current(state, tables, now, pending))
    {
        ext_remove(state, V1_PENDING)?;
    }
    if ext_get(state, V2_PENDING).is_some_and(|pending| !v2::pending_current(tables, now, &pending))
    {
        ext_remove(state, V2_PENDING)?;
    }
    Ok(())
}

fn abandoned(report: &Value) -> bool {
    ["giveUp", "interrupt"]
        .iter()
        .any(|flag| report[*flag].as_bool() == Some(true) || report[*flag].as_i64() == Some(1))
}

fn json_i64(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn json_str<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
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
