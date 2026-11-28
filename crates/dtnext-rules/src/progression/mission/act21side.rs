use super::*;
use crate::act21side::economy::{ORIGINAL_COIN, RERUN_COIN};

pub(crate) struct SiracusanoBattle<'a> {
    pub stage: &'a str,
    pub rank: i64,
    pub enemy_stats: &'a Value,
    pub extra_info: &'a Value,
    pub char_stats: &'a Value,
    pub squad: &'a Value,
}

fn definitions<'a>(
    pkg: &'a Package,
    id: &'a str,
    with_rewards: bool,
) -> impl Iterator<Item = MissionDef> + 'a {
    pkg.root_record(ACTIVITY_TABLE, ACTIVITY_CLASS)
        .and_then(|root| root.list(ACTIVITY_MISSION_FIELD))
        .into_iter()
        .flat_map(|list| (0..list.len()).filter_map(move |index| list.table(index)))
        .filter(move |row| row.str("MissionGroup") == Some(id))
        .filter_map(move |row| {
            let mut meta = meta_from_record(pkg, row.str("Id")?, &row, Some(ACTIVITY_MISSION_TYPE));
            if with_rewards {
                meta.rewards = rewards_of(pkg, &row);
            }
            Some(meta)
        })
}

fn unlocked(state: &mut PlayerState) -> bool {
    stage_state(state, "main_01-10") >= 2
}

pub fn refresh_siracusano(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    let Some(edition) = crate::act21side::edition_at(pkg, now, true) else {
        return Ok(());
    };
    if !unlocked(state) {
        return Ok(());
    }
    for meta in definitions(pkg, edition, false) {
        if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == 0
            && conditions_met(state, pkg, &meta)
        {
            set_node(state, &meta, MISSION_STATE_ACTIVE, target_of(&meta), 0)?;
        }
    }
    Ok(())
}

fn combat_count(rows: &Value, id_field: &str, id: &str, counter: &str) -> i64 {
    rows.as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let key = row.get("Key")?;
            (key.get(id_field)?.as_str()? == id && key.get("counterType")?.as_str()? == counter)
                .then(|| crate::medal_progress::stat_number(row.get("Value")).max(0))
        })
        .fold(0, i64::saturating_add)
}

fn extra_count(stats: &Value, enemy: &str, counter: &str) -> Option<i64> {
    if enemy.is_empty() || counter.is_empty() {
        return None;
    }
    Some(
        stats
            .as_object()?
            .iter()
            .filter_map(|(key, value)| {
                let parts = key.split(',');
                if !parts.clone().any(|part| part == counter)
                    || parts.clone().any(|part| part.starts_with("enemy_"))
                        && !parts.clone().any(|part| part == enemy)
                {
                    return None;
                }
                Some(crate::medal_progress::stat_number(Some(value)).max(0))
            })
            .fold(0, i64::saturating_add),
    )
}

fn deployed_owned_char(
    state: &mut PlayerState,
    battle: &SiracusanoBattle<'_>,
    char_id: &str,
) -> i64 {
    let deployment = combat_count(battle.char_stats, "charId", char_id, "SPAWN");
    if deployment == 0 {
        return 0;
    }
    let own = battle
        .squad
        .get("slots")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|slot| slot.get("charInstId")?.as_i64().filter(|id| *id > 0))
        .any(|id| {
            state
                .get(&["troop", "chars", &id.to_string(), "charId"])
                .as_ref()
                .and_then(Value::as_str)
                == Some(char_id)
        });
    if own { deployment } else { 0 }
}

