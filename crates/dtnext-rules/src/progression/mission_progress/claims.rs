//! 表内任务的进度确认、后继解锁、组奖励和周期档位兑换。

use super::*;

/// 只在服务端派生可领取和过期状态，存档仍使用客户端的三个状态值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MissionStatus {
    Locked,
    InProgress,
    Claimable,
    ClaimableSpecial { recipient: String, amount: i64 },
    Claimed,
    Expired,
}

pub(crate) fn mission_status(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
) -> MissionStatus {
    use MissionStatus::*;
    if !tracking(state, pkg, meta) {
        return if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED {
            Claimed
        } else {
            Locked
        };
    }
    // 存档可能仍保留上一期的节点。任务组的领取窗口独立于奖励档位。
    match meta.ty.as_str() {
        "DAILY" if meta.mission_group != daily_mission_group(pkg, now) => return Expired,
        WEEKLY_MISSION_TYPE if !weekly_open(pkg, meta, now) => return Expired,
        SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE => {
            if !active_special_operator_weekly_ids(pkg, now).contains(&meta.id) {
                return Expired;
            }
            if !special_operator_board_unlocked(state, pkg) {
                return Locked;
            }
            let Some(recipient) = crate::special_operator::pinned_recipient(state, pkg) else {
                return Locked;
            };
            if !progress_full(state, meta) {
                return InProgress;
            }
            let amount = meta.rewards.iter()
                .filter(|reward| reward.item_type == "SO_CHAR_EXP" && reward.count > 0)
                .fold(0i64, |sum, reward| sum.saturating_add(reward.count));
            if amount == 0 || !crate::special_operator::can_gain_exp(state, pkg, &recipient) {
                return Locked;
            }
            return ClaimableSpecial { recipient, amount };
        }
        _ => {}
    }
    if progress_full(state, meta) { Claimable } else { InProgress }
}

pub(crate) enum PeriodClaim {
    PointsOnly,
    ExchangeTiers,
}

pub(crate) fn confirm_standard(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: MissionDef,
    out: &mut MissionOutcome,
    period_claim: PeriodClaim,
    rules: &MissionRules,
) -> Result<(), RuleError> {
    let (target, value) = first_progress(state, &meta).unwrap_or((1, 1));
    let target = target.max(1);
    // 官方进度只增不减：真实档已领取条目存在 value > target 的超额样本（sub_11 = 2/1、
    // guide_34 = 12/1），领取时不得把 value 拉回 target。
    write_node(
        state,
        &meta,
        MISSION_STATE_CLAIMED,
        target,
        value.max(target),
    )?;
    out.changed = true;
    let mut rewards: Vec<RewardBundle> = Vec::new();
    match meta.ty.as_str() {
        "DAILY" | "WEEKLY" => {
            let is_weekly = meta.ty == "WEEKLY";
            let period = RewardPeriod::current(pkg, now, is_weekly);
            let mut points = state
                .get_i64(&period.balance())
                .unwrap_or(0)
                .saturating_add(meta.periodical_point);
            state.set_i64(&period.balance(), points)?;
            // 原生单领响应不携带物品；保留档位供其独立的兑换入口展示。
            // 批量确认有 items 回执，可在同一次事务中兑换。
            let tiers = if matches!(period_claim, PeriodClaim::ExchangeTiers) && !period.group.is_empty() {
                period_rewards_for_group(pkg, is_weekly, &period.group, now)
            } else {
                Vec::new()
            };
            for (_, reward_def) in tiers {
                match claim_period_tier(state, &period, &reward_def, Some(points))? {
                    TierClaim::AlreadyClaimed => continue,
                    TierClaim::Insufficient => break,
                    TierClaim::Claimed(remaining) => {
                        points = remaining;
                        rewards.extend(reward_def.rewards);
                    }
                }
            }
        }
        _ => rewards.extend(meta.rewards),
    }
    (rules.grant)(state, pkg, now, &rewards, out, &meta.ty)?;
    complete_rewardless_group(state, pkg, &meta.mission_group)?;
    // 同链下一个任务置为进行中并立即回算一次（目标位按内容包口径；保留存档里已有的目标值）。
    if let Some(next) = next_mission_id(state, pkg, &meta.id) {
        if let Some(next_meta) = meta_of(pkg, &next) {
            let (target, value) = first_progress(state, &next_meta)
                .unwrap_or_else(|| (target_of(&next_meta), 0));
            if write_node(state, &next_meta, MISSION_STATE_ACTIVE, target.max(1), value)? {
                refresh_mission(state, pkg, &next_meta)?;
            }
        }
    }
    if meta.ty == "SUB" && !meta.mission_group.is_empty() {
        ensure_group(state, pkg, &meta.mission_group)?;
    }
    unlock_ready_missions(state, pkg, rules)?;
    if meta.have_sub_mission_to_unlock || matches!(meta.ty.as_str(), "MAIN" | "SUB") {
        sync_sub_missions(state, pkg)?;
    }
    Ok(())
}

