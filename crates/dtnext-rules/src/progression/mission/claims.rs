//! 在统一的单领和批领入口分派任务，保留各接口的回滚和回执语义。

use super::*;
use common::PeriodClaim;
use dtnext_state::ObjectStamp;

/// 同一次实际发货同时生成 ItemBundle 汇总与 RewardItemModel 明细。
/// CHAR 的每次获取有独立 charGet，不先走通用发货再补造结果，也不合并丢掉重复获取明细。
pub(super) fn grant_mission_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    rewards: &[RewardBundle],
    out: &mut MissionOutcome,
    source_type: &str,
) -> Result<(), RuleError> {
    let granted = rewards::grant_rewards(state, pkg, now, rewards, source_type)?;
    collection::claim_automatic_milestones(state, pkg, now, &granted.items, out)?;
    merge_items(&mut out.items, granted.items);
    out.reward_items.extend(granted.reward_items);
    Ok(())
}

fn confirm_one(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
    period_claim: PeriodClaim,
) -> Result<(), RuleError> {
    if mission_id.starts_with("newguide_") {
        return guide_v3::confirm(state, pkg, now, mission_id, out);
    }
    if mission_id.starts_with("1vautochessActivity_") {
        let granted = crate::autochess_verify1::progression::confirm_missions(
            state, pkg, now, ActivityClaim::Single(mission_id),
        )?;
        merge_items(&mut out.items, granted.items);
        out.reward_items.extend(granted.reward_items);
        out.changed |= granted.changed;
        return Ok(());
    }
    let Some(meta) = load_mission(pkg, mission_id) else {
        return confirm_data_only_mission(state, pkg, now, mission_id, out);
    };
    if let Some(activity_id) = mainss::permanent_activity(pkg, &meta) {
        if !mainss::prepare_permanent_claim(state, pkg, &meta, activity_id, now, &mut out.changed)? {
            return Ok(());
        }
    }
    match common::claim_reward(state, pkg, now, &meta) {
        Some(common::ClaimReward::Standard) => {
            common::confirm_standard(state, pkg, now, meta, out, period_claim, &RULES)
        }
        Some(common::ClaimReward::Special { recipient, amount }) => {
            let mut remaining = crate::special_operator::gain_exp(state, pkg, now, &recipient, amount)?;
            if remaining <= 0 {
                return Ok(());
            }
            // 达到当前精英阶段上限时，按表内顺序分配实际到账的经验。
            for reward in meta.rewards.iter().filter(|r| r.item_type == "SO_CHAR_EXP" && r.count > 0) {
                let count = reward.count.min(remaining);
                merge_items(&mut out.items, vec![GrantedItem {
                    id: reward.id.clone(), count, ty: reward.item_type.clone(),
                }]);
                out.reward_items.push(json!({"id":reward.id,"count":count,"type":reward.item_type}));
                remaining -= count;
                if remaining == 0 {
                    break;
                }
            }
            mark_claimed(state, &meta.ty, &meta.id)?;
            out.changed = true;
            Ok(())
        }
        None => Ok(()),
    }
}

/// 单领周期任务只增加点数；实际档位奖励由 exchangeMissionRewards 兑换。
pub fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    confirm_one(state, pkg, now, mission_id, &mut out, PeriodClaim::PointsOnly)?;
    Ok(out)
}

/// 任务和任务组逐项提交，失败时同时丢弃该项的状态和发奖回执。
fn claim_batch_item(
    state: &mut PlayerState,
    out: &mut MissionOutcome,
    claim: impl FnOnce(&mut PlayerState) -> Result<MissionOutcome, RuleError>,
) -> Result<(), RuleError> {
    let mut prepared = state.fork();
    let item = claim(&mut prepared)?;
    if item.changed {
        *state = prepared;
        out.changed = true;
    }
    merge_items(&mut out.items, item.items);
    out.reward_items.extend(item.reward_items);
    Ok(())
}

pub fn confirm_mission_list(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        let result = claim_batch_item(state, &mut out, |prepared| {
            let mut item = MissionOutcome::default();
            confirm_one(prepared, pkg, now, mission_id, &mut item, PeriodClaim::ExchangeTiers)?;
            Ok(item)
        });
        if let Err(err) = result {
            tracing::warn!(mission = %mission_id, error = %err, "confirmMissionList: discard failed mission");
        }
    }
    Ok(out)
}

/// /mission/autoConfirmMissions（按类型遍历存档任务）。
pub fn auto_confirm_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_type: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if mission_type.is_empty() {
        return Ok(out);
    }
    if mission_type == guide_v3::BUCKET {
        guide_v3::refresh(state, pkg, now)?;
    }
    let buckets: &[&str] = if mission_type == "MAIN" {
        &["MAIN", "SUB"]
    } else {
        std::slice::from_ref(&mission_type)
    };
    let mut snapshots: Vec<_> = buckets.iter()
        .map(|&bucket| (bucket, None::<ObjectStamp>, Vec::<Arc<str>>::new()))
        .collect();
    // 每轮仍核对存档中的实时资格：发奖、组完成和播种都可能改变图外的任务。
    // 只缓存未改变任务桶的有序键，不缓存资格，也不把本桶的新条目提前进本轮。
    loop {
        let mut claimed = false;
        for (bucket, stamp, ids) in &mut snapshots {
            let path = ["mission", "missions", *bucket];
            let current = state.object_stamp(&path);
            if !matches!((&*stamp, &current), (Some(old), Some(new)) if old.matches(new)) {
                ids.clear();
                if let Some(rows) = state.object_rows(&path) {
                    ids.extend(rows.map(|(id, _)| Arc::clone(id)));
                    ids.sort_unstable();
                }
                *stamp = current;
            }
            for mission_id in ids.iter() {
                if state_of(state, bucket, mission_id) != MISSION_STATE_ACTIVE {
                    continue;
                }
                confirm_one(state, pkg, now, mission_id, &mut out, PeriodClaim::ExchangeTiers)?;
                claimed |= state_of(state, bucket, mission_id) == MISSION_STATE_CLAIMED;
            }
        }
        if !claimed {
            return Ok(out);
        }
    }
}

/// /mission/confirmMissionGroup。
pub fn confirm_mission_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
) -> Result<MissionOutcome, RuleError> {
    if group_id == mission_only::ID {
        return mission_only::confirm_group(state, pkg, now);
    }
    common::confirm_group(state, pkg, now, group_id, &RULES)
}

/// 官服抓包 R-1786877191677-0085 中，`confirmMultiGroupMissionList` 传入 `missionIds`。
/// 兼容组奖励复用实际发货生成的 RewardItemModel，不重复发放或重建 charGet。
pub fn confirm_multi_group_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
    group_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = confirm_mission_list(state, pkg, now, mission_ids)?;
    for group_id in group_ids {
        let result = claim_batch_item(state, &mut out, |prepared| {
            confirm_mission_group(prepared, pkg, now, group_id)
        });
        if let Err(err) = result {
            tracing::warn!(group = %group_id, error = %err, "confirmMultiGroupMissionList: discard failed group");
        }
    }
    Ok(out)
}

/// /mission/exchangeMissionRewards。
pub fn exchange_mission_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
) -> Result<MissionOutcome, RuleError> {
    common::exchange_rewards(state, pkg, now, reward_id, &RULES)
}
