use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use super::{playing, stage_belongs, unlocked, TrapUnlock, COIN, FAVOR, ID, TYPE};
use crate::activities::shared::sidestory;

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage) && playing(package, now) && sidestory::stage_valid(package, stage, now)
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    sidestory::battle::stage_favor_bonus(&FAVOR, char_id, || {
        stage_open(package, stage, started_at)
    })
}

pub(super) fn seed_stage_entries(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if !playing(package, now) || !unlocked(state) {
        return Ok(());
    }
    sidestory::seed_stage_entries(
        state,
        package,
        now,
        ["act32side_st01", "act32side_ex01", "act32side_mo01"],
        |_, id| stage_open(package, id, now),
    )
}

fn detail(package: &Package) -> Option<Record<'_>> {
    crate::activities::shared::tables::first_detail(package, "TypeAct9d0Data", ID)
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    Drops { first, normal, .. }: &mut Drops,
) {
    if !stage_belongs(&stage.stage_id) {
        return;
    }
    sidestory::battle::clear_currency(first, normal, |item| item == COIN);
    if stage_open(package, &stage.stage_id, started_at) {
        crate::act9d0::append_coin_drops(first, normal, package, ID, &stage.stage_id, rank, COIN, "ACTIVITY_ITEM");
    }
}

pub(crate) fn record_campaign(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    started_at: i64,
    kills: i64,
) -> RuleResult {
    if !stage_open(package, stage, started_at) {
        return Ok(());
    }
    let constants = some_or!(detail(package).and_then(|row| row.table("ConstData")), return Ok(()));
    if constants.str("CampaignStageId") != Some(stage)
        || !constants
            .i64("CampaignEnemyCnt")
            .is_some_and(|limit| (1..=limit).contains(&kills))
    {
        return Ok(());
    }
    let path = ["activity", TYPE, ID, "campaignCnt"];
    if kills > state.get_i64_or_zero(&path) {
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
) -> RuleResult<Vec<TrapUnlock>> {
    if !stage_open(package, stage, started_at) {
        return Ok(Vec::new());
    }
    crate::activities::missions::stage_records::record_clear(state, package, started_at, stage, rank)?;
    super::refresh_traps(state, package, started_at)
}
