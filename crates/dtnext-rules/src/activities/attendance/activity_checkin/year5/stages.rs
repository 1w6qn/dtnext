use dtnext_data::{Package, Record};

use dtnext_rules_core::activity::tables::timely_token;
use dtnext_rules_core::stage::{NativeDropGroups, StandardBattleStage, STAGE_TABLE};
use super::{active, COIN_ID, ZONE_ID};

const DROP_GROUP: &str = "reDrop_act1mainss";

pub(crate) fn temporary_drops<'a>(
    package: &'a Package,
    stage_id: &str,
    now: i64,
) -> Option<Record<'a>> {
    if !active(package, now)
        || package
            .stage(stage_id)?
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

pub(crate) fn configure_tokens(stage: &mut StandardBattleStage, record: Record<'_>) {
    // PRTS「慈悲灯塔」首通合计 2560。各环境独立领取，绝境作战没有常规代币。
    let first = match record.enum_name("StageType", dtnext_data::enums::STAGE_TYPE) {
        Some("MAIN") => 60,
        Some("SUB") => 100,
        _ => return,
    };
    for reward in stage.first_rewards.iter_mut().filter(|item| item.id == COIN_ID && item.count == 0) {
        reward.count = first;
    }
    stage.drop_entries.retain(|entry| entry.item_id != COIN_ID);
}

pub(crate) fn repeat_tokens(package: &Package, stage: &StandardBattleStage) -> bool {
    matches!(stage.complete_drops, NativeDropGroups::Absent)
        && timely_token(package, DROP_GROUP, &stage.stage_id, COIN_ID)
}
