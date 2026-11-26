use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;

use super::{playing, stage_belongs, unlocked, TrapUnlock, COIN, FAVOR, ID, TYPE};
use crate::battle::{
    default_stage_state, resolve_stage_at, stage_conditions_satisfied, StandardBattleStage,
    COMPLETE_STATE,
};
use crate::grant::RewardBundle;
use crate::RuleError;

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage)
        && playing(package, now)
        && package
            .record("stage_table", "StageValidInfo", stage)
            .is_some_and(|row| {
                matches!((row.i64("StartTs"), row.i64("EndTs")),
                    (Some(start), Some(end)) if (start..=end).contains(&now))
            })
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    FAVOR.contains(&char_id) && stage_open(package, stage, started_at)
}

pub(super) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    if !playing(package, now) || !unlocked(state) {
        return Ok(());
    }
    for id in ["act32side_st01", "act32side_ex01", "act32side_mo01"] {
        let path = ["dungeon", "stages", id];
        if state.contains(&path) || !stage_open(package, id, now) {
            continue;
        }
        if let Some(stage) = resolve_stage_at(package, id, now) {
            if stage_conditions_satisfied(state, &stage.unlock_conditions) {
                state.set_value(&path, default_stage_state(id))?;
            }
        }
    }
    Ok(())
}

fn detail(package: &Package) -> Option<Record<'_>> {
    let rows = package
        .root_record("activity_table", "clz_Torappu_ActivityTable")?
        .table("Activity")?
        .list("TypeAct9d0Data")?;
    (0..rows.len())
        .filter_map(|index| rows.table(index))
        .find(|row| row.str("Key") == Some(ID))?
        .table("Value")
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(name) = stage.stage_id.strip_prefix("act32side_") else {
        return;
    };
    let active = stage_open(package, &stage.stage_id, started_at);
    // 内容包的 DisplayDetailRewards 只有掉落标记，数量取自 2024 年首开关卡表。
    let first_count = match name {
        "01" | "02" | "ex01" | "ex02" => 40,
        "03" | "04" | "05" | "ex03" | "ex04" => 50,
        "06" | "07" | "08" | "ex05" | "ex06" => 60,
        "ex07" => 80,
        "ex08" => 100,
        "mo01" => 200,
        _ => 0,
    };
    first.retain_mut(|reward| {
        if reward.id != COIN {
            return true;
        }
        reward.count = first_count;
        active && reward.count > 0
    });
    normal.retain_mut(|reward| {
        if reward.id != COIN {
            return true;
        }
        reward.count = stage.ap_cost;
        active && rank == COMPLETE_STATE && reward.count > 0
    });
}

pub(crate) fn material_count(stage: &str, item: &str, roll: u64) -> Option<i64> {
    let rates: &[(&str, u64)] = match stage.strip_prefix("act32side_")? {
        "01" => &[
            ("30011", 6253),
            ("30021", 4134),
            ("30031", 4149),
            ("30041", 3324),
            ("30051", 3321),
            ("30061", 2499),
        ],
        "02" => &[
            ("30011", 6242),
            ("30021", 4179),
            ("30031", 4171),
            ("30041", 3347),
            ("30051", 3335),
            ("30061", 2440),
        ],
        "03" => &[("30012", 8323), ("30052", 8882)],
        "04" => &[("30022", 5577), ("30032", 11145)],
        "05" => &[("30042", 4441), ("30062", 6718)],
        "06" => &[("30033", 9715)],
        "07" => &[("31023", 8329)],
        "08" => &[("30063", 5826)],
        _ => return None,
    };
    // 企鹅物流国服首开三星单项均值（万分位），用相邻两个整数件数拟合。
    let (_, rate) = rates.iter().find(|(id, _)| *id == item)?;
    Some((rate / 10_000) as i64 + i64::from(roll % 10_000 < rate % 10_000))
}

pub(crate) fn record_campaign(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
    kills: i64,
) -> Result<(), RuleError> {
    if !stage_open(package, stage, started_at) {
        return Ok(());
    }
    let Some(constants) = detail(package).and_then(|row| row.table("ConstData")) else {
        return Ok(());
    };
    if constants.str("CampaignStageId") != Some(stage)
        || !constants
            .i64("CampaignEnemyCnt")
            .is_some_and(|limit| (1..=limit).contains(&kills))
    {
        return Ok(());
    }
    let path = ["activity", TYPE, ID, "campaignCnt"];
    if kills > state.get_i64(&path).unwrap_or_default() {
        state.set_i64(&path, kills)?;
    }
    Ok(())
}

pub(crate) fn record_clear(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
    rank: i64,
) -> Result<Vec<TrapUnlock>, RuleError> {
    if !stage_open(package, stage, started_at) {
        return Ok(Vec::new());
    }
    crate::mission::record_act32side_battle(state, package, started_at, stage, rank)?;
    super::refresh_traps(state, package, started_at)
}
