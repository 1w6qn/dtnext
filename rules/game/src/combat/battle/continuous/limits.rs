//! 从同一内容包导出的连战次数规则；仅用于新开局，不改变已冻结的轮次。
use dtnext_rules_core::some_or;
use std::ops::RangeInclusive;

use dtnext_data::Package;
use dtnext_rules_core::character::GAME_DATA_TABLE;

use super::MAX_ROUNDS;

const OPEN: &str = "MultipleActionOpen";
const MIN: &str = "DefaultMinMultipleBattleTimes";
const MAX: &str = "DefaultMaxMultipleBattleTimes";
const MIN_BATCH: i64 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum BatchPolicy {
    Configured { min: i64, max: i64 },
    Disabled,
    Invalid,
}

impl BatchPolicy {
    pub(crate) fn bounds(self) -> Option<RangeInclusive<i64>> {
        match self {
            Self::Configured { min, max } => Some(min..=max),
            Self::Disabled | Self::Invalid => None,
        }
    }
}

pub(crate) fn batch_policy(package: &Package) -> BatchPolicy {
    *package.cached_projection(|| {
        let row = some_or!(package.root(GAME_DATA_TABLE), return BatchPolicy::Invalid);
        match row.bool(OPEN) {
            Some(true) => {}
            Some(false) => return BatchPolicy::Disabled,
            None => return BatchPolicy::Invalid,
        }
        let (Some(min), Some(max)) = (row.i64(MIN), row.i64(MAX)) else {
            return BatchPolicy::Invalid;
        };
        if min < 1 || max < min {
            return BatchPolicy::Invalid;
        }
        // 内容范围含 1（单场）；单场入口独立，且不消耗连战预算。
        let min = min.max(MIN_BATCH);
        let max = max.min(MAX_ROUNDS);
        if min > max {
            return BatchPolicy::Disabled;
        }
        BatchPolicy::Configured { min, max }
    })
}
