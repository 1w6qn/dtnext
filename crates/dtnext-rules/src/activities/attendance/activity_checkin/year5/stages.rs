use dtnext_data::{Package, Record};

use dtnext_rules_core::stage::{COMPLETE_STATE, STAGE_TABLE};
use crate::activities::shared::sidestory::battle::{first_item, fixed_item};
use super::{active, COIN_ID, ZONE_ID};

const DROP_GROUP: &str = "reDrop_act1mainss";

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
    drops.dict_record("DropInfo", stage_id)
}

pub(crate) fn token_rewards(package: &Package, drop_info: Record<'_>) -> (i64, i64) {
    // 展示栏中的代币没有数量；只使用原包实际标出的奖励。
    let count = |item: Option<dtnext_rules_core::reward::RewardBundle>| {
        item.filter(|reward| reward.item_type == "ACTIVITY_ITEM")
            .map_or(0, |reward| reward.count)
    };
    (
        count(first_item(package, drop_info, COIN_ID)),
        count(fixed_item(package, drop_info, COMPLETE_STATE, COIN_ID)),
    )
}
