//! 任务领取、批量确认与周期积分兑换。

use super::*;

/// 同一次实际发货同时生成 ItemBundle 汇总与 RewardItemModel 明细。
/// CHAR 的每次获取有独立 charGet，不先走通用发货再补造结果，也不合并丢掉重复获取明细。
pub(super) fn grant_mission_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    rewards: &[RewardBundle],
    out: &mut MissionOutcome,
    source_type: &str,
    v2: bool,
) -> Result<(), RuleError> {
    let granted = if v2 {
        mission_rewards_v2::grant_rewards(state, pkg, now, rewards, source_type)?
    } else {
        crate::grant::grant_rewards_with_chars(state, pkg, now, rewards)?
    };
    if v2 {
        collection::claim_automatic_milestones(state, pkg, now, &granted.items, out)?;
    }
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
) -> Result<(), RuleError> {
    confirm_one_version(state, pkg, now, mission_id, out, false, true)
}

fn confirm_one_version(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
    out: &mut MissionOutcome,
    v2: bool,
    exchange_period_rewards: bool,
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
        return confirm_data_only_mission(state, pkg, now, mission_id, out, v2);
    };
    if let Some(activity_id) = mainss::permanent_activity(pkg, &meta) {
        if !mainss::prepare_permanent_claim(state, pkg, &meta, activity_id, now, out)? {
            return Ok(());
        }
    }
    if state_of(state, &meta.ty, mission_id) != MISSION_STATE_ACTIVE
        || !is_unlocked(state, pkg, mission_id)
    {
        return Ok(());
    }
    // 周期切换后，旧组残留节点不能再给当前周期兑换点数或经验。
    if meta.ty == "DAILY" && meta.mission_group != daily_mission_group(pkg, now) {
        return Ok(());
    }
    if meta.ty == SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE
        && (!active_special_operator_weekly_ids(pkg, now)
            .iter()
            .any(|id| id == mission_id)
            || !special_operator_board_unlocked(state, pkg)
            || owned_special_operators(state, pkg).is_empty())
    {
        return Ok(());
    }
    if !progress_full(state, &meta) {
        return Ok(());
    }
    if meta.ty == SPECIAL_OPERATOR_WEEKLY_MISSION_TYPE {
        let Some(char_id) = crate::special_operator::pinned_recipient(state, pkg) else { return Ok(()) };
        if !crate::special_operator::can_gain_exp(state, pkg, &char_id) {
            return Ok(());
        }
        let amount = meta.rewards.iter().filter(|reward| reward.item_type == "SO_CHAR_EXP")
            .fold(0i64, |sum, reward| sum.saturating_add(reward.count));
        if amount <= 0 { return Ok(()) }
        crate::special_operator::gain_exp(state, pkg, now, &char_id, amount)?;
        for reward in meta.rewards.iter().filter(|reward| reward.item_type == "SO_CHAR_EXP") {
            merge_items(&mut out.items, vec![GrantedItem {
                id: reward.id.clone(), count: reward.count, ty: reward.item_type.clone(),
            }]);
            out.reward_items.push(json!({"id":reward.id,"count":reward.count,"type":reward.item_type}));
        }
        let target = target_of(&meta);
        write_node(state, &meta, MISSION_STATE_CLAIMED, target, target)?;
        out.changed = true;
        return Ok(());
    }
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
            let tiers = if exchange_period_rewards && !period.group.is_empty() {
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
    grant_mission_rewards(state, pkg, now, &rewards, out, &meta.ty, v2)?;
    complete_rewardless_group(state, pkg, &meta.mission_group)?;
    // 同链下一个任务置为进行中并立即回算一次（目标位按内容包口径；保留存档里已有的目标值）。
    if let Some(next) = next_mission_id(state, pkg, mission_id) {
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
    unlock_ready_missions(state, pkg)?;
    if meta.have_sub_mission_to_unlock || matches!(meta.ty.as_str(), "MAIN" | "SUB") {
        sync_sub_missions(state, pkg)?;
    }
    Ok(())
}

/// /mission/confirmMission。
pub fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    confirm_one(state, pkg, now, mission_id, &mut out)?;
    Ok(out)
}

/// 单领周期任务只增加点数；实际档位奖励由 exchangeMissionRewards 兑换。
pub fn confirm_single_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_id: &str,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    confirm_one_version(state, pkg, now, mission_id, &mut out, true, false)?;
    Ok(out)
}

/// /mission/confirmMissionList（逐条领取并聚合奖励）。
///
/// 单条失败不中断整批：参考实现 `collectConfirmedMissionItems` 对每条 try/catch
/// （未达成/已领取都静默跳过），批量端点的语义是「能领多少领多少」，
/// 不能因为某一条触发规则错误就整批失败、让其余已完成任务领不到奖励。
pub fn confirm_mission_list(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        if let Err(err) = confirm_one(state, pkg, now, mission_id, &mut out) {
            tracing::warn!(mission = %mission_id, error = %err, "confirmMissionList: skip failed mission");
        }
    }
    Ok(out)
}

