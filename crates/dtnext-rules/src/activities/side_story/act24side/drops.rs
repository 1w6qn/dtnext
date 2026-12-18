use dtnext_rules_core::reward::RewardBundle;
use dtnext_data::Package;

use dtnext_rules_core::random::seeded_stage_drop;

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

// 企鹅物流国服作战组合样本。只统计记录了炼金素材的组合，按同掉落档位合并。
type MaterialPattern = ([i64; 5], u64);
const TD_1_3: &[MaterialPattern] = &[
    ([3, 0, 0, 1, 0], 2),
    ([3, 0, 2, 0, 0], 56),
    ([3, 3, 0, 0, 0], 56),
    ([3, 4, 0, 0, 0], 10),
    ([4, 0, 0, 1, 0], 28),
    ([4, 0, 2, 0, 0], 161),
    ([4, 3, 0, 0, 0], 198),
    ([4, 4, 0, 0, 0], 88),
    ([5, 0, 2, 0, 0], 44),
    ([5, 3, 0, 0, 0], 67),
    ([7, 0, 4, 0, 0], 23),
    ([7, 3, 0, 1, 0], 7),
    ([7, 3, 2, 0, 0], 73),
    ([7, 4, 2, 0, 0], 32),
    ([7, 6, 0, 0, 0], 36),
    ([7, 7, 0, 0, 0], 36),
    ([8, 0, 4, 0, 0], 48),
    ([8, 3, 0, 1, 0], 45),
    ([8, 3, 2, 0, 0], 118),
    ([8, 4, 0, 1, 0], 6),
    ([8, 4, 2, 0, 0], 47),
    ([8, 6, 0, 0, 0], 87),
    ([8, 7, 0, 0, 0], 82),
];

const TD_4_5: &[MaterialPattern] = &[
    ([0, 2, 0, 1, 0], 1),
    ([0, 2, 2, 0, 1], 1),
    ([0, 3, 0, 3, 0], 1),
    ([0, 3, 2, 0, 1], 1),
    ([0, 3, 2, 2, 0], 2),
    ([0, 4, 0, 1, 0], 2),
    ([0, 4, 0, 2, 0], 1),
    ([0, 5, 0, 1, 0], 1),
    ([0, 5, 0, 2, 0], 1),
    ([3, 2, 0, 1, 0], 1),
    ([3, 2, 0, 2, 0], 1),
    ([3, 3, 0, 1, 0], 1),
    ([4, 0, 0, 1, 1], 2),
    ([4, 0, 0, 2, 0], 3),
    ([4, 0, 0, 3, 0], 2),
    ([4, 0, 2, 0, 1], 3),
    ([4, 0, 2, 1, 0], 10),
    ([4, 0, 2, 2, 0], 2),
    ([4, 2, 0, 0, 1], 4),
    ([4, 2, 0, 1, 0], 5),
    ([4, 2, 0, 2, 0], 3),
    ([7, 0, 0, 1, 0], 2),
];

const TD_6_8: &[MaterialPattern] = &[
    ([0, 0, 5, 0, 1], 5),
    ([0, 2, 1, 2, 1], 2),
    ([0, 2, 3, 0, 1], 15),
    ([0, 3, 2, 0, 1], 10),
    ([0, 4, 2, 0, 1], 2),
    ([0, 5, 1, 0, 1], 18),
    ([0, 5, 1, 2, 0], 5),
    ([0, 6, 0, 0, 1], 14),
    ([1, 2, 3, 4, 3], 1),
    ([1, 3, 1, 0, 1], 4),
    ([1, 3, 2, 0, 1], 5),
    ([2, 0, 3, 0, 1], 2),
    ([2, 0, 4, 0, 1], 8),
    ([2, 1, 0, 4, 0], 1),
    ([2, 2, 0, 2, 1], 1),
    ([2, 2, 1, 1, 1], 1),
    ([2, 2, 2, 0, 1], 61),
    ([2, 2, 2, 0, 2], 5),
    ([2, 2, 2, 2, 0], 16),
    ([2, 3, 1, 0, 1], 12),
    ([2, 3, 1, 1, 1], 7),
    ([2, 3, 2, 0, 1], 11),
    ([2, 3, 2, 1, 1], 3),
    ([2, 4, 0, 0, 1], 5),
    ([2, 4, 1, 0, 1], 7),
    ([2, 5, 0, 0, 1], 45),
    ([2, 5, 0, 0, 2], 7),
    ([2, 5, 0, 2, 0], 10),
    ([4, 0, 2, 0, 1], 12),
    ([4, 0, 2, 0, 2], 1),
    ([4, 3, 0, 0, 1], 12),
    ([4, 3, 0, 2, 0], 6),
];

pub(super) fn first_count(stage: &str) -> i64 {
    if let Some(stage) = stage.strip_prefix("act50side_") {
        return match stage {
            "01" | "02" | "03" | "04" => 40,
            "05" | "06" => 30,
            "07" | "ex01" | "ex02" | "p-1" => 20,
            "ex03" | "ex04" | "ex05" | "ex06" => 15,
            "ex07" => 10,
            _ => 1,
        };
    }
    match stage {
        "act24side_01" | "act24side_02" | "act24side_03" | "act24side_04" => 40,
        "act24side_05" => 30,
        "act24side_06" | "act24side_07" | "act24side_08" | "act24side_ex01" | "act24side_ex02" => 20,
        "act24side_ex03" | "act24side_ex04" | "act24side_ex05" | "act24side_ex06" => 15,
        "act24side_ex07" => 10,
        _ => 1,
    }
}

fn collab_sequel_regular(stage: &str, battle_id: &str, entries: &[Drop<'_>]) -> Vec<RewardBundle> {
    let patterns = match stage {
        "01" | "02" | "03" => TD_1_3,
        "04" | "05" => TD_4_5,
        "06" | "07" | "08" => TD_6_8,
        _ => return Vec::new(),
    };
    let total: u64 = patterns.iter().map(|(_, weight)| weight).sum();
    let mut roll = seeded_stage_drop(battle_id, "act50side-melding", 0) % total;
    for (counts, weight) in patterns {
        if roll < *weight {
            return entries
                .iter()
                .filter(|entry| entry.kind == DropKind::Normal)
                .filter_map(|entry| {
                    let index: usize = entry.id.strip_prefix("act50side_melding_")?.parse().ok()?;
                    let count = *counts.get(index.checked_sub(1)?)?;
                    (count > 0).then(|| RewardBundle::new(entry.id, count, entry.item_type))
                })
                .collect();
        }
        roll -= weight;
    }
    Vec::new()
}

pub(super) fn regular(
    package: &Package,
    stage: &str,
    battle_id: &str,
    entries: &[Drop<'_>],
) -> Vec<RewardBundle> {
    if let Some(stage) = stage.strip_prefix("act50side_") {
        return collab_sequel_regular(stage, battle_id, entries);
    }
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
