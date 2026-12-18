use dtnext_data::{Package, Record};

use dtnext_rules_core::stage::STAGE_TABLE;
use super::super::dict_value;
use super::{active, COIN_ID, ZONE_ID};

const DROP_GROUP: &str = "reDrop_act1mainss";
const SPECIAL_DROP: i64 = 3;
const FIRST_COMPLETE_DROP: i64 = 8;

pub(crate) fn temporary_drops<'a>(
    package: &'a Package,
    stage_id: &str,
    now: i64,
) -> Option<Record<'a>> {
    if !active(package, now)
        || package
            .record(STAGE_TABLE, "Stages", stage_id)?
            .str("ZoneId")
            != Some(ZONE_ID)
    {
        return None;
    }

    let schedule = package.record(STAGE_TABLE, "TimelyStageDropInfo", DROP_GROUP)?;
    let start = schedule.i64("StartTs")?;
    let end = schedule.i64("EndTs")?;
    let group = schedule.str("TimelyGroupId")?;
    if group != DROP_GROUP
        || schedule.bool("IsReplace") != Some(true)
        || !(start..=end).contains(&now)
    {
        return None;
    }

    let drops = package.record(STAGE_TABLE, "TimelyTable", group)?;
    dict_value(drops, "DropInfo", stage_id)
}

/// 返回首次三星与每次三星的代币数量。
pub(crate) fn token_rewards(drop_info: Record<'_>, ap: i64) -> (i64, i64) {
    let Some(rows) = drop_info.list("DisplayDetailRewards") else {
        return (0, 0);
    };
    let mut first_complete = false;
    let mut repeatable = false;
    for row in (0..rows.len()).filter_map(|index| rows.table(index)) {
        if row.str("Id") != Some(COIN_ID) {
            continue;
        }
        match row.i64("DropType") {
            Some(FIRST_COMPLETE_DROP) => first_complete = true,
            Some(SPECIAL_DROP) => repeatable = true,
            _ => {}
        }
    }

    // 2.7.91 内容包仅标记掉落类型，数值采用 EP14 首开活动表：
    // https://prts.wiki/w/慈悲灯塔#限时活动掉落一览表
    let first = match (first_complete, repeatable) {
        (true, true) => 60,
        (true, false) => 100,
        _ => 0,
    };
    let regular = if repeatable { ap.max(0) } else { 0 };
    (first, regular)
}