fn matches_battle(
    state: &mut PlayerState,
    meta: &MissionDef,
    battle: &SiracusanoBattle<'_>,
) -> bool {
    let number = |index| param_at(meta, index).parse::<i64>().ok();
    let stages = || {
        param_at(meta, 1)
            .split('^')
            .any(|stage| stage == battle.stage)
    };
    let branch = param_at(meta, 0);
    match (meta.template.as_str(), branch) {
        ("CompleteAnyStage", "0") => stages() && number(2).is_some_and(|rank| battle.rank >= rank),
        ("CompleteStageAct", "0") => stages(),
        ("CompleteStageAct", "1") => stages() && number(3).is_some_and(|rank| battle.rank >= rank),
        ("CompleteStageCondition", _)
            if param_at(meta, 2) == battle.stage
                && number(1).is_some_and(|rank| battle.rank >= rank) =>
        {
            let target_id = param_at(meta, 3);
            let counter = param_at(meta, 4);
            match branch {
                "8" | "9" => {
                    let enemy_counter = if counter == "killed" {
                        "HP_ZERO"
                    } else {
                        counter
                    };
                    let count = [
                        extra_count(battle.extra_info, target_id, counter),
                        battle.enemy_stats.is_array().then(|| {
                            combat_count(battle.enemy_stats, "enemyId", target_id, enemy_counter)
                        }),
                    ]
                    .into_iter()
                    .flatten()
                    .max();
                    number(5).zip(count).is_some_and(|(target, count)| {
                        if branch == "8" {
                            count >= target
                        } else {
                            count <= target
                        }
                    })
                }
                "13" => number(4)
                    .is_some_and(|count| deployed_owned_char(state, battle, target_id) >= count),
                _ => false,
            }
        }
        _ => false,
    }
}

pub(crate) fn record_siracusano_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    battle: &SiracusanoBattle<'_>,
) -> Result<(), RuleError> {
    let Some(edition) = crate::act21side::edition_at(pkg, started_at, false) else {
        return Ok(());
    };
    if !matches!(battle.rank, 2 | 3) || !unlocked(state) {
        return Ok(());
    }
    for meta in definitions(pkg, edition, false) {
        if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == MISSION_STATE_CLAIMED
            || !conditions_met(state, pkg, &meta)
            || !matches_battle(state, &meta, battle)
        {
            continue;
        }
        let prior = progress_of(state, &meta)
            .first()
            .map(|&(_, value)| value)
            .unwrap_or(0);
        set_node(
            state,
            &meta,
            MISSION_STATE_ACTIVE,
            target_of(&meta),
            prior.saturating_add(1),
        )?;
    }
    Ok(())
}

pub(super) fn claim_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    meta: &MissionDef,
) -> Result<Vec<RewardBundle>, RuleError> {
    if meta.rewards.is_empty() {
        return Err(RuleError::internal("宴会菜单缺少奖励定义"));
    }
    let mut rewards = Vec::new();
    for reward in &meta.rewards {
        if matches!(reward.id.as_str(), ORIGINAL_COIN | RERUN_COIN) {
            // 历史活动任务表沿用旧类型编号。货币所属类型以 ItemTable 为准。
            rewards.push(RewardBundle::new(&reward.id, reward.count, "ACTIVITY_ITEM"));
        } else if meta.mission_group == crate::act21side::RERUN && reward.item_type == "FURN" {
            rewards.extend(crate::act21side::economy::replicate_furniture(
                state, pkg, reward,
            )?);
        } else {
            rewards.push(reward.clone());
        }
    }
    Ok(rewards)
}

pub(super) fn confirm_siracusano_missions(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    claim: ActivityClaim<'_>,
) -> Result<MissionOutcome, RuleError> {
    let mut out = MissionOutcome::default();
    if crate::act21side::edition_at(pkg, now, true) != Some(activity_id) || !unlocked(state) {
        return Ok(out);
    }
    let Some(group) = activity_group(pkg, activity_id) else {
        return Ok(out);
    };
    let mut one = [String::new()];
    let ids = activity_claim_ids(activity_id, claim, &group, &mut one);
    let definitions: HashMap<_, _> = definitions(pkg, activity_id, true)
        .map(|meta| (meta.id.clone(), meta))
        .collect();
    let mut seen = HashSet::new();
    for id in ids
        .iter()
        .filter(|id| group.mission_ids.contains(id) && seen.insert(*id))
    {
        if let Some(meta) = definitions.get(id) {
            confirm_loaded_activity_mission(state, pkg, now, meta, &group, &mut out, true)?;
        }
    }
    Ok(out)
}
