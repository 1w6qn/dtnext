use super::*;

pub const ID: &str = "0D5act";
const ACTIVITY_TYPE: &str = "MISSION_ONLY";
const ACTIVITY_PATH: &[&str] = &["activity", ACTIVITY_TYPE, ID];
pub const GROUP_PATH: &[&str] = &["mission", "missionGroups", ID];

struct Window {
    start: i64,
    end: i64,
    reward_end: i64,
}

fn window(pkg: &Package) -> Option<Window> {
    let activity = pkg.record(ACTIVITY_TABLE, "BasicInfo", ID)?;
    let ty = activity.i64("Type")?;
    if pkg.enum_name(dtnext_data::enums::ACTIVITY_TYPE, ty) != Some(ACTIVITY_TYPE) {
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
        let value = saved_value(state, meta).max(0);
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

pub fn record_battle(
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

pub fn objective_complete(state: &mut PlayerState, meta: &MissionDef) -> bool {
    objective(meta).is_some_and(|(_, target)| {
        first_progress(state, meta).is_some_and(|(_, value)| value >= target)
    })
}
