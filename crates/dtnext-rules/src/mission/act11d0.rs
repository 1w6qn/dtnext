use super::*;
use crate::act11d0::{active_id, edition_at, RERUN};

pub enum WolumondeClaim<'a> {
    Single(&'a str),
    List(&'a [String]),
    Group(&'a str),
}

pub(crate) struct WolumondeBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub kills: i64,
    pub squad_size: usize,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
}

fn definitions<'a>(pkg: &'a Package, id: &'a str) -> impl Iterator<Item = MissionDef> + 'a {
    pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.list(ACTIVITY_MISSION_FIELD))
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
        .filter(move |row| row.str("MissionGroup") == Some(id))
        .filter_map(move |row| {
            Some(meta_from_record(
                pkg,
                row.str("Id")?,
                &row,
                Some(ACTIVITY_MISSION_TYPE),
            ))
        })
}

fn event_target(meta: &MissionDef) -> i64 {
    match meta.template.as_str() {
        "EnemyKill" => meta
            .param
            .last()
            .and_then(|target| target.parse().ok())
            .unwrap_or(1),
        "StageWithEnemyKill" => param_at(meta, 1).parse().unwrap_or(1),
        "CompleteStageAct" | "CompleteStage" => param_at(meta, 2).parse().unwrap_or(1),
        _ => 1,
    }
}

fn inherited_diary(meta: &MissionDef) -> Option<String> {
    let number = meta.id.strip_prefix("5sreActivity_s")?;
    Some(format!("11D0Activity_s{number}"))
}

fn node_path(id: &str) -> [&str; 4] {
    ["mission", "missions", ACTIVITY_MISSION_TYPE, id]
}

fn write_progress(
    state: &mut PlayerState,
    id: &str,
    status: i64,
    target: i64,
    value: i64,
) -> Result<bool, RuleError> {
    let node =
        json!({"state": status, "progress": [{"target": target, "value": value.clamp(0, target)}]});
    let path = node_path(id);
    if state.get(&path).as_ref() == Some(&node) {
        return Ok(false);
    }
    Ok(state.set_value(&path, node)?)
}

fn progress_value(state: &mut PlayerState, id: &str) -> i64 {
    state
        .get(&node_path(id))
        .and_then(|node| {
            node.get("progress")?
                .as_array()?
                .first()?
                .get("value")?
                .as_i64()
        })
        .unwrap_or(0)
        .max(0)
}

fn unlocked(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", "main_01-10", "state"])
        .unwrap_or(0)
        >= 2
}

pub fn refresh_wolumonde(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(id) = edition_at(pkg, now, true) else {
        return Ok(());
    };
    if !unlocked(state) {
        return Ok(());
    }
    crate::act11d0::seed_stage_entries(state, pkg, now)?;
    for meta in definitions(pkg, id) {
        let status = state_of(state, ACTIVITY_MISSION_TYPE, &meta.id);
        if status == MISSION_STATE_CLAIMED {
            continue;
        }
        let target = event_target(&meta).max(1);
        let mut value = progress_value(state, &meta.id);
        let mut next_status = MISSION_STATE_ACTIVE;
        if let Some(original) = inherited_diary(&meta) {
            if state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED {
                next_status = MISSION_STATE_CLAIMED;
                value = target;
            } else {
                value = value.max(progress_value(state, &original));
            }
        }
        write_progress(state, &meta.id, next_status, target, value)?;
    }
    Ok(())
}

fn stat_count(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|&value| value >= 0)
}

fn giant_kills(entries: &Value, enemies: &str) -> i64 {
    entries
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let key = entry.get("Key")?;
            let id = key.get("enemyId")?.as_str()?;
            if key.get("counterType")?.as_str()? != "HP_ZERO"
                || !enemies.split('^').any(|enemy| enemy == id)
            {
                return None;
            }
            stat_count(entry.get("Value")?)
        })
        .fold(0, i64::saturating_add)
}

fn increment(meta: &MissionDef, battle: &WolumondeBattle<'_>) -> i64 {
    let param_num = |index| param_at(meta, index).parse::<i64>().ok();
    match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") | ("CompleteStageAct", "1") => {
            let rank_index = if meta.template == "CompleteStageAct" {
                3
            } else {
                2
            };
            i64::from(
                param_at(meta, 1) == battle.stage
                    && param_num(rank_index).is_some_and(|rank| battle.rank >= rank),
            )
        }
        ("CompleteStage", "0") => i64::from(param_at(meta, 1) == battle.stage && battle.rank >= 2),
        ("EnemyKill", "0")
            if meta.param.len() == 2
                || param_at(meta, 1)
                    .split('^')
                    .any(|stage| stage == battle.stage) =>
        {
            battle.kills
        }
        ("StageWithEnemyKill", "2") => giant_kills(battle.enemy_stats, param_at(meta, 2)),
        ("CompleteStageCondition", condition)
            if param_at(meta, 2) == battle.stage
                && param_num(1).is_some_and(|rank| battle.rank >= rank) =>
        {
            match condition {
                "5" => i64::from(param_num(3).is_some_and(|max| battle.squad_size as i64 <= max)),
                "6" | "7" => i64::from(param_num(4).is_some_and(|max| {
                    crate::act11d0::tower_captures(battle.extra_info, param_at(meta, 3))
                        .is_some_and(|towers| {
                            towers
                                .values()
                                .map(|capture| {
                                    if condition == "7" {
                                        capture.enemy
                                    } else {
                                        capture.ally
                                    }
                                })
                                .fold(0, i64::saturating_add)
                                <= max
                        })
                })),
                _ => 0,
            }
        }
        _ => 0,
    }
}

