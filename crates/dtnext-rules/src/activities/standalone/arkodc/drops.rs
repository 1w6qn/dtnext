use dtnext_rules_core::reward::RewardBundle;
use dtnext_data::Package;

use dtnext_rules_core::tables::{BUILDING_ROOT_CLASS, BUILDING_TABLE};
use dtnext_rules_core::stage::COMPLETE_STATE;
use dtnext_rules_core::random::seeded_stage_drop;

// 企鹅物流国服首开样本。材料为平均件数的万分位，家具为掉落率的万分位。
const EARLY_ITEMS: [&str; 6] = ["30011", "30021", "30031", "30041", "30051", "30061"];
const EARLY_RATES: [[u64; 6]; 3] = [
    [6304, 4206, 4189, 3351, 3344, 2519],
    [6332, 4138, 4247, 3355, 3347, 2508],
    [6255, 4146, 4162, 3352, 3348, 2506],
];
const LATE_RATES: [&[(&str, u64)]; 6] = [
    &[("30042", 8887), ("30012", 8326)],
    &[("30062", 6712), ("30052", 4441)],
    &[("30032", 11108), ("30022", 5593)],
    &[("30023", 9720)],
    &[("31013", 7023)],
    &[("31033", 8752)],
];
const FURNITURE_RATES: [u64; 9] = [110, 112, 92, 134, 134, 134, 238, 237, 239];

pub(crate) fn roll_drops(
    package: &Package,
    stage: &str,
    battle_id: &str,
    rank: i64,
) -> Option<(Vec<RewardBundle>, Vec<RewardBundle>)> {
    if rank != COMPLETE_STATE {
        return None;
    }
    let index = stage
        .strip_prefix("act53side_")?
        .parse::<usize>()
        .ok()?
        .checked_sub(1)?;
    let furniture_rate = *FURNITURE_RATES.get(index)?;
    let random = |slot| seeded_stage_drop(battle_id, stage, slot);
    let material = |(slot, (item, rate)): (usize, (&str, u64))| {
        let count = rate / 10_000 + u64::from(random(slot) % 10_000 < rate % 10_000);
        (count > 0).then(|| RewardBundle::new(item, count as i64, "MATERIAL"))
    };
    let materials = if let Some(rates) = EARLY_RATES.get(index) {
        EARLY_ITEMS
            .into_iter()
            .zip(*rates)
            .enumerate()
            .filter_map(material)
            .collect()
    } else {
        LATE_RATES[index - EARLY_RATES.len()]
            .iter()
            .copied()
            .enumerate()
            .filter_map(material)
            .collect()
    };
    let furniture = (random(6) % 10_000 < furniture_rate)
        .then(|| lucky_furniture(package, random(7)))
        .flatten()
        .into_iter()
        .collect();
    Some((materials, furniture))
}

fn lucky_furniture(package: &Package, sample: u64) -> Option<RewardBundle> {
    let themes = package
        .root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)?
        .table("CustomData")?
        .list("Themes")?;
    let theme = (0..themes.len())
        .filter_map(|index| themes.table(index))
        .find(|theme| theme.str("Key") == Some("furni_set_teaCanteen"))?;
    let pool = theme.table("Value")?.list("Furnitures")?;
    let index = sample.checked_rem(pool.len() as u64)? as usize;
    Some(RewardBundle::new(pool.str(index)?, 1, "FURN"))
}
