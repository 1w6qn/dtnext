use dtnext_data::Package;

use crate::battle::seeded_stage_drop;
use crate::grant::RewardBundle;

use super::content::{Drop, DropKind};

// 从企鹅物流国服首开样本拟合的素材组合。每组独立抽取一项，编号对应内容包素材尾号。
type Pool = &'static [(usize, i64, u64)];
const CF_1_3: &[Pool] = &[
    &[(1, 3, 20), (1, 4, 60), (1, 5, 20)],
    &[(2, 3, 40), (2, 4, 20), (3, 2, 30), (4, 1, 10)],
];
const CF_4_5: &[Pool] = &[
    &[(1, 4, 70), (2, 3, 20), (2, 2, 10)],
    &[(3, 2, 40), (2, 2, 40), (4, 1, 10), (1, 3, 10)],
    &[(4, 1, 60), (4, 2, 30), (5, 1, 10)],
];
const CF_6_8: &[Pool] = &[
    &[(1, 2, 60), (3, 1, 20), (2, 1, 20)],
    &[(2, 2, 70), (1, 2, 20), (3, 2, 10)],
    &[(2, 3, 50), (3, 2, 45), (4, 2, 5)],
    &[(5, 1, 70), (4, 2, 20), (5, 2, 10)],
];

pub(super) fn regular(
    package: &Package,
    stage: &str,
    battle_id: &str,
    entries: &[Drop<'_>],
) -> Vec<RewardBundle> {
    let pools = match stage {
        "act24side_01" | "act24side_02" | "act24side_03" => Some(CF_1_3),
        "act24side_04" | "act24side_05" => Some(CF_4_5),
        "act24side_06" | "act24side_07" | "act24side_08" => Some(CF_6_8),
        _ => None,
    };
    let counts = pools.map(|pools| {
        let mut counts = [0; 6];
        for (index, pool) in pools.iter().enumerate() {
            let mut roll = seeded_stage_drop(battle_id, "act24side-melding", index) % 100;
            for &(id, count, weight) in *pool {
                if roll < weight {
                    counts[id] += count;
                    break;
                }
                roll -= weight;
            }
        }
        counts
    });
    entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| {
            if entry.kind != DropKind::Normal {
                return None;
            }
            let count = match counts {
                Some(counts) => {
                    let id = entry
                        .id
                        .trim_end_matches("_rep_1")
                        .strip_prefix("act24side_melding_")?;
                    *counts.get(id.parse::<usize>().ok()?)?
                }
                None => {
                    let chance = (0..=4)
                        .find(|&value| {
                            package.enum_name("enum__Torappu_OccPer", value)
                                == Some(entry.occurrence)
                        })
                        .map_or(0, |value| [100, 75, 40, 15, 3][value as usize]);
                    i64::from(
                        seeded_stage_drop(battle_id, "act24side-melding", index) % 100 < chance,
                    )
                }
            };
            (count > 0).then(|| RewardBundle::new(entry.id, count, entry.item_type))
        })
        .collect()
}
