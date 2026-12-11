//! Audited duplicate-character policy not represented by CharVoucherItems.Id/DisplayType.
use std::collections::HashSet;

use dtnext_data::Package;
use serde::Deserialize;

const RULE_DATA: &str = "char-voucher-rules";
const BUNDLED: &[u8] = include_bytes!("../../../../../data/rule-data/char-voucher-rules.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rules {
    duplicate_grants_token_only: HashSet<String>,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
}

pub(super) fn duplicate_grants_token_only(package: &Package, item_id: &str) -> bool {
    package.cached_projection(|| {
        if let Some(bytes) = package.rule_data(RULE_DATA) {
            match dtnext_json::from_slice::<Rules>(bytes) {
                Ok(rules) => return rules,
                Err(error) => tracing::warn!(%error, "invalid character voucher rules configuration"),
            }
        }
        dtnext_json::from_slice::<Rules>(BUNDLED).expect("bundled character voucher rules")
    }).duplicate_grants_token_only.contains(item_id)
}