/// 批量领取时按单条回滚状态和奖励，其余任务仍可领取。
pub fn confirm_mission_list_atomic(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        let mut prepared = state.fork();
        let mut item_out = MissionOutcome::default();
        match confirm_one_version(&mut prepared, pkg, now, mission_id, &mut item_out, true, true) {
            Ok(()) => {
                if item_out.changed {
                    *state = prepared;
                }
                out.changed |= item_out.changed;
                merge_items(&mut out.items, item_out.items);
                out.reward_items.extend(item_out.reward_items);
            }
            Err(err) => {
                tracing::warn!(mission = %mission_id, error = %err, "confirmMissionList: discard failed mission");
            }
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
    auto_confirm_missions_version(state, pkg, now, mission_type, false)
}

pub fn auto_confirm_missions_v2(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_type: &str,
) -> Result<MissionOutcome, RuleError> {
    auto_confirm_missions_version(state, pkg, now, mission_type, true)
}

fn auto_confirm_missions_version(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_type: &str,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    if mission_type == "MAIN" {
        return auto_confirm_main_missions(state, pkg, now, v2);
    }
    let mut out = MissionOutcome::default();
    if mission_type.is_empty() {
        return Ok(out);
    }
    if mission_type == guide_v3::BUCKET {
        guide_v3::refresh(state, pkg, now)?;
    }
    let ids = state
        .object_keys(&["mission", "missions", mission_type])
        .unwrap_or_default();
    for mission_id in ids {
        confirm_one_version(state, pkg, now, &mission_id, &mut out, v2, true)?;
    }
    Ok(out)
}

fn auto_confirm_main_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    // 主线任务页共用一次批领。每轮重新取任务键，以纳入领奖时创建或激活的后继。
    loop {
        let mut claimed = false;
        for bucket in ["MAIN", "SUB"] {
            let ids = state
                .object_keys(&["mission", "missions", bucket])
                .unwrap_or_default();
            for mission_id in ids {
                if state_of(state, bucket, &mission_id) != MISSION_STATE_ACTIVE {
                    continue;
                }
                confirm_one_version(state, pkg, now, &mission_id, &mut out, v2, true)?;
                claimed |= state_of(state, bucket, &mission_id) == MISSION_STATE_CLAIMED;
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
    confirm_mission_group_version(state, pkg, now, group_id, false)
}

pub fn confirm_mission_group_v2(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
) -> Result<MissionOutcome, RuleError> {
    confirm_mission_group_version(state, pkg, now, group_id, true)
}

fn confirm_mission_group_version(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    group_id: &str,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    if group_id == mission_only::ID {
        return mission_only::confirm_group(state, pkg, now, v2);
    }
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
        || (group.start_ts > 0 && now < group.start_ts)
        || (group.end_ts > 0 && now > group.end_ts)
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
    grant_mission_rewards(state, pkg, now, &group.rewards, &mut out, &group.ty, v2)?;
    out.group_rewards = out.reward_items.clone();
    state.set_i64(&["mission", "missionGroups", group_id], 1)?;
    seed_following_guide_groups(state, pkg, group_id)?;
    sync_sub_missions(state, pkg)?;
    unlock_ready_missions(state, pkg)?;
    out.changed = true;
    Ok(out)
}

/// 官服抓包 R-1786877191677-0085 中，`confirmMultiGroupMissionList` 传入 `missionIds`。
/// 兼容输入 `group_ids` 的奖励入账，但响应 `items` 只含任务奖励。
pub fn confirm_multi_group_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
    group_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    for mission_id in mission_ids {
        if let Err(err) = confirm_one(state, pkg, now, mission_id, &mut out) {
            tracing::warn!(mission = %mission_id, error = %err, "confirmMultiGroupMissionList: skip failed mission");
        }
    }
    for group_id in group_ids {
        match confirm_mission_group(state, pkg, now, group_id) {
            Ok(group_outcome) => out.changed |= group_outcome.changed,
            Err(err) => {
                tracing::warn!(group = %group_id, error = %err, "confirmMultiGroupMissionList: skip failed group");
            }
        }
    }
    Ok(out)
}

/// 当前多组批量领取：任务及兼容组输入都按单项准备，成功后才发布状态。
/// 兼容组奖励复用实际发货生成的 RewardItemModel，不重复发放或重建 charGet。
pub fn confirm_multi_group_missions_atomic(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    mission_ids: &[String],
    group_ids: &[String],
) -> Result<MissionOutcome, RuleError> {
    let mut out = confirm_mission_list_atomic(state, pkg, now, mission_ids)?;
    for group_id in group_ids {
        let mut prepared = state.fork();
        match confirm_mission_group_v2(&mut prepared, pkg, now, group_id) {
            Ok(group_outcome) => {
                if group_outcome.changed {
                    *state = prepared;
                }
                out.changed |= group_outcome.changed;
                merge_items(&mut out.items, group_outcome.items);
                out.reward_items.extend(group_outcome.reward_items);
            }
            Err(err) => {
                tracing::warn!(group = %group_id, error = %err, "confirmMultiGroupMissionList: discard failed group");
            }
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
    exchange_mission_rewards_version(state, pkg, now, reward_id, false)
}

pub fn exchange_mission_rewards_v2(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
) -> Result<MissionOutcome, RuleError> {
    exchange_mission_rewards_version(state, pkg, now, reward_id, true)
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

fn exchange_mission_rewards_version(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    reward_id: &str,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some(mut reward_def) = load_period_reward(pkg, reward_id) else {
        return Ok(out);
    };
    let period = RewardPeriod::current(pkg, now, reward_def.is_weekly);
    // 只允许兑换当期奖励组的档位：跨期后旧档位 id 已从存档档位表移除，若不校验，
    // 客户端报一个历史 rewardId 就能用当期点数换到上一期（甚至过期活动）的奖励。
    if period.group.is_empty() || reward_def.group_id != period.group {
        return Ok(out);
    }
    if !reward_def.is_weekly && collection::historical_daily_point(pkg, now).is_some() {
        if let Some((_, current)) = period_rewards_for_group(pkg, false, &period.group, now)
            .into_iter().find(|(_, def)| def.id == reward_id)
        {
            reward_def.rewards = current.rewards;
        }
    }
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
    grant_mission_rewards(state, pkg, now, &reward_def.rewards, &mut out, period.bucket, v2)?;
    out.changed = true;
    Ok(out)
}
