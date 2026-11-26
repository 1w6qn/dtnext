use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::battle::{
    default_stage_state, resolve_stage_at, seeded_stage_drop, stage_conditions_satisfied,
    StandardBattleStage, COMPLETE_STATE,
};
use crate::grant::RewardBundle;
use crate::RuleError;

use super::content::{active_id, FAVOR, ORIGINAL, RERUN, TYPE};

pub(crate) const RETRO: &str = "permanent_sidestory_23_Zwillingsturme_im_Herbst";
const ENTRY_STAGE: &str = "main_01-10";
const COIN: &str = "act29side_token_erin";
const FRAGMENTS: [&str; 4] = [
    "act29side_frag_1",
    "act29side_frag_2",
    "act29side_frag_3",
    "act29side_frag_4",
];

fn original_item(id: &str) -> (&str, &str) {
    id.strip_suffix("_rep_1")
        .map_or((ORIGINAL, id), |id| (RERUN, id))
}

pub(crate) fn grant_activity_item(
    state: &mut PlayerState,
    reward: &RewardBundle,
) -> Result<bool, RuleError> {
    let (activity, id) = original_item(&reward.id);
    if FRAGMENTS.contains(&id) {
        let path = ["activity", TYPE, activity, "fragmentBag", &reward.id];
        let count = state.get_i64(&path).unwrap_or(0);
        state.set_i64(&path, count.saturating_add(reward.count))?;
    } else if id == COIN {
        let shop = format!("shop_{activity}");
        let mirror = ["activity", TYPE, activity, "actCoin"];
        let balance = ["tshop", &shop, "coin"];
        let current = state
            .get_i64(&balance)
            .or_else(|| state.get_i64(&mirror))
            .unwrap_or(0);
        let next = current.saturating_add(reward.count);
        state.set_i64(&balance, next)?;
        state.set_i64(&mirror, next)?;
    } else {
        return Ok(false);
    }
    Ok(true)
}

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with("act29side_")
}

pub(crate) fn retro_stage(package: &Package, stage: &str, now: i64) -> bool {
    stage_belongs(stage)
        && active_id(package, now).is_none()
        && package
            .record("retro_table", "RetroActList", RETRO)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage_belongs(stage) {
        return None;
    }
    let Some(edition) = active_id(package, now) else {
        return Some(retro_stage(package, stage, now));
    };
    let open = package
        .record("stage_table", "Stages", stage)
        .and_then(|row| row.str("ZoneId"))
        .and_then(|zone| {
            zone.strip_prefix(RERUN)
                .or_else(|| zone.strip_prefix(ORIGINAL))
        })
        .and_then(|suffix| {
            package.record("zone_table", "ZoneValidInfo", &format!("{edition}{suffix}"))
        })
        .is_some_and(|row| {
            matches!((row.i64("StartTs"), row.i64("EndTs")),
                (Some(start), Some(end)) if (start..=end).contains(&now))
        });
    Some(open)
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    !stage_belongs(stage)
        || (state
            .get_i64(&["dungeon", "stages", ENTRY_STAGE, "state"])
            .unwrap_or_default()
            >= 2
            && (!retro_stage(package, stage, now)
                || crate::retro::flag(state, &["retro", "block", RETRO, "open"])))
}

