use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::RuleError;
use crate::battle::COMPLETE_STATE;
use crate::grant::RewardBundle;

use super::content::{ORIGINAL, RERUN, TYPE, active_id};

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

pub(crate) fn original_zone_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    if !stage.starts_with("act29side_") || active_id(package, now)? != ORIGINAL {
        return None;
    }
    let zone = package
        .record("stage_table", "Stages", stage)?
        .str("ZoneId")?;
    let suffix = zone.strip_prefix("act29sre_")?;
    let original_zone = format!("act29side_{suffix}");
    let range = package.record("zone_table", "ZoneValidInfo", &original_zone)?;
    Some(now >= range.i64("StartTs")?)
}

pub(crate) fn adjust_stage_drops(
    package: &Package,
    now: i64,
    stage: &crate::battle::StandardBattleStage,
    victory: i64,
    battle_id: &str,
    first: &mut Vec<RewardBundle>,
    normal: &mut Vec<RewardBundle>,
    additional: &mut Vec<RewardBundle>,
) {
    if !stage.stage_id.starts_with("act29side_") {
        return;
    }
    let active = active_id(package, now);
    let name = stage
        .stage_id
        .strip_prefix("act29side_")
        .unwrap_or_default();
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
                    "10" | "s05" => 100,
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
    let Some(entries) = package
        .record("activity_table", "StageRewardsData", active)
        .and_then(|row| row.list("StageRewardsDict"))
        .and_then(|rows| {
            (0..rows.len())
                .filter_map(|i| rows.table(i))
                .find(|entry| entry.str("Key") == Some(stage.stage_id.as_str()))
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
            let (edition, base) = original_item(id);
            edition == active && FRAGMENTS.contains(&base)
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.is_empty() {
        return;
    }
    let mut seed = battle_id
        .bytes()
        .chain(stage.stage_id.bytes())
        .fold(0xdecf28fe6c87a351_u64, |seed, byte| {
            (seed ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
    // CHARM_DROP 只列候选，活动表未提供官服概率。私服按关卡理智设概率，命中后等权选一种。
    let chance = (stage.ap_cost * 4 + 10).clamp(0, 100) as u64;
    if crate::random::next_u64(&mut seed) % 100 < chance {
        let index = (crate::random::next_u64(&mut seed) % ids.len() as u64) as usize;
        additional.push(RewardBundle::new(ids[index], 1, "ACTIVITY_ITEM"));
    }
}
