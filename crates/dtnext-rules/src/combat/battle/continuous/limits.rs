//! 从同一内容包导出的连战次数规则；仅用于新开局，不改变已冻结的轮次。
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
    Legacy,
    Disabled,
    Invalid,
}

impl BatchPolicy {
    pub(crate) fn bounds(self) -> Option<RangeInclusive<i64>> {
        match self {
            Self::Configured { min, max } => Some(min..=max),
            Self::Legacy => Some(MIN_BATCH..=MAX_ROUNDS),
            Self::Disabled | Self::Invalid => None,
        }
    }
}

pub(crate) fn batch_policy(package: &Package) -> BatchPolicy {
    *package.cached_projection(|| {
        let Some(schema) = package.schema.class(GAME_DATA_CLASS) else {
            return BatchPolicy::Invalid;
        };
        let Some(row) = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS) else {
            return BatchPolicy::Invalid;
        };
        match (schema.field(OPEN), schema.field(MIN), schema.field(MAX)) {
            // 三个字段尚未进入 schema 的旧包沿用原有区间；不能用此回退覆盖新版的关闭值。
            (None, None, None) => return BatchPolicy::Legacy,
            (Some(open), Some(min), Some(max))
                if open.kind == Kind::Bool
                    && matches!(min.kind, Kind::Int(_))
                    && matches!(max.kind, Kind::Int(_)) => {}
            _ => return BatchPolicy::Invalid,
        }
        // FlatBuffers 将默认 false 的 bool 省略。因此无槽与显式 false 都是关闭。
        if row.bool(OPEN) != Some(true) {
            return BatchPolicy::Disabled;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE from the CN 2.8.01 release"]
    fn batch_policy_loads_official_resource_package() {
        let path = std::env::var_os("DTNEXT_REGRESSION_PACKAGE")
            .expect("set DTNEXT_REGRESSION_PACKAGE to the CN 2.8.01 resource package");
        let package = Package::open_tables(path, &["gamedata_const"])
            .expect("open official gamedata_const FBO");
        assert_eq!(batch_policy(&package).bounds(), Some(2..=10));
    }
}
