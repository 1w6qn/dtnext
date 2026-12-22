//! 原包 CrisisClientData / CrisisV2SharedData 不包含服务端商品目录。
//! 保留仓库协议入口，但没有原生商品时不得投影为空店或修改购买台账。

use dtnext_rules_core::prelude::*;
use super::{CrisisEmptyOutcome, CrisisTables};

fn missing_catalog() -> RuleError {
    RuleError::bad_request("当前原包不包含危机合约商店商品目录")
}

pub fn list(
    state: &mut PlayerState,
    _package: Option<&Package>,
    _tables: &CrisisTables,
    _now: i64,
    v2: bool,
) -> RuleResult<Value> {
    if !v2 {
        super::v1::check_entry(state)?;
    }
    Err(missing_catalog())
}

pub fn buy(
    state: &mut PlayerState,
    _package: Option<&Package>,
    _tables: &CrisisTables,
    _now: i64,
    v2: bool,
    _good_id: &str,
    _count: i64,
    _perm: Option<i64>,
) -> RuleResult<CrisisEmptyOutcome> {
    if !v2 {
        super::v1::check_entry(state)?;
    }
    Err(missing_catalog())
}

pub fn refresh_v2_progress(_state: &mut PlayerState, _tables: &CrisisTables, _now: i64) -> RuleResult {
    Err(missing_catalog())
}

pub fn buy_v2(
    _state: &mut PlayerState,
    _package: Option<&Package>,
    _tables: &CrisisTables,
    _now: i64,
    _good_id: &str,
    _count: i64,
    _perm: Option<i64>,
) -> RuleResult<Vec<Value>> {
    Err(missing_catalog())
}
