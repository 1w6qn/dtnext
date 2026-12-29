use super::*;
use crate::some_or;

pub const ID: &str = "0D5act";
const ACTIVITY_TYPE: &str = "MISSION_ONLY";
const ACTIVITY_PATH: &[&str] = &["activity", ACTIVITY_TYPE, ID];
pub const GROUP_PATH: &[&str] = &["mission", "missionGroups", ID];

pub fn reward_open(pkg: &Package, now: i64) -> bool {
    mission_window(pkg, ID, ACTIVITY_TYPE)
        .is_some_and(|(_, start, _, claim)| (start..=claim).contains(&now))
}

pub fn has_entry(state: &mut PlayerState) -> bool {
    state.contains(ACTIVITY_PATH)
}

#[derive(Default)]
struct Progress {
    ap: i64,
    kills: i64,
    gold: i64,
    char_exp: i64,
}

struct Objective {
    delta: i64,
    target: i64,
}

impl Progress {
    fn objective(&self, meta: &MissionDef) -> Option<Objective> {
        let delta = match (meta.template.as_str(), param_at(meta, 0)) {
            ("CostAp", "0") => self.ap,
            ("StageWithEnemyKill", "1") => self.kills,
            ("CostGold", "0") => self.gold,
            ("UpgradeChar", "2") => self.char_exp,
            _ => return None,
        };
        let target = param_at(meta, 1).parse().ok()?;
        (target > 0).then_some(Objective { delta, target })
    }
}

fn update(state: &mut PlayerState, pkg: &Package, now: i64, progress: Progress) -> RuleResult {
    let group = some_or!(activity_group(pkg, ID), return Ok(()));
    if !group_unlocked(state, &group) || (group.start_ts >= 0 && now < group.start_ts) {
        return Ok(());
    }
    let missions = some_or!(activity_group_members(pkg, ID, &group, false), return Ok(()));
    state.set_if_missing(ACTIVITY_PATH, || json!({}))?;
    ensure_group_marker(state, ID)?;
    for meta in missions {
        let objective = some_or!(progress.objective(&meta), continue);
        let status = state_of(state, ACTIVITY_MISSION_TYPE, &meta.id);
        if status == MISSION_STATE_CLAIMED || !conditions_met(state, pkg, &meta) {
            continue;
        }
        let counting = (group.end_ts < 0 || now <= group.end_ts)
            && (meta.count_end_ts < 0 || now <= meta.count_end_ts);
        let saved = saved_value(state, &meta).max(0);
        let delta = if counting { objective.delta.max(0) } else { 0 };
        let target = objective.target;
        let value = saved.max(saved.saturating_add(delta).min(target));
        MissionProgress { target, value }.write(state, &meta, MISSION_STATE_ACTIVE)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    if reward_open(pkg, now) {
        update(state, pkg, now, Progress::default())?;
    } else {
        state.remove_value_with_delta(ACTIVITY_PATH)?;
    }
    Ok(())
}

fn record(state: &mut PlayerState, pkg: &Package, now: i64, progress: Progress) -> RuleResult {
    if mission_window(pkg, ID, ACTIVITY_TYPE)
        .is_some_and(|(_, start, end, _)| (start..=end).contains(&now))
    {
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
) -> RuleResult {
    if ap <= 0 && kills <= 0 {
        return Ok(());
    }
    record(
        state,
        pkg,
        now,
        Progress {
            ap,
            kills,
            ..Progress::default()
        },
    )
}

pub fn record_gold(state: &mut PlayerState, pkg: &Package, now: i64, gold: i64) -> RuleResult {
    if gold <= 0 {
        return Ok(());
    }
    crate::backflow::advance(state, pkg, now, crate::backflow::Progress::Gold, gold)?;
    record(
        state,
        pkg,
        now,
        Progress {
            gold,
            ..Progress::default()
        },
    )
}

pub fn record_char_exp(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    char_exp: i64,
) -> RuleResult {
    if char_exp <= 0 {
        return Ok(());
    }
    record(
        state,
        pkg,
        now,
        Progress {
            char_exp,
            ..Progress::default()
        },
    )
}

pub fn objective_complete(state: &mut PlayerState, meta: &MissionDef) -> bool {
    Progress::default()
        .objective(meta)
        .is_some_and(|objective| saved_value(state, meta) >= objective.target)
}
