use dtnext_data::Package;
use dtnext_state::PlayerState;

use super::{content, edition_at, entry_unlocked, shop_currency, ORIGINAL, RERUN, RETRO};
use crate::battle::{self, StandardBattleStage};
use crate::{RewardBundle, RuleError};

const STAGE_PREFIX: &str = "act38side_";
pub(super) const TRUST_BONUS: [&str; 4] = [
    "char_1038_whitw2",
    "char_4026_vulpis",
    "char_1502_crosly",
    "char_4155_talr",
];

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with(STAGE_PREFIX)
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage)
        && edition_at(package, now, false).is_none()
        && package
            .record("retro_table", "RetroActList", RETRO)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
        && package.record("retro_table", "StageList", stage).is_some()
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage) {
        return None;
    }
    let Some(edition) = edition_at(package, now, false) else {
        return Some(retro_stage(package, stage, now));
    };
    Some(
        package
            .record("stage_table", "Stages", stage)
            .and_then(|row| row.str("ZoneId"))
            .and_then(zone_suffix)
            .and_then(|suffix| {
                package.record("zone_table", "ZoneValidInfo", &format!("{edition}{suffix}"))
            })
            .is_some_and(|zone| {
                matches!((zone.i64("StartTs"), zone.i64("EndTs")),
                (Some(start), Some(end)) if (start..=end).contains(&now))
            }),
    )
}

fn zone_suffix(zone: &str) -> Option<&str> {
    zone.strip_prefix(ORIGINAL)
        .or_else(|| zone.strip_prefix(RERUN))
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    !stage_belongs(stage)
        || (entry_unlocked(state)
            && (!retro_stage(package, stage, now)
                || crate::retro::flag(state, &["retro", "block", RETRO, "open"])))
}

pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for stage in [
        "act38side_st01",
        "act38side_ex01",
        "act38side_s01",
        "act38side_sp01",
    ] {
        let path = ["dungeon", "stages", stage];
        if !state.contains(&path)
            && stage_open(package, stage, now) == Some(true)
            && player_stage_open(state, package, stage, now)
            && battle::resolve_stage_at(package, stage, now).is_some_and(|stage| {
                battle::stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.set_value(&path, battle::default_stage_state(stage))?;
        }
    }
    Ok(())
}

pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
    if stage_belongs(&stage.stage_id) && edition_at(package, now, false) == Some(ORIGINAL) {
        if let Some(suffix) = zone_suffix(&stage.zone_id) {
            stage.zone_id = format!("{ORIGINAL}{suffix}");
        }
    }
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    stage_belongs(stage)
        && TRUST_BONUS.contains(&char_id)
        && edition_at(package, started_at, false).is_some()
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
) {
    let Some(suffix) = stage.stage_id.strip_prefix(STAGE_PREFIX) else {
        return;
    };
    first.retain(|reward| !content::is_currency(&reward.id));
    normal.retain(|reward| !content::is_currency(&reward.id));
    let Some((_, coin)) = edition_at(package, started_at, false).and_then(shop_currency) else {
        return;
    };
    // 内容包的 DisplayDetailRewards 未记录数量，两期 PRTS 关卡表的首通数相同。
    let first_count = match suffix {
        "01" | "02" | "03" => 40,
        "04" | "05" => 50,
        "ex01" | "ex02" | "s01" | "s02" | "sp01" => 60,
        "06" | "07" | "ex03" | "ex04" | "ex05" | "ex06" | "s03" | "s04" | "sp02" => 80,
        "08" | "09" | "10" | "ex07" | "ex08" | "s05" | "sp03" => 100,
        _ => return,
    };
    first.push(RewardBundle::new(coin, first_count, "ACTIVITY_ITEM"));
    if suffix.len() == 2 && rank >= 2 {
        let base = if suffix == "06" { 12 } else { stage.ap_cost };
        let count = if rank >= battle::COMPLETE_STATE {
            base
        } else {
            base / 2
        };
        normal.push(RewardBundle::new(coin, count, "ACTIVITY_ITEM"));
    }
}
