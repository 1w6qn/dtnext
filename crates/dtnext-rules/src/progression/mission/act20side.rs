use std::collections::BTreeSet;

use super::*;
use crate::act20side::{active_id, stage_belongs, ORIGINAL, RERUN};

pub(crate) enum Act20sideEvent<'a> {
    SeekAccessories(i64),
    ConfirmExhiCar(&'a [String]),
    ApprovalCar,
    PassStageWithCar {
        stage_id: &'a str,
        stars: i64,
        accessories: &'a [String],
    },
}

pub(crate) struct Act20sideBattle<'a> {
    pub stage_id: &'a str,
    pub stars: i64,
    pub kills: i64,
    pub clears: i64,
    pub extra_info: &'a Value,
    pub accessories: &'a [String],
}

pub(super) fn is_edition(id: &str) -> bool {
    matches!(id, ORIGINAL | RERUN)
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

fn target(meta: &MissionDef) -> i64 {
    match meta.template.as_str() {
        "Act20sideSeekAccessories" | "Act20sideApprovalCar" => int_or(param_at(meta, 1), 0),
        "Act20sideGainAccessories" => int_or(param_at(meta, 2), 0),
        _ => target_of(meta),
    }
}

fn prior_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    progress_of(state, meta)
        .first()
        .map(|(_, value)| *value)
        .unwrap_or(0)
}

fn owned_count(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    let ids: BTreeSet<_> = param_at(meta, 1)
        .split(';')
        .filter(|id| !id.is_empty())
        .collect();
    ids.into_iter()
        .filter(|id| {
            state
                .get_i64(&["car", "accessories", id, "num"])
                .unwrap_or(0)
                > 0
        })
        .count() as i64
}

pub(super) fn refresh_claim(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    meta: &MissionDef,
    group: &GroupDef,
) -> Result<bool, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
        || !activity_reward_window_open(state, pkg, now, meta, group)
    {
        return Ok(false);
    }
    let target = target(meta);
    if target <= 0 {
        return Ok(false);
    }
    let mut value = prior_value(state, meta);
    if meta.template == "Act20sideGainAccessories" && param_at(meta, 0) == "0" {
        value = value.max(owned_count(state, meta));
    }
    write_node(state, meta, MISSION_STATE_ACTIVE, target, value)
}

pub(crate) fn refresh_act20side(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
) -> Result<(), RuleError> {
    if !is_edition(activity_id) {
        return Ok(());
    }
    let Some(group) = activity_group(pkg, activity_id) else {
        return Ok(());
    };
    for meta in definitions(pkg, activity_id) {
        refresh_claim(state, pkg, now, &meta, &group)?;
    }
    Ok(())
}

fn matches_loadout(allowed: &str, count: &str, accessories: &[String]) -> bool {
    let count = int_or(count, 0);
    // 液罐仓和扩展插槽可同时装备两个相同配件，按已装配槽位计件。
    count > 0
        && accessories
            .iter()
            .filter(|id| !id.is_empty() && allowed.split(';').any(|entry| entry == id.as_str()))
            .count() as i64
            >= count
}

fn pass_with_car(meta: &MissionDef, stage_id: &str, stars: i64, accessories: &[String]) -> bool {
    let [branch, min_stars, stage, allowed, count] = meta.param.as_slice() else {
        return false;
    };
    branch == "0"
        && stage == stage_id
        && stars >= int_or(min_stars, i64::MAX)
        && matches_loadout(allowed, count, accessories)
}

#[derive(Clone, Copy)]
enum Advance {
    Best(i64),
    Add(i64),
}

impl Advance {
    fn apply(self, prior: i64) -> i64 {
        match self {
            Self::Best(value) => prior.max(value),
            Self::Add(value) => prior.saturating_add(value.max(0)),
        }
    }
}

fn car_advance(meta: &MissionDef, event: &Act20sideEvent<'_>) -> Option<Advance> {
    match (meta.template.as_str(), param_at(meta, 0), event) {
        ("Act20sideSeekAccessories", "0", Act20sideEvent::SeekAccessories(count)) => {
            Some(Advance::Add(*count))
        }
        ("Act20sideApprovalCar", "0", Act20sideEvent::ApprovalCar) => Some(Advance::Add(1)),
        ("Act20sideConfirmExhiCar", "0", Act20sideEvent::ConfirmExhiCar(accessories))
            if matches_loadout(param_at(meta, 1), param_at(meta, 2), accessories) =>
        {
            Some(Advance::Best(1))
        }
        (
            "Act20sidePassStageWithCar",
            "0",
            Act20sideEvent::PassStageWithCar {
                stage_id,
                stars,
                accessories,
            },
        ) if pass_with_car(meta, stage_id, *stars, accessories) => Some(Advance::Best(1)),
        ("CompleteAnyStage", "0", Act20sideEvent::PassStageWithCar { stage_id, .. })
            if param_at(meta, 1) == *stage_id && param_at(meta, 2) == "1" =>
        {
            Some(Advance::Best(1))
        }
        _ => None,
    }
}

