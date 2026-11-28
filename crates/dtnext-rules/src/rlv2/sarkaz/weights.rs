//! 萨卡兹抽样权重取自 2025-01-20 国服四局的独立事件样本。
//! 内容包提供物品与解读配方，未配置池内权重。

use super::super::{rng_below, sarkaz_mechanics, sarkaz_challenge, Package, SeededRng, Value};

const SHOP_FRAGMENTS: &[(&str, i64, usize)] = &[
    ("rogue_4_fragment_D_07", 6, 2),
    ("rogue_4_fragment_D_19", 2, 1),
    ("rogue_4_fragment_F_02", 6, 5),
    ("rogue_4_fragment_F_04", 6, 1),
    ("rogue_4_fragment_F_08", 4, 1),
    ("rogue_4_fragment_F_27", 2, 1),
    ("rogue_4_fragment_F_29", 6, 1),
    (sarkaz_mechanics::IDEA, 4, 2),
];

pub(in crate::rlv2) fn shop_fragment(pkg: &Package, rng: &mut SeededRng) -> Option<(&'static str, i64)> {
    let rows = sarkaz_mechanics::table(pkg)?.list("FragmentData")?;
    // 初次进店 7 份、独立换货 7 份。购买、取款和回购返回的同轮货架不计入。
    pick(
        SHOP_FRAGMENTS.iter().filter_map(|&(id, price, weight)| {
            sarkaz_mechanics::dict_entry(rows, id).map(|_| ((id, price), weight))
        }),
        rng,
    )
}

pub(in crate::rlv2) fn shop_relic_tier(rng: &mut SeededRng) -> i64 {
    // 上述 14 份货架中的 87 个藏品货位。
    match rng_below(rng, 87) {
        0..=31 => 2,
        32..=51 => 3,
        _ => 4,
    }
}

pub(in crate::rlv2) fn alchemy_rare_tier(rng: &mut SeededRng) -> i64 {
    if rng_below(rng, 30) < 12 {
        3
    } else {
        4
    }
}

pub(in crate::rlv2) struct BattleDrops {
    pub(in crate::rlv2) fragment_count: usize,
    pub(in crate::rlv2) idea: bool,
    /// 同一藏品奖励组内的备选项稀有度。
    pub(in crate::rlv2) relic_tiers: Vec<i64>,
}

// 同场无额外掉落的奖励组一起抽样，保留构想与藏品出现的关联。
// 普通 13 场、精英 5 场、首领 2 场、决斗 2 场、场景战 1 场。
const NORMAL: &[((usize, bool, &[i64]), usize)] = &[
    ((2, false, &[]), 4),
    ((2, true, &[]), 1),
    ((3, false, &[]), 3),
    ((3, false, &[2]), 1),
    ((3, true, &[]), 1),
    ((3, true, &[2]), 1),
    ((4, false, &[]), 2),
];

const ELITE: &[((usize, bool, &[i64]), usize)] = &[
    ((2, false, &[2]), 1),
    ((2, true, &[2]), 1),
    ((3, false, &[2]), 2),
    ((3, false, &[3]), 1),
];

pub(in crate::rlv2) fn battle_drops(node_type: i64, draw: bool, rng: &mut SeededRng) -> BattleDrops {
    let (fragment_count, idea, relic_tiers): (_, _, &[i64]) = match node_type {
        // 平局没有基础掉落抓包，沿用两缕思绪的保底。
        262_144 if draw => (2, false, &[]),
        262_144 => (2, true, &[3]),
        32 => (3, true, &[]),
        kind if kind & 4 != 0 => (1, false, &[4, 4]),
        kind if kind & 2 != 0 => pick(ELITE.iter().copied(), rng).unwrap_or((2, false, &[2])),
        _ => pick(NORMAL.iter().copied(), rng).unwrap_or((2, false, &[])),
    };
    BattleDrops {
        fragment_count,
        idea,
        relic_tiers: relic_tiers.to_vec(),
    }
}

// 四局中按局与待办编号定位 23 份首次战斗结算。去掉 exDrop 与独立构想槽后，
// 剩余 29 缕灵感和 29 缕遗愿。
const BATTLE_FRAGMENTS: &[(&str, usize)] = &[
    ("rogue_4_fragment_D_03", 2),
    ("rogue_4_fragment_D_04", 1),
    ("rogue_4_fragment_D_05", 1),
    ("rogue_4_fragment_D_06", 2),
    ("rogue_4_fragment_D_08", 1),
    ("rogue_4_fragment_D_10", 1),
    ("rogue_4_fragment_D_11", 9),
    ("rogue_4_fragment_D_12", 4),
    ("rogue_4_fragment_D_14", 1),
    ("rogue_4_fragment_D_18", 2),
    ("rogue_4_fragment_D_19", 5),
    ("rogue_4_fragment_F_01", 1),
    ("rogue_4_fragment_F_02", 1),
    ("rogue_4_fragment_F_06", 3),
    ("rogue_4_fragment_F_09", 2),
    ("rogue_4_fragment_F_10", 2),
    ("rogue_4_fragment_F_12", 2),
    ("rogue_4_fragment_F_13", 1),
    ("rogue_4_fragment_F_15", 1),
    ("rogue_4_fragment_F_16", 1),
    ("rogue_4_fragment_F_18", 1),
    ("rogue_4_fragment_F_19", 2),
    ("rogue_4_fragment_F_20", 1),
    ("rogue_4_fragment_F_23", 1),
    ("rogue_4_fragment_F_24", 1),
    ("rogue_4_fragment_F_25", 3),
    ("rogue_4_fragment_F_27", 2),
    ("rogue_4_fragment_F_28", 1),
    ("rogue_4_fragment_F_29", 1),
    ("rogue_4_fragment_F_30", 1),
    ("rogue_4_fragment_F_31", 1),
];

