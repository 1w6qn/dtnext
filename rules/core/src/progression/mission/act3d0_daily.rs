use super::{
    daily_mission_group, game_day_key, last_refresh_ts, load_group, meta_of, saved_value,
    state_of, target_of, write_node, GroupDef, MissionDef, MISSION_STATE_ACTIVE,
};
use crate::ext::{ext_get_i64, ext_remove, ext_set_i64};
use crate::prelude::*;

pub const GROUP: &str = "daily_g_3";
const DAILY: &str = "DAILY";
const COUNTERS: &[&str] = &["mission", "act3d0Daily"];

pub fn reset(state: &mut PlayerState) -> RuleResult<usize> {
    Ok(usize::from(ext_remove(state, COUNTERS)?))
}

fn counter_path(template: &str) -> [&str; 3] {
    [COUNTERS[0], COUNTERS[1], template]
}

pub fn cumulative(state: &mut PlayerState, meta: &MissionDef) -> Option<i64> {
    if meta.mission_group != GROUP {
        return None;
    }
    ext_get_i64(state, &counter_path(&meta.template)).map(|value| value.min(target_of(meta)))
}

pub fn advance(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
    delta: i64,
    accept: &dyn Fn(&MissionDef) -> bool,
) -> RuleResult<usize> {
    let last = last_refresh_ts(state);
    if delta <= 0 || game_day_key(last) != game_day_key(now) {
        return Ok(0);
    }
    struct AuthoredGroup(Option<GroupDef>);
    let group = pkg.cached_projection(|| AuthoredGroup(load_group(pkg, GROUP)));
    let Some(group) = group
        .0
        .as_ref()
        .filter(|group| group.ty == DAILY && group.is_open(now))
    else {
        return Ok(0);
    };
    if daily_mission_group(pkg, now) != GROUP {
        return Ok(0);
    }
    let mut definitions = Vec::new();
    for id in &group.mission_ids {
        let Some(meta) =
            meta_of(pkg, id).filter(|meta| meta.ty == DAILY && meta.mission_group == GROUP)
        else {
            return Ok(0);
        };
        if meta.template == template && accept(&meta) {
            definitions.push(meta);
        }
    }
    definitions.sort_unstable_by_key(target_of);
    let Some(head) = definitions.first() else {
        return Ok(0);
    };
    if !head.pre_mission_ids.is_empty()
        || target_of(head) <= 0
        || state_of(state, DAILY, &head.id) == 0
        || definitions.windows(2).any(|pair| {
            pair[1].pre_mission_ids.len() != 1
                || pair[1].pre_mission_ids[0] != pair[0].id
                || target_of(&pair[0]) >= target_of(&pair[1])
        })
    {
        return Ok(0);
    }
    let cap = definitions.last().map_or(0, target_of);
    let mut current = ext_get_i64(state, &counter_path(template)).unwrap_or(0);
    let mut active = None;
    for meta in definitions {
        let progress = saved_value(state, &meta);
        current = current.max(progress);
        if state_of(state, DAILY, &meta.id) == MISSION_STATE_ACTIVE {
            if active.is_some() {
                return Ok(0);
            }
            active = Some((meta, progress));
        }
    }
    let (meta, progress) = some_or!(active, return Ok(0));
    let value = current.saturating_add(delta).min(cap);
    let counter_changed =
        value > current && ext_set_i64(state, &counter_path(template), value)?;
    let target = target_of(&meta);
    let node_changed = write_node(
        state,
        &meta,
        MISSION_STATE_ACTIVE,
        target,
        progress.max(value.min(target)),
    )?;
    Ok(usize::from(counter_changed || node_changed))
}
