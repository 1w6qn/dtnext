use std::collections::BTreeSet;

use super::*;
use crate::ext::{ext_get_i64, ext_set_i64};
use crate::medal_progress::{settle_multiplay_v3_medals, stat_number};

const FAMILY: &str = "MULTIPLAY_V3";
const EXT: &str = "multiplayV3";
const METRICS: &str = "missionBattle";
const BATTLE_EVENTS: &[&str] = &[
    "coop_damage_melee",
    "coop_damage_range",
    "coop_cast_skill",
    "coop_take_damage",
    "coop_heal_unit",
    "coop_spawn_unit",
    "coop_give_cost",
    "coop_boat_build_deck",
    "coop_gain_score_enemy",
    "trap_murtre_build",
];

pub(crate) fn refresh_multiplay_v3_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return Ok(());
    };
    for meta in &missions {
        if activity_reward_window_open(state, pkg, now, meta, &group) {
            update_mission(state, pkg, meta)?;
        }
    }
    Ok(())
}

pub(crate) fn record_multiplay_v3_battle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    stage_id: &str,
    stars: i64,
    wave: i64,
    damage: i64,
    goals: i64,
    mentor: bool,
    reverse: bool,
    won: bool,
    events: &Value,
) -> Result<(), RuleError> {
    let stars = stars.clamp(0, 3);
    add(
        state,
        &[EXT, activity_id, METRICS, "stars", stage_id],
        stars,
    )?;
    for threshold in 1..=stars {
        add(
            state,
            &[
                EXT,
                activity_id,
                METRICS,
                "rated",
                stage_id,
                &threshold.to_string(),
            ],
            1,
        )?;
    }
    add(state, &[EXT, activity_id, METRICS, "waves", stage_id], wave)?;
    add(
        state,
        &[EXT, activity_id, METRICS, "goals", stage_id],
        goals,
    )?;
    raise(
        state,
        &[EXT, activity_id, METRICS, "damage", stage_id],
        damage,
    )?;
    add(
        state,
        &[EXT, activity_id, METRICS, "reverse"],
        i64::from(reverse),
    )?;
    add(
        state,
        &[EXT, activity_id, METRICS, "coach"],
        i64::from(mentor),
    )?;

    let events = events.get("extraBattleInfo").unwrap_or(events);
    if let Some(events) = events.as_object() {
        for event in BATTLE_EVENTS {
            let count = events
                .iter()
                .filter(|(key, _)| {
                    key.as_str() == *event
                        || key
                            .strip_prefix("SIMPLE,")
                            .is_some_and(|key| key.rsplit(',').next() == Some(*event))
                })
                .map(|(_, value)| stat_number(Some(value)).max(0))
                .fold(0, i64::saturating_add);
            match *event {
                "coop_gain_score_enemy" => {
                    raise(
                        state,
                        &[EXT, activity_id, METRICS, "singleEvent", event],
                        count,
                    )?;
                }
                "trap_murtre_build" => {
                    if won {
                        raise(
                            state,
                            &[EXT, activity_id, METRICS, "singleEvent", event],
                            count,
                        )?;
                    }
                }
                _ => add(state, &[EXT, activity_id, METRICS, "events", event], count)?,
            }
        }
    }
    refresh_multiplay_v3_missions(state, pkg, now, activity_id)
}

fn add(state: &mut PlayerState, path: &[&str], delta: i64) -> Result<(), RuleError> {
    if delta > 0 {
        let value = ext_get_i64(state, path).unwrap_or(0).saturating_add(delta);
        ext_set_i64(state, path, value)?;
    }
    Ok(())
}

fn raise(state: &mut PlayerState, path: &[&str], value: i64) -> Result<(), RuleError> {
    if value > ext_get_i64(state, path).unwrap_or(0) {
        ext_set_i64(state, path, value)?;
    }
    Ok(())
}

fn stages(ids: &str) -> impl Iterator<Item = &str> {
    ids.split(';').filter(|id| !id.is_empty())
}

fn saved_stage(state: &mut PlayerState, activity_id: &str, stage: &str, field: &str) -> i64 {
    state
        .get_i64(&["activity", FAMILY, activity_id, "stage", stage, field])
        .unwrap_or(0)
        .max(0)
}

