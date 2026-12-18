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
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    #[ignore = "requires DTNEXT_REGRESSION_PACKAGE (CN 2.8.01) and DTNEXT_REGRESSION_LEGACY_PACKAGE (CN 2.7.91)"]
    fn batch_policy_loads_official_resource_packages() {
        for (env, expected_slots, damage_pair_count) in [
            ("DTNEXT_REGRESSION_PACKAGE", [226, 228, 230], 78),
            ("DTNEXT_REGRESSION_LEGACY_PACKAGE", [224, 226, 228], 77),
        ] {
            let path = std::env::var_os(env)
                .unwrap_or_else(|| panic!("set {env} to the required resource package"));
            let package = Package::open_tables(path, &["gamedata_const"])
                .expect("open official gamedata_const FBO");
            let schema = package.schema.class(GAME_DATA_CLASS).unwrap();
            assert_eq!([MIN, MAX, OPEN].map(|name| schema.field(name).unwrap().slot), expected_slots);
            let row = package.root_record(GAME_DATA_TABLE, GAME_DATA_CLASS).unwrap();
            assert_eq!((row.i64(MIN), row.i64(MAX), row.bool(OPEN)), (Some(1), Some(10), Some(true)));
            assert_eq!(batch_policy(&package).bounds(), Some(2..=10));
            assert!(package.keys(GAME_DATA_TABLE, "SubProfessionDamageTypePairs").is_none());
            let pairs = row.list("SubProfessionDamageTypePairs").unwrap();
            assert_eq!(pairs.len(), damage_pair_count);
            assert!((0..pairs.len()).all(|i| pairs.table(i).and_then(|row| row.str("Key")).is_some()));
            assert_eq!(package.keys(GAME_DATA_TABLE, "RichTextStyles").unwrap().len(), 173);
        }
    }

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            for file in ["game.fbo", "manifest.json", "schema.json"] {
                let _ = std::fs::remove_file(self.0.join(file));
            }
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    fn fixture(names: &[&str], open: Option<bool>, min: i32, max: i32) -> (Scratch, Package) {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = Scratch(std::env::temp_dir().join(format!(
            "dtnext-batch-policy-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed),
        )));
        std::fs::create_dir(&dir.0).unwrap();
        let schema = [OPEN, MIN, MAX].into_iter().enumerate()
            .filter(|(_, name)| names.contains(name))
            .map(|(i, name)| json!({"name": name, "ty": if i == 0 { "bool" } else { "int" }, "slot": 4 + 2*i}))
            .collect::<Vec<_>>();

        let mut fbo = [0_u8; 36];
        fbo[0..4].copy_from_slice(&20_u32.to_le_bytes()); // FlatBuffers root.
        fbo[4..14].copy_from_slice(&[10, 0, 16, 0, if open.is_some() { 4 } else { 0 }, 0, 8, 0, 12, 0]);
        fbo[20..24].copy_from_slice(&16_i32.to_le_bytes());
        fbo[24] = u8::from(open.unwrap_or(false));
        fbo[28..32].copy_from_slice(&min.to_le_bytes());
        fbo[32..36].copy_from_slice(&max.to_le_bytes());
        std::fs::write(dir.0.join("game.fbo"), fbo).unwrap();
        std::fs::write(dir.0.join("manifest.json"), r#"{"tables":[{"name":"gamedata_const","file":"game.fbo"}]}"#).unwrap();
        std::fs::write(dir.0.join("schema.json"), json!({"version":1,"classes":{(GAME_DATA_CLASS):schema}}).to_string()).unwrap();
        let package = Package::open(&dir.0).unwrap();
        (dir, package)
    }

    #[test]
    fn batch_policy_distinguishes_disabled_legacy_and_invalid_packages() {
        let all = [OPEN, MIN, MAX];
        for (names, open, min, max, expected, bounds) in [
            (all.as_slice(), Some(false), 1, 10, BatchPolicy::Disabled, None),
            (all.as_slice(), None, 1, 10, BatchPolicy::Disabled, None),
            ([].as_slice(), None, 1, 10, BatchPolicy::Legacy, Some(2..=10)),
            ([OPEN, MIN].as_slice(), Some(true), 1, 10, BatchPolicy::Invalid, None),
            (all.as_slice(), Some(true), 5, 3, BatchPolicy::Invalid, None),
            (all.as_slice(), Some(true), 3, 12, BatchPolicy::Configured { min: 3, max: 10 }, Some(3..=10)),
        ] {
            let (_scratch, package) = fixture(names, open, min, max);
            let actual = batch_policy(&package);
            assert!(actual == expected, "unexpected policy: open={open:?} min={min} max={max}");
            assert_eq!(actual.bounds(), bounds);
        }
    }
}
