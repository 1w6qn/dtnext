//! Audited corrections for missing server-side pool details, keyed by content package.
use std::collections::{HashMap, HashSet};

use dtnext_data::Package;
use serde::Deserialize;

const RULE_DATA: &str = "audit-pool-rules";
const BUNDLED: &[u8] = include_bytes!("../../../../data/rule-data/audit-pool-rules.json");

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rules {
    packages: HashMap<String, PackageRules>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct PackageRules {
    #[serde(default)]
    pub single: HashMap<String, SingleInput>,
    #[serde(default)]
    pub classic_shared: HashSet<String>,
    #[serde(default)]
    pub classic_target: HashSet<String>,
    #[serde(default)]
    pub capture_double: bool,
    #[serde(default, rename = "classicSharedSource")]
    _classic_shared_source: Option<String>,
    #[serde(default, rename = "classicTargetSource")]
    _classic_target_source: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SingleInput {
    pub target: String,
    pub threshold: i64,
    #[serde(default)]
    pub featured_six_percent: Option<f64>,
    #[serde(default)]
    pub featured_five: Option<FeaturedGroup>,
    #[serde(default, rename = "source")]
    _source: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct FeaturedGroup {
    pub names: Vec<String>,
    pub group_percent: f64,
}

pub(super) struct SingleRule {
    pub target: String,
    pub threshold: i64,
    pub target_name: String,
}

pub(super) fn load(package: &Package) -> PackageRules {
    let bytes = package.rule_data(RULE_DATA).unwrap_or(BUNDLED);
    match dtnext_json::from_slice::<Rules>(bytes) {
        Ok(mut rules) => rules.packages.remove(&package.content_hash).unwrap_or_default(),
        Err(error) => {
            tracing::warn!(%error, "invalid audited gacha pool configuration");
            PackageRules::default()
        }
    }
}