pub(crate) fn confirm_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
    rules: &MissionRules,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if state
        .get_i64(&["mission", "missionGroups", group_id])
        .unwrap_or(0)
        != 0
    {
        return Ok(out);
    }
    let Some(group) = load_group(pkg, group_id) else {
        return Ok(out);
    };
    if !group_unlocked(state, &group)
        || !group.is_open(now)
        || group.mission_ids.is_empty()
    {
        return Ok(out);
    }
    for mission_id in &group.mission_ids {
        let Some(meta) = meta_of(pkg, mission_id) else {
            return Ok(out);
        };
        if state_of(state, &meta.ty, mission_id) != MISSION_STATE_CLAIMED {
            return Ok(out);
        }
    }
    (rules.grant)(state, pkg, now, &group.rewards, &mut out, &group.ty)?;
    out.group_rewards = out.reward_items.clone();
    state.set_i64(&["mission", "missionGroups", group_id], 1)?;
    seed_following_guide_groups(state, pkg, group_id)?;
    sync_sub_missions(state, pkg)?;
    unlock_ready_missions(state, pkg, rules)?;
    out.changed = true;
    Ok(out)
}

enum TierClaim {
    AlreadyClaimed,
    Insufficient,
    Claimed(i64),
}

fn claim_period_tier(
    state: &mut PlayerState,
    period: &RewardPeriod,
    reward: &PeriodRewardDef,
    current_points: Option<i64>,
) -> Result<TierClaim, RuleError> {
    let claimed = ["mission", "missionRewards", "rewards", period.bucket, &reward.id];
    if state.get_i64(&claimed).unwrap_or(0) != 0 {
        return Ok(TierClaim::AlreadyClaimed);
    }
    let balance = period.balance();
    let points = current_points.unwrap_or_else(|| state.get_i64(&balance).unwrap_or(0));
    if points < reward.cost {
        return Ok(TierClaim::Insufficient);
    }
    let remaining = points - reward.cost;
    state.set_i64(&balance, remaining)?;
    state.set_i64(&claimed, 1)?;
    Ok(TierClaim::Claimed(remaining))
}

pub(crate) fn exchange_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
    rules: &MissionRules,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some((period, reward_def)) = RewardPeriod::for_reward(pkg, now, reward_id) else {
        return Ok(out);
    };
    match claim_period_tier(state, &period, &reward_def, None)? {
        TierClaim::AlreadyClaimed => {
            // 已领取：把奖励内容原样回显（客户端据此停止重试，不重复发货）。
            let granted = reward_def
                .rewards
                .iter()
                .map(|bundle| GrantedItem {
                    id: bundle.id.clone(),
                    count: bundle.count,
                    ty: bundle.item_type.clone(),
                })
                .collect::<Vec<_>>();
            merge_items(&mut out.items, granted);
            return Ok(out);
        }
        TierClaim::Insufficient => return Ok(out),
        TierClaim::Claimed(_) => {}
    }
    (rules.grant)(state, pkg, now, &reward_def.rewards, &mut out, period.bucket)?;
    out.changed = true;
    Ok(out)
}
