use dtnext_rules_core::prelude::*;
use dtnext_rules_core::{ext, random, reward::GrantOutcome};

pub mod rlv2;

pub struct Context<'a> {
    pub package: &'a Package,
    pub services: &'a Services,
    pub(crate) reward_flow: rlv2::economy::RewardFlow,
}

impl<'a> Context<'a> {
    pub fn new(package: &'a Package, services: &'a Services) -> Self {
        Self { package, services, reward_flow: Default::default() }
    }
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
    pub success: bool,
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
