use dtnext_rules_core::some_or;
use super::*;

pub(crate) enum ClaimReward {
    Standard(MissionProgress),
    Special { recipient: String, amount: i64 },
}

pub(crate) fn claim_reward(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
) -> Option<ClaimReward> {
    use dtnext_rules_core::mission::{claim_progress, ClaimGate};

    let mut special_recipient = None;
    let progress = claim_progress(
        state, pkg, meta,
        |state| match meta.ty.as_str() {
            "DAILY" if meta.mission_group != daily_mission_group(pkg, now) => ClaimGate::Expired,
            WEEKLY_MISSION_TYPE if !weekly_open(pkg, meta, now) => ClaimGate::Expired,
            SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE => {
                if !active_special_operator_weekly(pkg, now, &meta.id) {
                    return ClaimGate::Expired;
                }
                if !special_operator_board_unlocked(state, pkg) {
                    return ClaimGate::Locked;
                }
                special_recipient = crate::special_operator::pinned_recipient(state, pkg);
                if special_recipient.is_some() { ClaimGate::Open } else { ClaimGate::Locked }
            }
            _ => ClaimGate::Open,
        },
    )?;
    let Some(recipient) = special_recipient else {
        return Some(ClaimReward::Standard(progress));
    };
    let amount = meta.rewards.iter()
        .filter(|reward| reward.item_type == "SO_CHAR_EXP" && reward.count > 0)
        .fold(0i64, |sum, reward| sum.saturating_add(reward.count));
    if amount == 0 || !crate::special_operator::can_gain_exp(state, pkg, &recipient) {
        return None;
    }
    Some(ClaimReward::Special { recipient, amount })
}

pub(crate) enum PeriodClaim {
    PointsOnly,
    ExchangeTiers,
}

pub(crate) const MISSION_CLAIM_RULE: &str = "确认并领取已完成的任务";

pub(crate) fn mark_progress_claimed(
    state: &mut PlayerState,
    meta: &MissionDef,
    progress: MissionProgress,
) -> RuleResult {
    if progress.write(state, meta, MISSION_STATE_CLAIMED)? {
        state.record_rule(MISSION_CLAIM_RULE);
    }
    Ok(())
}

pub(crate) fn mark_group_claimed(
    state: &mut PlayerState,
    path: &[&str],
    out: &mut MissionOutcome,
) -> RuleResult {
    crate::reward_claim::mark(state, path, 1, "组内全部任务已领取，领取任务组奖励")?;
    out.group_rewards = out.reward_items.clone();
    out.changed = true;
    Ok(())
}

pub(crate) fn confirm_standard(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: MissionDef,
    progress: MissionProgress,
    out: &mut MissionOutcome,
    period_claim: PeriodClaim,
    rules: &MissionRules,
) -> RuleResult {
    mark_progress_claimed(state, &meta, progress)?;
    out.changed = true;
    let mut rewards: Vec<RewardBundle> = Vec::new();
    match meta.ty.as_str() {
        "DAILY" | "WEEKLY" => {
            let is_weekly = meta.ty == "WEEKLY";
            let period = RewardPeriod::current(pkg, now, is_weekly);
            let mut points = state.get_i64_or_zero(&period.balance())
                .saturating_add(meta.periodical_point);
            state.set_i64(&period.balance(), points)?;
            // 原生单领响应不携带物品；保留档位供其独立的兑换入口展示。
            // 批量确认有 items 回执，可在同一次事务中兑换。
            let tiers = if matches!(period_claim, PeriodClaim::ExchangeTiers) && !period.group.is_empty() {
                period_rewards_for_group(pkg, is_weekly, &period.group, now)?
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
    if meta.ty == "MAIN" {
        if let Some(next_meta) = next_main_mission(state, pkg, &meta.id) {
            if activate_mission(state, &next_meta, None)? {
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
) -> RuleResult<MissionOutcome> {
    let mut out = MissionOutcome::default();
    if state.get_i64_or_zero(&["mission", "missionGroups", group_id])
        != 0
    {
        return Ok(out);
    }
    let group = some_or!(load_group(pkg, group_id), return Ok(out));
    if !group_unlocked(state, &group) || !group.is_open(now)
        || !group_tasks_claimed(state, &mission_index(pkg), &group.mission_ids)
    {
        return Ok(out);
    }
    (rules.grant)(state, pkg, now, &group.rewards, &mut out, &group.ty)?;
    mark_group_claimed(state, &["mission", "missionGroups", group_id], &mut out)?;
    seed_following_guide_groups(state, pkg, group_id)?;
    sync_sub_missions(state, pkg)?;
    unlock_ready_missions(state, pkg, rules)?;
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
) -> RuleResult<TierClaim> {
    let claimed = ["mission", "missionRewards", "rewards", period.bucket, &reward.id];
    if state.get_i64_or_zero(&claimed) != 0 {
        return Ok(TierClaim::AlreadyClaimed);
    }
    let balance = period.balance();
    let points = current_points.unwrap_or_else(|| state.get_i64_or_zero(&balance));
    if points < reward.cost {
        return Ok(TierClaim::Insufficient);
    }
    let remaining = points - reward.cost;
    state.set_i64(&balance, remaining)?;
    crate::reward_claim::mark(state, &claimed, 1, "消耗周期任务积分兑换档位奖励")?;
    Ok(TierClaim::Claimed(remaining))
}

pub(crate) fn exchange_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
    rules: &MissionRules,
) -> RuleResult<MissionOutcome> {
    let mut out = MissionOutcome::default();
    let (period, reward_def) = some_or!(RewardPeriod::for_reward(pkg, now, reward_id), return Ok(out));
    match claim_period_tier(state, &period, &reward_def, None)? {
        TierClaim::AlreadyClaimed => {
            // 已领取：把奖励内容原样回显（客户端据此停止重试，不重复发货）。
            for reward in &reward_def.rewards {
                merge_item(&mut out.items, reward.clone());
            }
            return Ok(out);
        }
        TierClaim::Insufficient => return Ok(out),
        TierClaim::Claimed(_) => {}
    }
    (rules.grant)(state, pkg, now, &reward_def.rewards, &mut out, period.bucket)?;
    out.changed = true;
    Ok(out)
}