pub(crate) fn record_act20side(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    activity_id: &str,
    event: Act20sideEvent<'_>,
) -> Result<(), RuleError> {
    let is_pack_claim = matches!(event, Act20sideEvent::SeekAccessories(_));
    if !is_edition(activity_id) || (!is_pack_claim && active_id(pkg, now) != Some(activity_id)) {
        return Ok(());
    }
    let Some(group) = activity_group(pkg, activity_id) else {
        return Ok(());
    };
    for meta in definitions(pkg, activity_id) {
        if let Some(advance) = car_advance(&meta, &event) {
            if !is_pack_claim || activity_reward_window_open(state, pkg, now, &meta, &group) {
                update_on_event(state, pkg, &group, &meta, advance)?;
            }
        }
    }
    Ok(())
}

fn battle_advance(meta: &MissionDef, battle: &Act20sideBattle<'_>) -> Option<Advance> {
    let stage_matches = param_at(meta, 1).split('^').any(|id| id == battle.stage_id);
    let minimum_stars = |index| int_or(param_at(meta, index), i64::MAX);
    match (meta.template.as_str(), param_at(meta, 0)) {
        ("CompleteAnyStage", "0") if stage_matches && battle.stars >= minimum_stars(2) => {
            Some(Advance::Best(1))
        }
        ("CompleteStageAct", "0") if stage_matches && battle.stars >= 2 => {
            Some(Advance::Add(battle.clears))
        }
        ("CompleteStageAct", "1") if stage_matches && battle.stars >= minimum_stars(3) => {
            Some(Advance::Add(battle.clears))
        }
        ("StageWithEnemyKill", "6") if stage_matches && battle.stars >= minimum_stars(3) => {
            Some(Advance::Best(battle.kills))
        }
        ("Act20sidePassStageWithCar", "0")
            if pass_with_car(meta, battle.stage_id, battle.stars, battle.accessories) =>
        {
            Some(Advance::Best(1))
        }
        ("CompleteStageSimpleAtLeastId" | "CompleteStageSimpleAtMostId", "0")
            if param_at(meta, 2) == battle.stage_id && battle.stars >= minimum_stars(1) =>
        {
            let key = format!("SIMPLE,{},{}", param_at(meta, 3), param_at(meta, 4));
            let count = battle
                .extra_info
                .get(&key)
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let limit = param_at(meta, 5).parse::<i64>().ok()?;
            let met = if meta.template == "CompleteStageSimpleAtLeastId" {
                count >= limit
            } else {
                count <= limit
            };
            met.then_some(Advance::Best(1))
        }
        _ => None,
    }
}

fn update_on_event(
    state: &mut PlayerState,
    pkg: &Package,
    group: &GroupDef,
    meta: &MissionDef,
    advance: Advance,
) -> Result<Option<(i64, i64)>, RuleError> {
    if state_of(state, &meta.ty, &meta.id) == MISSION_STATE_CLAIMED
        || !conditions_met(state, pkg, meta)
        || !group.mission_ids.contains(&meta.id)
        || !group_unlocked(state, group)
    {
        return Ok(None);
    }
    let target = target(meta);
    let prior = prior_value(state, meta);
    let value = advance.apply(prior);
    if target > 0 && value > prior && write_node(state, meta, MISSION_STATE_ACTIVE, target, value)?
    {
        return Ok(Some((target, value)));
    }
    Ok(None)
}

pub(crate) fn record_act20side_battle(
    state: &mut PlayerState,
    pkg: &Package,
    started_at: i64,
    battle: &Act20sideBattle<'_>,
) -> Result<Vec<(String, i64, i64)>, RuleError> {
    if !stage_belongs(battle.stage_id) {
        return Ok(Vec::new());
    }
    let Some(id) = active_id(pkg, started_at) else {
        return Ok(Vec::new());
    };
    let Some(group) = activity_group(pkg, id) else {
        return Ok(Vec::new());
    };
    let mut advances = Vec::new();
    for meta in definitions(pkg, id) {
        let Some(advance) = battle_advance(&meta, battle) else {
            continue;
        };
        if let Some((target, value)) = update_on_event(state, pkg, &group, &meta, advance)? {
            advances.push((meta.id, target, value));
        }
    }
    Ok(advances)
}

pub fn restore_act20side_progress(
    state: &mut PlayerState,
    advances: &[(String, i64, i64)],
) -> Result<(), RuleError> {
    for (id, target, value) in advances {
        if *target <= 0 || state_of(state, ACTIVITY_MISSION_TYPE, id) == MISSION_STATE_CLAIMED {
            continue;
        }
        let meta = MissionDef {
            id: id.clone(),
            ty: ACTIVITY_MISSION_TYPE.to_owned(),
            ..Default::default()
        };
        let value = (*value).max(prior_value(state, &meta));
        write_node(state, &meta, MISSION_STATE_ACTIVE, *target, value)?;
    }
    Ok(())
}
