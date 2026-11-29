use super::*;

pub const ID: &str = "0D5act";
const ACTIVITY_TYPE: &str = "MISSION_ONLY";
const ACTIVITY_PATH: &[&str] = &["activity", ACTIVITY_TYPE, ID];
const GROUP_PATH: &[&str] = &["mission", "missionGroups", ID];

struct Window {
    start: i64,
    end: i64,
    reward_end: i64,
}

fn window(pkg: &Package) -> Option<Window> {
    let activity = pkg.record(ACTIVITY_TABLE, "BasicInfo", ID)?;
    let ty = activity.i64("Type")?;
    if pkg.enum_name("enum__Torappu_ActivityType", ty) != Some(ACTIVITY_TYPE) {
        return None;
    }
    let start = activity.i64("StartTime")?;
    let end = activity.i64("EndTime")?;
    let reward_end = activity.i64("RewardEndTime")?;
    (start >= 0 && start <= end && end <= reward_end).then_some(Window {
        start,
        end,
        reward_end,
    })
}

pub fn reward_open(pkg: &Package, now: i64) -> bool {
    window(pkg).is_some_and(|window| (window.start..=window.reward_end).contains(&now))
}

pub fn has_entry(state: &mut PlayerState) -> bool {
    state.contains(ACTIVITY_PATH)
}

#[derive(Clone, Copy)]
enum Counter {
    Ap,
    Kills,
    Gold,
    CharExp,
}

fn objective(meta: &MissionDef) -> Option<(Counter, i64)> {
    let counter = match (meta.template.as_str(), param_at(meta, 0)) {
        ("CostAp", "0") => Counter::Ap,
        ("StageWithEnemyKill", "1") => Counter::Kills,
        ("CostGold", "0") => Counter::Gold,
        ("UpgradeChar", "2") => Counter::CharExp,
        _ => return None,
    };
    let target = param_at(meta, 1).parse().ok()?;
    (target > 0).then_some((counter, target))
}

#[derive(Default)]
struct Progress {
    ap: i64,
    kills: i64,
    gold: i64,
    char_exp: i64,
}

fn update(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    progress: Progress,
) -> Result<(), RuleError> {
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(());
    };
    if !group_unlocked(state, &group) || (group.start_ts >= 0 && now < group.start_ts) {
        return Ok(());
    }
    if !state.contains(ACTIVITY_PATH) {
        state.set_value(ACTIVITY_PATH, json!({}))?;
    }
    if !state.contains(GROUP_PATH) {
        state.set_i64(GROUP_PATH, 0)?;
    }
    for meta in &missions {
        let Some((counter, target)) = objective(meta) else {
            continue;
        };
        let status = state_of(state, ACTIVITY_MISSION_TYPE, &meta.id);
        if status == MISSION_STATE_CLAIMED || !conditions_met(state, pkg, meta) {
            continue;
        }
        let mut delta = match counter {
            Counter::Ap => progress.ap,
            Counter::Kills => progress.kills,
            Counter::Gold => progress.gold,
            Counter::CharExp => progress.char_exp,
        };
        if (group.end_ts >= 0 && now > group.end_ts)
            || (meta.count_end_ts >= 0 && now > meta.count_end_ts)
        {
            delta = 0;
        }
        let saved = progress_of(state, meta);
        let value = saved.first().map_or(0, |(_, value)| *value).max(0);
        let next = value.max(value.saturating_add(delta.max(0)).min(target));
        write_node(state, meta, MISSION_STATE_ACTIVE, target, next)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<(), RuleError> {
    if reward_open(pkg, now) {
        update(state, pkg, now, Progress::default())?;
    } else {
        state.remove_value_with_delta(ACTIVITY_PATH)?;
    }
    Ok(())
}

fn record(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    progress: Progress,
) -> Result<(), RuleError> {
    if window(pkg).is_some_and(|window| (window.start..=window.end).contains(&now)) {
        update(state, pkg, now, progress)?;
    }
    Ok(())
}

pub(crate) fn record_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ap: i64,
    kills: i64,
) -> Result<(), RuleError> {
    if ap > 0 || kills > 0 {
        record(
            state,
            pkg,
            now,
            Progress {
                ap,
                kills,
                ..Progress::default()
            },
        )?;
    }
    Ok(())
}

pub fn record_gold(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    gold: i64,
) -> Result<(), RuleError> {
    if gold > 0 {
        crate::backflow::advance(state, pkg, now, crate::backflow::Progress::Gold, gold)?;
        record(
            state,
            pkg,
            now,
            Progress {
                gold,
                ..Progress::default()
            },
        )?;
    }
    Ok(())
}

pub fn record_char_exp(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    char_exp: i64,
) -> Result<(), RuleError> {
    if char_exp > 0 {
        record(
            state,
            pkg,
            now,
            Progress {
                char_exp,
                ..Progress::default()
            },
        )?;
    }
    Ok(())
}

pub(super) fn objective_complete(state: &mut PlayerState, meta: &MissionDef) -> bool {
    objective(meta).is_some_and(|(_, target)| {
        progress_of(state, meta)
            .first()
            .is_some_and(|(_, value)| *value >= target)
    })
}

pub(super) fn task_rewards(
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Vec<RewardBundle>, RuleError> {
    let mut rewards = meta.rewards.clone();
    for reward in &mut rewards {
        // 早期限时任务的奖励 Type 为 NONE，实际入账类型由奖励 ID 指向的内容表决定。
        if matches!(reward.item_type.as_str(), "NONE" | "DEFAULT") {
            reward.item_type = if pkg
                .record(CHARACTER_TABLE, CHARACTER_CONTAINER, &reward.id)
                .is_some()
            {
                "CHAR".to_owned()
            } else {
                crate::item::item_type_name(pkg, &reward.id).ok_or_else(|| {
                    RuleError::internal(format!("限时任务奖励缺少物品定义：{}", reward.id))
                })?
            };
        }
    }
    Ok(rewards)
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    if let ActivityClaim::Group(group_id) = claim {
        return if group_id == ID {
            confirm_group(state, pkg, now, true)
        } else {
            Ok(MissionOutcome::default())
        };
    }
    let mut out = MissionOutcome::default();
    if !reward_open(pkg, now) {
        return Ok(out);
    }
    let Some((group, missions)) = activity_missions(pkg, ID) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    for id in activity_claim_ids(ID, claim, &group, &mut one) {
        if let Some(meta) = missions.iter().find(|meta| meta.id == *id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}

pub(super) fn confirm_group(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    v2: bool,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if !reward_open(pkg, now) || state.get_i64(GROUP_PATH).unwrap_or(0) != 0 {
        return Ok(out);
    }
    let Some(group) = activity_group(pkg, ID) else {
        return Ok(out);
    };
    if !group_unlocked(state, &group)
        || group.mission_ids.is_empty()
        || !group
            .mission_ids
            .iter()
            .all(|id| state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED)
    {
        return Ok(out);
    }
    grant_mission_rewards(state, pkg, now, &group.rewards, &mut out, &group.ty, v2)?;
    out.group_rewards = out.reward_items.clone();
    state.set_i64(GROUP_PATH, 1)?;
    out.changed = true;
    Ok(out)
}
