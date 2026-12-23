use dtnext_rules_core::{prelude::*, reward::GrantOutcome};

pub mod rlv2;

pub struct Settlement<'a> {
    pub theme: &'a str,
    pub mode: &'a str,
    pub success: bool,
    pub score: i64,
    pub record: &'a Value,
}
type SettleHook<T> = fn(&mut PlayerState, &Package, i64, &Settlement<'_>) -> RuleResult<T>;
pub struct Services {
    pub grant: fn(&mut PlayerState, &Package, i64, &[RewardBundle]) -> RuleResult<GrantOutcome>,
    pub spend_diamonds: fn(&mut PlayerState, &Package, i64, i64) -> RuleResult,
    pub collection_editions: fn(&mut PlayerState, &Package, i64) -> Vec<String>,
    pub advance_collection: fn(
        &mut PlayerState,
        &Package,
        i64,
        &str,
        &str,
        i64,
        &dyn Fn(&[String]) -> bool,
    ) -> RuleResult<usize>,
    pub weather_clear: fn(&mut PlayerState, &Package, i64, &str) -> RuleResult,
    pub medals: SettleHook<()>,
    pub progress: SettleHook<Vec<Value>>,
}
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub package: &'a Package,
    pub services: &'a Services,
}
impl<'a> Context<'a> {
    pub fn new(package: &'a Package, services: &'a Services) -> Self {
        Self { package, services }
    }
}
impl std::ops::Deref for Context<'_> {
    type Target = Package;
    fn deref(&self) -> &Package {
        self.package
    }
}
