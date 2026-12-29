use dtnext_rules_core::prelude::*;
use dtnext_rules_core::{ext, random, reward::GrantOutcome};

// 公开模块保留 rlv2 命名空间，子模块与入口同目录。
#[path = "rlv2.rs"]
pub mod rlv2;

pub struct Context<'a> {
    pub package: &'a Package,
    pub services: &'a Services,
}

impl std::ops::Deref for Context<'_> {
    type Target = Package;

    fn deref(&self) -> &Package {
        self.package
    }
}

pub struct Settlement<'a> {
    pub theme: &'a str,
    pub mode: &'a str,
    pub score: i64,
    pub record: &'a Value,
}

pub struct Services {
    pub grant: fn(&mut PlayerState, &Package, i64, &[RewardBundle]) -> RuleResult<GrantOutcome>,
    pub spend_diamonds: fn(&mut PlayerState, &Package, i64, i64) -> RuleResult,
    pub collection_editions: fn(&mut PlayerState, &Package, i64) -> Vec<String>,
    pub advance_collection: fn(
        &mut PlayerState, &Package, i64, &str, &str, i64, &dyn Fn(&[String]) -> bool,
    ) -> RuleResult<usize>,
    pub weather_clear: fn(&mut PlayerState, &Package, i64, &str) -> RuleResult,
    pub medals: fn(&mut PlayerState, &Package, i64, &Settlement<'_>) -> RuleResult,
    pub progress: fn(&mut PlayerState, &Package, i64, &Settlement<'_>) -> RuleResult<Vec<Value>>,
}
