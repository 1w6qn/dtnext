use dtnext_data::Package;

use super::{edition_at, ORIGINAL};
use crate::battle::{seeded_stage_drop, COMPLETE_STATE};
use crate::grant::RewardBundle;

const EARLY_MATERIALS: [&str; 6] = ["30011", "30021", "30031", "30041", "30051", "30061"];

struct Samples {
    runs: u64,
    furniture: u64,
    materials: &'static [(&'static str, u64, u64)],
}

// 企鹅物流国服两期样本。材料记录每次至少掉一件和掉两件的次数，家具只公布总次数。
const ORIGINAL_DROPS: [Samples; 8] = [
    Samples {
        runs: 10_173,
        furniture: 94,
        materials: &[],
    },
    Samples {
        runs: 4_042,
        furniture: 39,
        materials: &[],
    },
    Samples {
        runs: 21_129,
        furniture: 283,
        materials: &[("30032", 11_632, 0), ("30062", 14_053, 0)],
    },
    Samples {
        runs: 8_165,
        furniture: 103,
        materials: &[("30022", 8_165, 911), ("30042", 3_652, 0)],
    },
    Samples {
        runs: 16_769,
        furniture: 263,
        materials: &[("30052", 16_769, 1_874), ("30062", 7_006, 0)],
    },
    Samples {
        runs: 216_490,
        furniture: 4_437,
        materials: &[("30033", 210_053, 0)],
    },
    Samples {
        runs: 395_999,
        furniture: 8_260,
        materials: &[("30073", 364_290, 0)],
    },
    Samples {
        runs: 702_487,
        furniture: 14_485,
        materials: &[("31023", 584_809, 0)],
    },
];
const RERUN_DROPS: [Samples; 8] = [
    Samples {
        runs: 26_398,
        furniture: 224,
        materials: &[],
    },
    Samples {
        runs: 15_063,
        furniture: 119,
        materials: &[],
    },
    Samples {
        runs: 98_795,
        furniture: 1_214,
        materials: &[("30032", 54_922, 0), ("30062", 66_380, 0)],
    },
    Samples {
        runs: 22_376,
        furniture: 285,
        materials: &[("30022", 22_371, 2_517), ("30042", 9_850, 0)],
    },
    Samples {
        runs: 48_812,
        furniture: 712,
        materials: &[("30052", 48_806, 5_430), ("30062", 20_754, 0)],
    },
    Samples {
        runs: 1_740_127,
        furniture: 37_073,
        materials: &[("30033", 1_691_424, 0)],
    },
    Samples {
        runs: 3_526_208,
        furniture: 74_699,
        materials: &[("30073", 3_246_658, 0)],
    },
    Samples {
        runs: 948_557,
        furniture: 20_247,
        materials: &[("31023", 789_927, 0)],
    },
];
const EARLY_COUNTS: [[u64; 6]; 4] = [
    [6_379, 4_190, 4_174, 3_373, 3_365, 2_508],
    [2_513, 1_641, 1_695, 1_366, 1_293, 982],
    [16_484, 10_997, 10_971, 8_551, 8_751, 6_455],
    [9_382, 6_241, 6_142, 5_105, 5_057, 3_764],
];

pub(crate) fn roll(
    package: &Package,
    started_at: i64,
    stage_id: &str,
    battle_id: &str,
    rank: i64,
) -> Option<(Vec<RewardBundle>, Vec<RewardBundle>)> {
    let suffix = stage_id.strip_prefix("act19side_")?;
    if rank != COMPLETE_STATE || suffix.len() != 2 {
        return None;
    }
    let index = suffix.parse::<usize>().ok()?.checked_sub(1)?;
    let original = edition_at(package, started_at, false)? == ORIGINAL;
    let samples = if original {
        &ORIGINAL_DROPS
    } else {
        &RERUN_DROPS
    }
    .get(index)?;
    let random = |slot| seeded_stage_drop(battle_id, stage_id, slot);
    let normal = if index < 2 {
        let counts = EARLY_COUNTS[index + if original { 0 } else { 2 }];
        EARLY_MATERIALS
            .into_iter()
            .zip(counts)
            .enumerate()
            .filter(|(slot, (_, hits))| random(*slot) % samples.runs < *hits)
            .map(|(_, (id, _))| RewardBundle::new(id, 1, "MATERIAL"))
            .collect()
    } else {
        samples
            .materials
            .iter()
            .enumerate()
            .filter_map(|(slot, &(id, hits, doubles))| {
                let rolled = random(slot) % samples.runs;
                (rolled < hits)
                    .then(|| RewardBundle::new(id, 1 + i64::from(rolled < doubles), "MATERIAL"))
            })
            .collect()
    };
    let furniture = if random(6) % samples.runs < samples.furniture {
        lucky_furniture(package, original, random(7))
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    Some((normal, furniture))
}

fn lucky_furniture(package: &Package, original: bool, sample: u64) -> Option<RewardBundle> {
    let themes = package
        .root_record("building_data", "clz_Torappu_BuildingData")?
        .table("CustomData")?
        .list("Themes")?;
    let mut pool = Vec::new();
    for entry in (0..themes.len()).filter_map(|index| themes.table(index)) {
        if !(entry.str("Key") == Some("furni_set_mis")
            || (original && entry.str("Key") == Some("furni_set_arcadeHall")))
        {
            continue;
        }
        if let Some(items) = entry.table("Value").and_then(|row| row.list("Furnitures")) {
            pool.extend((0..items.len()).filter_map(|index| items.str(index)));
        }
    }
    if pool.is_empty() {
        return None;
    }
    Some(RewardBundle::new(
        pool[(sample % pool.len() as u64) as usize],
        1,
        "FURN",
    ))
}
