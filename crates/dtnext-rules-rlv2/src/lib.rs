//! 集成战略通过同步接口在同一候选玩家上处理跨域操作，提交权留给分片。

use dtnext_data::Package;
use dtnext_state::PlayerState;
use dtnext_rules_core::{RuleError, ext, random, reward::{GrantOutcome, RewardBundle}};
use serde_json::Value;

pub mod rlv2;

/// 只读计算仅借用内容包。需要更新局外奖励或进度的路径还要传递跨域操作。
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
    pub success: bool,
    pub score: i64,
    pub record: &'a Value,
}

pub struct Services {
    pub grant: fn(&mut PlayerState, &Package, i64, &[RewardBundle]) -> Result<GrantOutcome, RuleError>,
    pub spend_diamonds: fn(&mut PlayerState, &Package, i64, i64) -> Result<(), RuleError>,
    pub collection_editions: fn(&mut PlayerState, &Package, i64) -> Vec<String>,
    pub advance_collection: fn(
        &mut PlayerState, &Package, i64, &str, &str, i64, &dyn Fn(&[String]) -> bool,
    ) -> Result<usize, RuleError>,
    pub weather_clear: fn(&mut PlayerState, &Package, i64, &str) -> Result<(), RuleError>,
    pub medals: fn(&mut PlayerState, &Package, i64, &Settlement<'_>) -> Result<(), RuleError>,
    pub progress: fn(&mut PlayerState, &Package, i64, &Settlement<'_>) -> Result<Vec<Value>, RuleError>,
}