pub(crate) fn seed_stage_entries(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
) -> Result<(), RuleError> {
    for id in ["act29side_st01", "act29side_ex01", "act29side_s01"] {
        let path = ["dungeon", "stages", id];
        if state.contains(&path)
            || stage_open(package, id, now) != Some(true)
            || !player_stage_open(state, package, id, now)
        {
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

pub(crate) fn favor_bonus(package: &Package, stage: &str, now: i64, char_id: &str) -> bool {
    FAVOR.contains(&char_id) && active_id(package, now).is_some() && stage_belongs(stage)
}

pub(crate) fn adjust_stage_drops(
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
    victory: i64,
    battle_id: &str,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
    additional: &mut Vec<RewardBundle>,
) {
    let Some(name) = stage.stage_id.strip_prefix("act29side_") else {
        return;
    };
    let active = active_id(package, now);
    for (first_clear, rewards) in [(true, first), (false, normal)] {
        rewards.retain_mut(|reward| {
            let (edition, base) = original_item(&reward.id);
            let fragment = FRAGMENTS.contains(&base);
            if !fragment && base != COIN {
                return true;
            }
            let Some(active) = active else { return false };
            if active != edition {
                reward.id = if active == ORIGINAL {
                    base.to_owned()
                } else {
                    format!("{base}_rep_1")
                };
            }
            if fragment {
                reward.count = 3;
            } else if first_clear {
                reward.count = match name {
                    "10" | "s03" | "s04" | "s05" => 100,
                    "s01" | "s02" => 80,
                    _ if stage.ap_cost <= 10 => 40,
                    _ if stage.ap_cost <= 15 => 60,
                    _ => 80,
                };
            } else {
                reward.count = if victory == COMPLETE_STATE {
                    stage.ap_cost
                } else {
                    0
                };
            }
            reward.count > 0
        });
    }

    let Some(active) = active.filter(|_| victory == COMPLETE_STATE) else {
        return;
    };
    roll_materials(stage, name, battle_id, normal);
    roll_fragments(
        package,
        active,
        name,
        &stage.stage_id,
        battle_id,
        additional,
    );
}

fn roll_fragments(
    package: &Package,
    edition: &str,
    name: &str,
    stage_id: &str,
    battle_id: &str,
    additional: &mut Vec<RewardBundle>,
) {
    // 国服玩家样本中每局节符总数的均值。复刻前几关样本少，沿用首开均值。
    let (guaranteed, extra) = match (edition, name) {
        (_, "01" | "02" | "03") => (1, 36),
        (_, "04" | "05" | "06") => (2, 50),
        (RERUN, "08") => (3, 44),
        (RERUN, "09") => (3, 38),
        (_, "07" | "08" | "09") => (3, 49),
        _ => return,
    };
    let Some(entries) = package
        .record("activity_table", "StageRewardsData", edition)
        .and_then(|row| row.list("StageRewardsDict"))
        .and_then(|rows| {
            (0..rows.len())
                .filter_map(|i| rows.table(i))
                .find(|entry| entry.str("Key") == Some(stage_id))
        })
        .and_then(|row| row.list("Value"))
    else {
        return;
    };
    let mut ids: Vec<_> = (0..entries.len())
        .filter_map(|i| entries.table(i))
        .filter(|entry| entry.i64("DropType") == Some(9))
        .filter_map(|entry| entry.str("Id"))
        .filter(|id| {
            let (item_edition, base) = original_item(id);
            item_edition == edition && FRAGMENTS.contains(&base)
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return;
    }
    let count = guaranteed
        + usize::from(seeded_stage_drop(battle_id, "act29side-fragment", 0) % 100 < extra);
    let mut quantities = [0; FRAGMENTS.len()];
    for roll in 1..=count {
        let index =
            (seeded_stage_drop(battle_id, "act29side-fragment", roll) % ids.len() as u64) as usize;
        quantities[index] += 1;
    }
    for (id, quantity) in ids.into_iter().zip(quantities) {
        if quantity > 0 {
            additional.push(RewardBundle::new(id, quantity, "ACTIVITY_ITEM"));
        }
    }
}

fn roll_materials(
    stage: &StandardBattleStage,
    name: &str,
    battle_id: &str,
    normal: &mut Vec<RewardBundle>,
) {
    // 以首开国服样本的掉落组合和均值拟合三星素材。每项记录 1、2、3 件的权重（百分比）。
    let rates: &[(&str, [u64; 3])] = match name {
        "01" | "02" | "03" => &[
            ("30011", [49, 1, 0]),
            ("30021", [34, 0, 0]),
            ("30031", [34, 0, 0]),
            ("30041", [28, 0, 0]),
            ("30051", [28, 0, 0]),
            ("30061", [22, 0, 0]),
        ],
        "04" => &[("30012", [0, 92, 8]), ("30042", [56, 0, 0])],
        "05" => &[("30052", [89, 11, 0]), ("30032", [69, 0, 0])],
        "06" => &[("30062", [57, 13, 0]), ("30022", [68, 0, 0])],
        "07" => &[("30043", [52, 13, 0])],
        "08" => &[("30063", [37, 10, 0])],
        "09" => &[("30073", [39, 26, 0])],
        _ => return,
    };
    normal.retain(|reward| !rates.iter().any(|(id, _)| *id == reward.id));
    for (index, &(id, weights)) in rates.iter().enumerate() {
        let Some(entry) = stage.drop_entries.iter().find(|entry| entry.item_id == id) else {
            continue;
        };
        let mut roll = seeded_stage_drop(battle_id, "act29side-material", index) % 100;
        for (quantity, weight) in weights.into_iter().enumerate() {
            if roll < weight {
                normal.push(RewardBundle::new(
                    id,
                    (quantity + 1) as i64,
                    &entry.item_type,
                ));
                break;
            }
            roll -= weight;
        }
    }
}
