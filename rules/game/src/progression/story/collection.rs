pub mod legacy;

use crate::activities::shared::favor;
use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
pub(crate) use dtnext_rules_core::activity::story_collection::entered;
pub use dtnext_rules_core::activity::story_collection::stage_belongs;
use dtnext_rules_core::activity::story_collection::{
    detail_rows, legacy_detail, modern_basic, stage_activity, stage_gate, wallet, LEGACY_IDS, TYPE,
};
use dtnext_rules_core::activity::tables::timely_token;
use dtnext_rules_core::activity::window::ActivityPeriod;
use dtnext_rules_core::stage::{
    rank_passed, resolve_stage, stage_conditions_satisfied, COMPLETE_STATE, STAGE_TABLE,
};

const DISPLAY_TYPE: &str = "enum__Torappu_ActivityDisplayType";

fn reward_window(package: &Package, id: &str) -> Option<std::ops::RangeInclusive<i64>> {
    let basic = package.activity_info(id)?;
    if package.enum_name(DISPLAY_TYPE, basic.i64("DisplayType")?) != Some(TYPE) {
        return None;
    }
    ActivityPeriod::Claim.positive_range(basic)
}

pub(crate) fn reward_open(package: &Package, id: &str, now: i64) -> bool {
    reward_window(package, id).is_some_and(|window| window.contains(&now))
}

pub fn has_open_rewards(package: &Package, now: i64) -> bool {
    struct RewardWindows(Vec<std::ops::RangeInclusive<i64>>);
    let windows = package.cached_projection(|| {
        let ids = LEGACY_IDS.into_iter().chain(detail_rows(package).filter_map(|row| row.str("Key")));
        RewardWindows(ids.filter_map(|id| reward_window(package, id)).collect())
    });
    windows.0.iter().any(|window| window.contains(&now))
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    legacy::refresh(state, package, now)?;
    if !entered(state) {
        return Ok(());
    }
    for row in detail_rows(package) {
        let Some(id) = row.str("Key") else { continue };
        let basic = some_or!(modern_basic(package, id), continue);
        if !ActivityPeriod::Claim.contains_with_positive_start(basic, now) {
            continue;
        }
        let playing = ActivityPeriod::Play.contains_with_positive_start(basic, now);
        if let (Some(shop), Some(data)) = (basic.str("TemplateShopId"), row.table("Value")) {
            if let Some(token) = data.str("TokenItemId") {
                wallet(id, shop, token).credit(state, 0)?;
                let path = ["activity", TYPE, id, "favorList"];
                let favor = json!(if playing { favor::roster(id, data, now)? } else { Vec::new() });
                if state.get(&path).as_ref() != Some(&favor) {
                    state.set_value(&path, favor)?;
                }
            }
        }
        if playing {
            seed_stages(state, package, id, now)?;
        }
    }
    Ok(())
}

pub(crate) fn seed_stages(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    now: i64,
) -> RuleResult {
    let prefix = format!("{id}_");
    for stage_id in package
        .keys(STAGE_TABLE, "Stages")
        .into_iter()
        .flatten()
        .filter(|stage| stage.starts_with(&prefix))
    {
        let path = ["dungeon", "stages", stage_id.as_str()];
        if !state.contains(&path)
            && stage_gate(package, &stage_id, now) == Some(true)
            && resolve_stage(package, &stage_id).is_some_and(|stage| {
                stage_conditions_satisfied(state, &stage.unlock_conditions)
            })
        {
            state.seed_dungeon_stage(&stage_id)?;
        }
    }
    Ok(())
}

fn playing_collections(package: &Package, now: i64) -> impl Iterator<Item = (&str, Record<'_>)> {
    let legacy = LEGACY_IDS.into_iter().filter_map(move |id| {
        let basic = package.activity_info(id)?;
        if !ActivityPeriod::Play.contains_with_positive_start(basic, now) {
            return None;
        }
        Some((basic.str("Id")?, legacy_detail(package, id)?))
    });
    let modern = detail_rows(package).filter_map(move |row| {
        let id = row.str("Key")?;
        if !ActivityPeriod::Play.contains_with_positive_start(modern_basic(package, id)?, now) {
            return None;
        }
        Some((id, row.table("Value")?))
    });
    legacy.chain(modern)
}

fn grant_token(round: DropRound<'_>, drops: &mut Drops, id: &str, token: &str) -> bool {
    let DropRound { package, stage, rank, ap_charged, .. } = round;
    let own_stage = stage_activity(&stage.stage_id) == Some(id);
    let eligible = if own_stage {
        stage.drop_entries.iter().any(|entry| entry.item_id == token && entry.drop_type == 3)
    } else {
        timely_token(package, &format!("exDrop_{id}"), &stage.stage_id, token)
    };
    drops.unusual.retain(|reward| reward.id != token);
    drops.additional.retain(|reward| reward.id != token);
    let count = if rank == COMPLETE_STATE { ap_charged } else { ap_charged / 2 };
    if !eligible || count <= 0 {
        return own_stage;
    }
    let rewards = if own_stage { &mut drops.unusual } else { &mut drops.additional };
    rewards.push(RewardBundle::new(token, count, "ACTIVITY_ITEM"));
    true
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) -> bool {
    let DropRound { package, started_at, rank, .. } = round;
    if !rank_passed(rank) {
        return false;
    }
    let mut changed = false;
    for (id, data) in playing_collections(package, started_at) {
        let token = if LEGACY_IDS.contains(&id) {
            data.table("TokenItem").and_then(|item| item.str("Id"))
        } else {
            data.str("TokenItemId")
        };
        if let Some(token) = token {
            changed |= grant_token(round, drops, id, token);
        }
    }
    changed
}

pub(crate) fn battle_favor<'a>(
    package: Option<&'a Package>,
    now: i64,
    stage: &str,
) -> RuleResult<Vec<&'a str>> {
    let package = some_or!(package, return Ok(Vec::new()));
    if package.stage(stage).is_none() {
        return Ok(Vec::new());
    }
    let mut boosted = Vec::new();
    for (id, data) in playing_collections(package, now) {
        boosted.extend(favor::roster(id, data, now)?);
    }
    Ok(boosted)
}
