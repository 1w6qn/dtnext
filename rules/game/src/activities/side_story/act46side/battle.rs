use crate::battle::activity::{DropRound, Drops};
pub(crate) use dtnext_rules_core::activity::main_entry_cleared as entry_unlocked;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::tables::ACTIVITY_TABLE;

use super::{edition_at, FAVOR_CHARACTERS};
use crate::template_trap::{TrapUnlock, unlock_traps, valid_template_squad};

pub const RETRO: &str = "permanent_sidestory_35_Ratracing_Our_Steps";
pub const TRAP_DOMAIN: &str = "template_trap_46side";
use dtnext_rules_core::activity::act46side::STAGE_PREFIX;
const TRAP_UNLOCKS: [(&str, &str); 3] = [
    ("act46side_trap_unlock_1", "act46side_02"),
    ("act46side_trap_unlock_2", "act46side_04"),
    ("act46side_trap_unlock_3", "act46side_07"),
];

pub(super) fn archive(package: &Package, now: i64) -> Option<Record<'_>> {
    package
        .retro_activity(RETRO)
        .filter(|row| {
            row.i64("StartTime")
                .is_some_and(|start| start > 0 && now >= start)
        })
}

crate::activities::shared::side_story::story_stages! {
    STAGE_PREFIX, RETRO;
    active: |pkg, now| edition_at(pkg, now, false),
    entries: ["act46side_st01", "act46side_ex01", "act46side_s01"],
    favor: FAVOR_CHARACTERS,
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    drops.authored_edition_currency(round, STAGE_PREFIX, super::currency::CURRENCIES, || {
        edition_at(round.package, round.started_at, false)
    });
}

fn trap_config<'a>(state: &mut PlayerState, package: &'a Package, now: i64) -> Option<Record<'a>> {
    if !entry_unlocked(state) {
        return None;
    }
    let domain = if let Some(edition) = edition_at(package, now, false) {
        package
            .activity_info(edition)?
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
        .is_some_and(|config| valid_template_squad(state, config, TRAP_DOMAIN, squad))
}
