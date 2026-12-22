//! 从同一内容包导出的连战次数规则；仅用于新开局，不改变已冻结的轮次。
use dtnext_rules_core::some_or;
use std::ops::RangeInclusive;

use dtnext_data::{Kind, Package};
use dtnext_rules_core::character::{GAME_DATA_CLASS, GAME_DATA_TABLE};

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
        let schema = some_or!(package.schema.class(GAME_DATA_CLASS), return BatchPolicy::Invalid);
        let row = some_or!(package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS), return BatchPolicy::Invalid);
        if !schema.field(OPEN).is_some_and(|field| field.kind == Kind::Bool) {
            return BatchPolicy::Invalid;
        }
        // FlatBuffers bool defaults to false when the authored slot is omitted.
        if row.bool(OPEN) != Some(true) {
            return BatchPolicy::Disabled;
        }
        if ![MIN, MAX].into_iter().all(|name| schema.field(name)
            .is_some_and(|field| matches!(field.kind, Kind::Int(_))))
        {
            return BatchPolicy::Invalid;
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