fn rated(state: &mut PlayerState, activity_id: &str, stage_ids: &str, stars: i64) -> i64 {
    let threshold = stars.to_string();
    stages(stage_ids)
        .map(|stage| {
            let previous = i64::from(saved_stage(state, activity_id, stage, "star") >= stars);
            ext_get_i64(
                state,
                &[EXT, activity_id, METRICS, "rated", stage, &threshold],
            )
            .unwrap_or(0)
            .max(previous)
        })
        .fold(0, i64::saturating_add)
}

fn stage_totals(state: &mut PlayerState, activity_id: &str, stage_ids: &str, metric: &str) -> i64 {
    stages(stage_ids)
        .filter_map(|stage| ext_get_i64(state, &[EXT, activity_id, METRICS, metric, stage]))
        .fold(0, i64::saturating_add)
}

fn best_damage(state: &mut PlayerState, activity_id: &str, stage: &str) -> i64 {
    saved_stage(state, activity_id, stage, "exScore")
        .max(ext_get_i64(state, &[EXT, activity_id, METRICS, "damage", stage]).unwrap_or(0))
}

fn update_mission(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
    {
        return Ok(false);
    }
    let Some((value, target)) = mission_progress(state, meta) else {
        return Ok(false);
    };
    let previous = progress_of(state, meta)
        .first()
        .map_or(0, |&(_, value)| value);
    set_node(
        state,
        meta,
        MISSION_STATE_ACTIVE,
        target,
        value.max(previous),
    )
}

fn mission_progress(state: &mut PlayerState, meta: &MissionDef) -> Option<(i64, i64)> {
    let id = meta.mission_group.as_str();
    let param = |index| param_at(meta, index);
    let target = |index| param(index).parse::<i64>().ok().filter(|value| *value > 0);
    let total =
        |state: &mut PlayerState, key| ext_get_i64(state, &[EXT, id, METRICS, key]).unwrap_or(0);
    Some(match meta.template.as_str() {
        "ActMultiV3StageStar" => {
            let stars = target(3)?;
            let count = stages(param(1))
                .filter(|stage| saved_stage(state, id, stage, "star") >= stars)
                .count();
            (count as i64, target(2)?)
        }
        "ActMultiV3DefenceDamage" => (best_damage(state, id, param(1)), target(2)?),
        "ActMultiV3DefenceWave" => (stage_totals(state, id, param(1), "waves"), target(2)?),
        "ActMultiV3FootballGoal" => (stage_totals(state, id, param(1), "goals"), target(2)?),
        "ActMultiV3PassWithMatchPos" if param(1) == "COACH" => {
            let visible = state
                .get_i64(&["activity", FAMILY, id, "collection", "info", "mentorCnt"])
                .unwrap_or(0);
            (total(state, "coach").max(visible), target(2)?)
        }
        "ActMultiV3PassWithReverse" => (total(state, "reverse"), target(1)?),
        "ActMultiV3SimpleEvent" => (
            ext_get_i64(state, &[EXT, id, METRICS, "events", param(1)]).unwrap_or(0),
            target(2)?,
        ),
        "ActMultiV3CompleteSimpleEvent" => (
            ext_get_i64(state, &[EXT, id, METRICS, "singleEvent", param(2)]).unwrap_or(0),
            target(3)?,
        ),
        "ActMultiV3GainLike" => (
            state
                .get_i64(&["activity", FAMILY, id, "collection", "info", "likeCnt"])
                .unwrap_or(0),
            target(1)?,
        ),
        "ActMultiV3GainPhoto" => {
            let photos = state
                .get(&["activity", FAMILY, id, "collection", "photo", "template"])
                .unwrap_or_default();
            let visible: i64 = photos
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(_, photos)| photos.as_object())
                .map(|photos| photos.len() as i64)
                .sum();
            let recorded = ext_get_i64(state, &["teamQuestStats", id, "photos"]).unwrap_or(0);
            (visible.max(recorded), target(1)?)
        }
        _ => return None,
    })
}

