//! Historical rules absent from current client tables. Loaded once per resource package.
use std::sync::OnceLock;

use dtnext_data::Package;
use serde::Deserialize;

const BUNDLED: &[u8] = include_bytes!("../../../../data/rule-data/base-historical-rules.json");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HistoricalRules {
    dorm_lock_from: i64,
    share_visit_daily_limit: i64,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
}

fn bundled() -> &'static HistoricalRules {
    static BASELINE: OnceLock<HistoricalRules> = OnceLock::new();
    BASELINE.get_or_init(|| dtnext_json::from_slice(BUNDLED).expect("bundled historical base rules"))
}

fn rules(package: Option<&Package>) -> (i64, i64) {
    let read = |rules: &HistoricalRules| (rules.dorm_lock_from, rules.share_visit_daily_limit);
    let Some(package) = package else { return read(bundled()) };
    let validated = package.cached_projection(|| {
        package.rule_data("base-historical-rules").and_then(|bytes| {
            match dtnext_json::from_slice::<HistoricalRules>(bytes) {
                Ok(rules) if rules.dorm_lock_from > 0 && rules.share_visit_daily_limit >= 0 => Some(rules),
                _ => {
                    tracing::warn!("invalid base historical rules configuration");
                    None
                }
            }
        })
    });
    validated.as_ref().as_ref().map_or_else(|| read(bundled()), read)
}

pub(super) fn dorm_lock_active(package: Option<&Package>, now: i64) -> bool {
    now >= rules(package).0
}

pub(super) fn share_visit_daily_limit(package: &Package) -> i64 {
    rules(Some(package)).1
}
