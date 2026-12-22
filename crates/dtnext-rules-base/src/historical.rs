use dtnext_data::Package;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HistoricalRules {
    dorm_lock_from: i64,
    share_visit_daily_limit: i64,
    #[serde(default, rename = "sources")]
    _sources: Vec<String>,
}

fn rules(package: &Package) -> std::sync::Arc<Option<HistoricalRules>> {
    package.cached_projection(|| {
        let bytes = package.rule_data("base-historical-rules")?;
        match dtnext_json::from_slice::<HistoricalRules>(bytes) {
            Ok(rules) if rules.dorm_lock_from > 0 && rules.share_visit_daily_limit >= 0 => Some(rules),
            _ => {
                tracing::warn!(content_hash = %package.content_hash, "invalid base historical rules configuration");
                None
            }
        }
    })
}

pub fn dorm_lock_active(package: &Package, now: i64) -> Option<bool> {
    rules(package).as_ref().as_ref().map(|rules| now >= rules.dorm_lock_from)
}

pub fn share_visit_daily_limit(package: &Package) -> Option<i64> {
    rules(package).as_ref().as_ref().map(|rules| rules.share_visit_daily_limit)
}