pub(in crate::rlv2) fn battle_fragment(
    pkg: &Package,
    current: &Value,
    rng: &mut SeededRng,
) -> Option<String> {
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        let kind = if rng_below(rng, 2) == 0 {
            sarkaz_mechanics::INSPIRATION
        } else {
            sarkaz_mechanics::WISH
        };
        return sarkaz_challenge::fragment_drop(current, pkg, Some(kind), rng);
    }
    let rows = sarkaz_mechanics::table(pkg)?.list("FragmentData")?;
    pick(
        BATTLE_FRAGMENTS
            .iter()
            .filter_map(|&(id, weight)| sarkaz_mechanics::dict_entry(rows, id).map(|_| (id, weight))),
        rng,
    )
    .map(str::to_owned)
    .or_else(|| sarkaz_mechanics::random_fragment(pkg, None, rng))
}

const BATTLE_RELICS: &[&str] = &[
    "book_10",
    "explore_10",
    "fight_9",
    "fight_13",
    "fight_22",
    "legacy_38_c",
    "legacy_69",
    "legacy_134",
    "legacy_137",
    "legacy_155",
    "legacy_178",
    "res_12",
    "res_13",
];

pub(in crate::rlv2) fn battle_relic_index(
    pkg: &Package,
    current: &Value,
    candidates: &[&str],
    rng: &mut SeededRng,
) -> usize {
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return sarkaz_challenge::choose_relic(pkg, current, candidates, rng);
    }
    relic_index(candidates, rng, |id| {
        usize::from(BATTLE_RELICS.contains(&id))
    })
}

// 24 次解读扣除固定配方 4 次与纯资源 1 次。按当局分队覆盖后的配方档归类：
// 寻常 1 次，稀有 15 次，灵光乍现 3 次；高级池没有独立样本。
const ALCHEMY_ORDINARY: &[(&str, usize)] = &[("fight_18", 1), ("legacy_83", 1)];
const ALCHEMY_RARE: &[(&str, usize)] = &[
    ("explore_4", 1),
    ("fight_26", 1),
    ("hand_1", 1),
    ("hand_2", 1),
    ("hand_4", 1),
    ("hand_6", 1),
    ("hand_7", 1),
    ("legacy_19", 2),
    ("legacy_53", 1),
    ("legacy_55", 1),
    ("legacy_93", 1),
    ("legacy_129", 1),
    ("legacy_136", 1),
    ("legacy_138", 1),
    ("legacy_151", 1),
    ("legacy_154", 1),
    ("legacy_165", 2),
    ("legacy_169", 3),
    ("legacy_170", 1),
    ("legacy_173", 1),
    ("legacy_180", 1),
    ("legacy_186", 1),
    ("legacy_190", 2),
    ("res_6", 1),
    ("res_8", 1),
];
const ALCHEMY_SSR: &[(&str, usize)] = &[
    ("fight_4", 1),
    ("legacy_26", 1),
    ("legacy_67", 1),
    ("legacy_82", 1),
    ("legacy_85", 1),
    ("legacy_153", 1),
];

/// `tier` 是解读配方档，而非候选藏品的稀有度。
pub(in crate::rlv2) fn alchemy_relic_index(
    pkg: &Package,
    current: &Value,
    candidates: &[&str],
    tier: i64,
    ssr: bool,
    rng: &mut SeededRng,
) -> usize {
    if current["game"]["mode"].as_str() == Some("CHALLENGE") {
        return sarkaz_challenge::choose_relic(pkg, current, candidates, rng);
    }
    let observations = match (tier, ssr) {
        (_, true) => ALCHEMY_SSR,
        (4, false) => ALCHEMY_RARE,
        (2, false) => ALCHEMY_ORDINARY,
        _ => &[],
    };
    relic_index(candidates, rng, |id| {
        match observations.iter().find(|row| row.0 == id) {
            Some(row) => row.1,
            None => 0,
        }
    })
}

fn relic_index(
    candidates: &[&str],
    rng: &mut SeededRng,
    observations: impl Fn(&str) -> usize,
) -> usize {
    // 低样本下为调用方已筛选的候选保留 1 个先验权重，避免把未观测当作概率为零。
    pick(
        candidates.iter().enumerate().map(|(index, id)| {
            let score = id.strip_prefix("rogue_4_relic_").map_or(0, &observations);
            (index, score + 1)
        }),
        rng,
    )
    .unwrap_or(0)
}

fn pick<T>(rows: impl IntoIterator<Item = (T, usize)>, rng: &mut SeededRng) -> Option<T> {
    let rows: Vec<_> = rows.into_iter().collect();
    let count = rows.iter().map(|row| row.1).sum();
    if count == 0 {
        return None;
    }
    let mut roll = rng_below(rng, count);
    for (item, weight) in rows {
        if roll < weight {
            return Some(item);
        }
        roll -= weight;
    }
    None
}