pub(crate) fn multiplay_v3_medal_progress(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
    params: &[String],
) -> Option<(i64, i64)> {
    let id = params.first()?.as_str();
    let activity = pkg.record(ACTIVITY_TABLE, "BasicInfo", id)?;
    let start = activity.i64("StartTime")?;
    let end = activity.i64("RewardEndTime")?;
    if !(start..=end).contains(&now) || !state.contains(&["activity", FAMILY, id]) {
        return None;
    }
    let param = |index| params.get(index).map_or("", String::as_str);
    let target = |index| param(index).parse::<i64>().ok().filter(|value| *value > 0);
    Some(match template {
        "ActMultiV3StageStar" => (rated(state, id, param(1), target(3)?), target(2)?),
        "ActMultiV3TotalStar" => {
            let sum = stages(param(1))
                .map(|stage| {
                    let best = saved_stage(state, id, stage, "star").min(3);
                    ext_get_i64(state, &[EXT, id, METRICS, "stars", stage])
                        .unwrap_or(0)
                        .max(best)
                })
                .fold(0, i64::saturating_add);
            (sum, target(2)?)
        }
        "ActMultiV3StageDefenceDamage" => {
            let minimum = target(3)?;
            let count = stages(param(1))
                .filter(|stage| best_damage(state, id, stage) >= minimum)
                .count();
            (count as i64, target(2)?)
        }
        "ActMultiV3DefenceWave" => (stage_totals(state, id, param(1), "waves"), target(2)?),
        "ActMultiV3FootballGoal" => (stage_totals(state, id, param(1), "goals"), target(2)?),
        "ActMultiV3CompleteSimpleEvent" => (
            ext_get_i64(state, &[EXT, id, METRICS, "singleEvent", param(2)]).unwrap_or(0),
            target(3)?,
        ),
        "ActMultiV3CommitAlbum" => {
            let album = state.get(&["activity", FAMILY, id, "collection", "photo", "album"])?;
            let count = album
                .as_object()?
                .values()
                .filter(|entry| entry["commit"] == true)
                .count();
            (count as i64, target(1)?)
        }
        "ActMultiV3GainTitle" => {
            let titles = state.get(&["activity", FAMILY, id, "collection", "title", "unlock"])?;
            let count = titles
                .as_array()?
                .iter()
                .filter_map(Value::as_str)
                .filter(|title| !matches!(*title, "" | "title_id_100" | "title_id_200"))
                .collect::<BTreeSet<_>>()
                .len();
            (count as i64, target(1)?)
        }
        _ => return None,
    })
}

pub(super) fn confirm(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    let Some((group, missions)) = activity_missions(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let mut seen = BTreeSet::new();
    for id in activity_claim_ids(activity_id, claim, &group, &mut one) {
        if seen.insert(id) {
            if let Some(meta) = missions.iter().find(|meta| &meta.id == id) {
                confirm_mission(state, pkg, now, meta, &group, &mut out, true)?;
            }
        }
    }
    Ok(out)
}

pub(super) fn confirm_mission(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
    out: &mut MissionOutcome,
    v2: bool,
) -> Result<(), RuleError> {
    let id = meta.mission_group.as_str();
    if !state.contains(&["activity", FAMILY, id])
        || state
            .get_i64(&["dungeon", "stages", crate::team_quest::MAIN_ENTRY, "state"])
            .unwrap_or(0)
            < 2
        || !activity_reward_window_open(state, pkg, now, meta, group)
    {
        return Ok(());
    }
    out.changed |= update_mission(state, pkg, meta)?;
    if state_of(state, &meta.ty, &meta.id) != MISSION_STATE_ACTIVE
        || !progress_full(state, meta)
        || !conditions_met(state, pkg, meta)
    {
        return Ok(());
    }
    grant_mission_rewards(
        state,
        pkg,
        now,
        &meta.rewards,
        out,
        ACTIVITY_MISSION_TYPE,
        v2,
    )?;
    if let Some(title) = crate::multiplay_v3::mission_title(pkg, id, &meta.id) {
        let path = ["activity", FAMILY, id, "collection", "title", "unlock"];
        let mut unlocked = state
            .get(&path)
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        if !unlocked
            .iter()
            .any(|value| value.as_str() == Some(title.as_str()))
        {
            unlocked.push(json!(title));
            state.set_value(&path, json!(unlocked))?;
        }
    }
    state.set_i64(
        &["mission", "missions", &meta.ty, &meta.id, "state"],
        MISSION_STATE_CLAIMED,
    )?;
    complete_rewardless_activity_group(state, id, group)?;
    settle_multiplay_v3_medals(state, pkg, now, id, None)?;
    out.changed = true;
    Ok(())
}
