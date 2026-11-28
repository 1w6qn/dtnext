use dtnext_data::Package;

use super::{COIN, stage_open};
use crate::battle::{COMPLETE_STATE, StandardBattleStage, seeded_stage_drop};
use crate::grant::RewardBundle;

const EARLY_MATERIALS: [&str; 6] = ["30011", "30021", "30031", "30041", "30051", "30061"];
// TL-1 至 TL-3 的联合样本只公开高频组合。使用覆盖全部样本的单项频数。
const EARLY_DROPS: [(u64, [u64; 6], u64); 3] = [
    (
        127_402,
        [80_405, 53_625, 53_231, 42_682, 42_721, 31_778],
        1_234,
    ),
    (31_802, [19_746, 13_302, 13_100, 10_533, 10_652, 7_883], 324),
    (20_131, [12_485, 8_410, 8_420, 6_705, 6_762, 5_058], 183),
];

// TL-4 至 TL-9 的国服联合样本覆盖各关全部上报组合。
// 各行依次为两种材料的数量、是否掉家具和组合出现次数。
struct JointDrops {
    materials: [&'static str; 2],
    outcomes: &'static [(i64, i64, bool, u64)],
}

const JOINT_DROPS: [JointDrops; 6] = [
    JointDrops {
        materials: ["30012", "30032"],
        outcomes: &[
            (1, 0, false, 25_750),
            (2, 0, false, 51_326),
            (1, 0, true, 363),
            (2, 0, true, 724),
            (2, 1, false, 64_724),
            (1, 1, false, 32_509),
            (2, 1, true, 873),
            (1, 1, true, 424),
        ],
    },
    JointDrops {
        materials: ["30022", "30062"],
        outcomes: &[
            (1, 1, false, 425),
            (1, 0, false, 833),
            (1, 0, true, 14),
            (2, 0, false, 121),
            (2, 1, false, 56),
            (1, 1, true, 3),
            (2, 0, true, 5),
        ],
    },
    JointDrops {
        materials: ["30042", "30052"],
        outcomes: &[
            (1, 0, false, 382),
            (1, 1, false, 302),
            (0, 0, false, 51),
            (0, 1, false, 41),
            (1, 0, true, 2),
            (1, 1, true, 2),
            (0, 1, true, 1),
        ],
    },
    JointDrops {
        materials: ["31043", ""],
        outcomes: &[
            (0, 0, false, 10_251),
            (0, 0, true, 242),
            (1, 0, false, 24_035),
            (1, 0, true, 543),
        ],
    },
    JointDrops {
        materials: ["31083", ""],
        outcomes: &[
            (0, 0, false, 13_668),
            (0, 0, true, 337),
            (1, 0, false, 18_990),
            (1, 0, true, 474),
        ],
    },
    JointDrops {
        materials: ["31113", ""],
        outcomes: &[
            (0, 0, false, 65_086),
            (0, 0, true, 1_593),
            (1, 0, false, 153_997),
            (1, 0, true, 3_735),
        ],
    },
];

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    battle_id: &str,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
    furniture: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix("act55side_") else {
        return;
    };
    first.retain(|reward| reward.id != COIN);
    normal.retain(|reward| reward.id != COIN);
    if !stage_open(package, &stage.stage_id, started_at) {
        return;
    }
    let first_count = match suffix {
        "01" | "02" | "03" => 30,
        "04" | "05" | "ex01" | "ex02" => 40,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s01" | "s02" => 60,
        "08" | "09" | "10" | "ex07" | "ex08" | "s03" | "s04" => 80,
        _ => return,
    };
    first.push(RewardBundle::new(COIN, first_count, "ACTIVITY_ITEM"));
    let Some(index) = suffix.parse::<usize>().ok().filter(|n| (1..=9).contains(n)) else {
        return;
    };
    if rank == COMPLETE_STATE {
        normal.push(RewardBundle::new(COIN, stage.ap_cost, "ACTIVITY_ITEM"));
        roll_drops(
            package,
            &stage.stage_id,
            index,
            battle_id,
            normal,
            furniture,
        );
    } else if rank == 2 {
        normal.push(RewardBundle::new(COIN, stage.ap_cost / 2, "ACTIVITY_ITEM"));
    }
}

fn roll_drops(
    package: &Package,
    stage_id: &str,
    stage: usize,
    battle_id: &str,
    normal: &mut Vec<RewardBundle>,
    furniture: &mut Vec<RewardBundle>,
) {
    let random = |slot| seeded_stage_drop(battle_id, stage_id, slot);
    let furniture_hit = if let Some(&(runs, counts, furniture_count)) = EARLY_DROPS.get(stage - 1) {
        normal.retain(|reward| !EARLY_MATERIALS.contains(&reward.id.as_str()));
        for (slot, (id, count)) in EARLY_MATERIALS.into_iter().zip(counts).enumerate() {
            if random(1000 + slot) % runs < count {
                normal.push(RewardBundle::new(id, 1, "MATERIAL"));
            }
        }
        random(1006) % runs < furniture_count
    } else {
        let sample = &JOINT_DROPS[stage - 4];
        normal.retain(|reward| !sample.materials.contains(&reward.id.as_str()));
        let total = sample.outcomes.iter().map(|row| row.3).sum::<u64>();
        let mut roll = random(1000) % total;
        let &(first, second, hit, _) = sample
            .outcomes
            .iter()
            .find(|row| {
                if roll < row.3 {
                    return true;
                }
                roll -= row.3;
                false
            })
            .expect("组合掉落采样值处于权重总和内");
        for (id, count) in sample.materials.into_iter().zip([first, second]) {
            if count > 0 {
                normal.push(RewardBundle::new(id, count, "MATERIAL"));
            }
        }
        hit
    };

    if furniture_hit {
        furniture.extend(lucky_furniture(package, random(1007)));
    }
}

fn lucky_furniture(package: &Package, roll: u64) -> Option<RewardBundle> {
    let themes = package
        .root_record("building_data", "clz_Torappu_BuildingData")?
        .table("CustomData")?
        .list("Themes")?;
    // 企鹅物流只记录家具掉落总数。当期常驻幸运家具套装内按件等权。
    let mut pool = Vec::new();
    for theme in (0..themes.len()).filter_map(|index| themes.table(index)) {
        if !matches!(
            theme.str("Key"),
            Some("furni_set_teaCanteen" | "furni_set_amuselounge")
        ) {
            continue;
        }
        if let Some(items) = theme.table("Value").and_then(|row| row.list("Furnitures")) {
            pool.extend((0..items.len()).filter_map(|index| items.str(index)));
        }
    }
    if pool.is_empty() {
        return None;
    }
    let id = pool[(roll % pool.len() as u64) as usize];
    Some(RewardBundle::new(id, 1, "FURN"))
}
