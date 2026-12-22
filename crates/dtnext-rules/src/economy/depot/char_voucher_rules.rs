//! Audited duplicate-character policy not represented by CharVoucherItems.Id/DisplayType.
use std::collections::HashSet;

use dtnext_rules_core::prelude::*;
use serde::Deserialize;

const RULE_DATA: &str = "char-voucher-rules";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rules {
    duplicate_grants_token_only: HashSet<String>,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
}

pub(super) fn duplicate_grants_token_only(package: &Package, item_id: &str) -> RuleResult<bool> {
    let rules = package.cached_projection(|| {
        let bytes = package.rule_data(RULE_DATA).or_internal("当前内容包未提供凭证重复获取规则")?;
        dtnext_json::from_slice::<Rules>(bytes)
            .map_err(|err| RuleError::internal(format!("凭证重复获取规则无效：{err}")))
    });
    Ok(rules.as_ref().as_ref().map_err(Clone::clone)?.duplicate_grants_token_only.contains(item_id))
}
