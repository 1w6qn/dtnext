use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_state;
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::tables::{
    ACTIVITY_BASIC_INFO, ACTIVITY_TABLE, RETRO_ACT_LIST, RETRO_STAGE_LIST, RETRO_TABLE,
};

use super::{edition_at, FAVOR_CHARACTERS, MAIN_ENTRY, ORIGINAL, RERUN};
use crate::activities::shared::sidestory::battle as side_battle;
use crate::activities::shared::sidestory::{self, stage_cleared as cleared};
use crate::act32side::TrapUnlock;
use dtnext_rules_core::stage::StandardBattleStage;
use crate::template_trap::{unlock_traps, valid_template_squad};

pub const RETRO: &str = "permanent_sidestory_35_Ratracing_Our_Steps";
pub const TRAP_DOMAIN: &str = "template_trap_46side";
use dtnext_rules_core::activity::act46side::STAGE_PREFIX;
const DOMAIN: &[&str] = &["templateTrap", "domains", TRAP_DOMAIN];
const TRAP_UNLOCKS: [(&str, &str); 3] = [
    ("act46side_trap_unlock_1", "act46side_02"),
    ("act46side_trap_unlock_2", "act46side_04"),
    ("act46side_trap_unlock_3", "act46side_07"),
];

pub(crate) fn entry_unlocked(state: &mut PlayerState) -> bool {
    cleared(state, MAIN_ENTRY)
}

pub(super) fn archive(package: &Package, now: i64) -> Option<Record<'_>> {
    package
        .record(RETRO_TABLE, RETRO_ACT_LIST, RETRO)
        .filter(|row| {
            row.i64("StartTime")
                .is_some_and(|start| start > 0 && now >= start)
        })
}

pub(crate) fn carry_archive_unlock(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let path = ["retro", "block", RETRO, "open"];
    if archive(package, now).is_none() || !entry_unlocked(state) || retro::block_open(state, RETRO) {
        return Ok(());
    }
    let participated = state
        .object_keys(&["dungeon", "stages"])
        .unwrap_or_default()
        .iter()
        .filter(|id| stage_belongs(id))
        .any(|id| {
            stage_state(state, id) >= 1
                && package.record(RETRO_TABLE, RETRO_STAGE_LIST, id).is_some()
        });
    if participated {
        state.set_value(&["retro", "block", RETRO, "locked"], json!(false))?;
        state.set_value(&path, json!(true))?;
    }
    Ok(())
}

crate::activities::shared::sidestory::story_stages! {
    STAGE_PREFIX, [ORIGINAL, RERUN], sidestory::Archive::TimedStage(RETRO);
    active: |pkg, now| edition_at(pkg, now, false),
    entered: entry_unlocked,
    allowed: |state, _, archived| !archived || retro::block_open(state, RETRO),
    entries: ["act46side_st01", "act46side_ex01", "act46side_s01"],
    favor: FAVOR_CHARACTERS,
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    STAGES.is_retro(package, stage, now)
}

pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
    if stage_belongs(&stage.stage_id) {
        if let Some((edition, suffix)) =
            edition_at(package, now, false).zip(sidestory::edition_suffix(&stage.zone_id, ORIGINAL, RERUN))
        {
            stage.zone_id = format!("{edition}{suffix}");
        }
    }
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    let Some((suffix, _, coin)) = drops.edition_currency(
        &stage.stage_id, STAGE_PREFIX, super::currency::CURRENCIES,
        || edition_at(package, started_at, false),
    ) else { return };
    // 两期关卡的探测器数量见 PRTS，内容包的 DisplayDetailRewards 仅存掉落种类。
    let count = some_or!(side_battle::first_clear_10(suffix).or_else(|| (suffix == "s05").then_some(100)), return);
    drops.first.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    if matches!(
        suffix,
        "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08" | "09"
    ) && rank >= 2
    {
        drops.normal.push(side_battle::ap_currency(coin, stage.ap_cost, rank));
    }
}

fn trap_config<'a>(state: &mut PlayerState, package: &'a Package, now: i64) -> Option<Record<'a>> {
    if !entry_unlocked(state) {
        return None;
    }
    let domain = if let Some(edition) = edition_at(package, now, false) {
        package
            .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, edition)?
            .str("TrapDomainId")?
    } else {
        if !retro::block_open(state, RETRO) {
            return None;
        }
        archive(package, now)?.str("TrapDomainId")?
    };
    (domain == TRAP_DOMAIN).then_some(())?;
    package.record(ACTIVITY_TABLE, "ActivityTraps", domain)
}

pub(crate) fn refresh_traps(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> RuleResult<Vec<TrapUnlock>> {
    let config = some_or!(trap_config(state, package, now), return Ok(Vec::new()));
    unlock_traps(state, package, TRAP_DOMAIN, &TRAP_UNLOCKS, Some(config), "积雪清理系统装备存档结构无效")
}

pub(crate) fn record_trap_clear(
    state: &mut PlayerState,
    package: &Package,
    started_at: i64,
    stage: &str,
) -> RuleResult<Vec<TrapUnlock>> {
    if TRAP_UNLOCKS.iter().any(|&(_, unlock_stage)| stage == unlock_stage) {
        return refresh_traps(state, package, started_at);
    }
    Ok(Vec::new())
}

pub(crate) fn valid_trap_squad(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    squad: &[String],
) -> bool {
    trap_config(state, package, now)
        .is_some_and(|config| valid_template_squad(state, config, DOMAIN, squad))
}