pub(crate) fn record_wolumonde_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    battle: &WolumondeBattle<'_>,
) -> Result<Vec<(String, i64, i64)>, RuleError> {
    let Some(id) = active_id(pkg, started_at) else {
        return Ok(Vec::new());
    };
    if !unlocked(state) {
        return Ok(Vec::new());
    }
    let mut advances = Vec::new();
    for meta in definitions(pkg, id) {
        if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED {
            continue;
        }
        if inherited_diary(&meta).is_some_and(|original| {
            state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED
        }) {
            continue;
        }
        let amount = increment(&meta, battle);
        if amount <= 0 {
            continue;
        }
        let target = event_target(&meta).max(1);
        let prior = progress_value(state, &meta.id).max(
            inherited_diary(&meta)
                .as_deref()
                .map(|original| progress_value(state, original))
                .unwrap_or(0),
        );
        let value = prior.saturating_add(amount).min(target);
        if write_progress(state, &meta.id, MISSION_STATE_ACTIVE, target, value)? {
            advances.push((meta.id, target, value));
        }
    }
    Ok(advances)
}

pub fn restore_wolumonde_progress(
    state: &mut PlayerState,
    advances: &[(String, i64, i64)],
) -> Result<(), RuleError> {
    for (id, target, value) in advances {
        if *target > 0 && state_of(state, ACTIVITY_MISSION_TYPE, id) != MISSION_STATE_CLAIMED {
            write_progress(state, id, MISSION_STATE_ACTIVE, *target, *value)?;
        }
    }
    Ok(())
}

pub fn confirm_wolumonde_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim_request: WolumondeClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if edition_at(pkg, now, true) != Some(activity_id) || !unlocked(state) {
        return Ok(out);
    }
    let Some(group) = activity_group(pkg, activity_id) else {
        return Ok(out);
    };
    let one;
    let ids = match claim_request {
        WolumondeClaim::Single(id) => {
            one = [id.to_owned()];
            &one[..]
        }
        WolumondeClaim::List(ids) => ids,
        WolumondeClaim::Group(id) if id == activity_id => &group.mission_ids,
        WolumondeClaim::Group(_) => return Ok(out),
    };
    if !ids.iter().any(|id| group.mission_ids.contains(id)) {
        return Ok(out);
    }
    refresh_wolumonde(state, pkg, now)?;
    let mut seen = HashSet::new();
    for id in ids
        .iter()
        .filter(|id| group.mission_ids.contains(id) && seen.insert(*id))
    {
        if let Some(meta) =
            activity_mission(pkg, id).filter(|meta| meta.mission_group == activity_id)
        {
            claim(state, pkg, now, &meta, &group, &mut out)?;
        }
    }
    Ok(out)
}

pub(super) fn claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
) -> Result<(), RuleError> {
    if !unlocked(state) || !activity_reward_window_open(state, pkg, now, meta, group) {
        return Ok(());
    }
    if inherited_diary(meta).is_some_and(|original| {
        state_of(state, ACTIVITY_MISSION_TYPE, &original) == MISSION_STATE_CLAIMED
    }) {
        return Ok(());
    }
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(());
    }
    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        if meta.mission_group == RERUN && reward.item_type == "FURN" {
            rewards.extend(crate::act11d0::replicate_furniture(state, pkg, reward)?);
        } else {
            rewards.push(reward.clone());
        }
    }
    grant_mission_rewards(state, pkg, now, &rewards, out, ACTIVITY_MISSION_TYPE, true)?;
    state.set_i64(
        &[
            "mission",
            "missions",
            ACTIVITY_MISSION_TYPE,
            &meta.id,
            "state",
        ],
        MISSION_STATE_CLAIMED,
    )?;
    if group.rewards.is_empty()
        && group
            .mission_ids
            .iter()
            .all(|id| state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED)
    {
        state.set_i64(&["mission", "missionGroups", &meta.mission_group], 1)?;
    }
    crate::medal_progress::settle_wolumonde_medals(state, pkg, now)?;
    out.changed = true;
    Ok(())
}
