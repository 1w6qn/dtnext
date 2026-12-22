// 只观测单个阻挡者的首次命中，不能用于结算。

use dtnext_rules_core::some_or;
use super::{
    BattleSpec, Cell, Failure, Release,
    empty_board::{CenterPath, Step},
};
use std::collections::BTreeMap;
use std::num::NonZeroU32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Ground,
    Flight,
}

#[derive(Clone, Copy, Debug)]
pub struct EnemyCalibration {
    pub speed_milli_tiles_per_second: NonZeroU32,
    pub hit_points: NonZeroU32,
    pub motion: Motion,
}

pub struct BlockerCalibration {
    pub unit_key: String,
    /// Distance before the blocked tile center, within the incoming leg.
    pub contact_distance_milli_tiles: u16,
    pub windup_ticks: u32,
    pub damage_after_mitigation: NonZeroU32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstHit {
    pub blocker_instance: u16,
    pub enemy_instance: u16,
    pub approach_cell: Cell,
    pub contact_tick: u32,
    pub hit_tick: u32,
    pub remaining_hp: u32,
}

// 敌人在进入阻挡格途中停止，但仍可被阻挡者选中。
pub fn first_blocked_hit(
    spec: &BattleSpec,
    expected_release: &Release,
    paths: &BTreeMap<String, CenterPath>,
    enemies: &BTreeMap<String, EnemyCalibration>,
    blocker: &BlockerCalibration,
) -> Result<Option<FirstHit>, Failure> {
    if spec.level().release != *expected_release {
        return Err(Failure::WrongContent);
    }
    let unit = match spec.board().units.as_slice() {
        [] => return Ok(None),
        [unit] if unit.unit_key == blocker.unit_key && unit.equipment.is_empty() => unit,
        _ => return Err(Failure::Unavailable),
    };
    if !(1..1000).contains(&blocker.contact_distance_milli_tiles) {
        return Err(Failure::Unavailable);
    }

    let distance_into_leg = 1000 - u64::from(blocker.contact_distance_milli_tiles);
    let mut chosen = None;
    for spawn in &spec.level().native_spawns {
        let enemy = enemies.get(&spawn.enemy_key).ok_or(Failure::Unavailable)?;
        let path = paths.get(&spawn.path).ok_or(Failure::Unavailable)?;
        if enemy.motion == Motion::Flight {
            continue;
        }
        if path.start == unit.cell
            || path.steps.is_empty()
            || path.steps.len() > super::empty_board::MAX_ROUTE_STEPS
        {
            return Err(Failure::Unavailable);
        }
        let mut from = path.start;
        let mut candidate = None;
        for (index, step) in path.steps.iter().enumerate() {
            let Step::EnterAdjacentCell(to) = *step else {
                return Err(Failure::Unavailable);
            };
            if from == path.exit
                || u32::from(from.x.abs_diff(to.x)) + u32::from(from.y.abs_diff(to.y)) != 1
            {
                return Err(Failure::Unavailable);
            }
            if to == unit.cell && candidate.is_none() {
                let distance = index as u64 * 1000 + distance_into_leg;
                let travel =
                    (distance * 30).div_ceil(u64::from(enemy.speed_milli_tiles_per_second.get()));
                let contact_tick = u64::from(spawn.start_tick) + travel;
                if contact_tick <= u64::from(spec.level().deadline) {
                    candidate = Some((contact_tick as u32, from));
                }
            }
            from = to;
        }
        if from != path.exit {
            return Err(Failure::Unavailable);
        }
        let (contact_tick, approach_cell) = some_or!(candidate, continue);
        let key = (contact_tick, spawn.local_instance);
        if chosen.is_none_or(|(previous, _, _)| key < previous) {
            chosen = Some((key, approach_cell, enemy.hit_points));
        }
    }
    let Some(((contact_tick, enemy_instance), approach_cell, hit_points)) = chosen else {
        return Ok(None);
    };
    let hit_tick = some_or!(contact_tick.checked_add(blocker.windup_ticks), return Err(Failure::Unavailable));
    if hit_tick > spec.level().deadline {
        return Ok(None);
    }
    Ok(Some(FirstHit {
        blocker_instance: unit.local_instance,
        enemy_instance,
        approach_cell,
        contact_tick,
        hit_tick,
        remaining_hp: hit_points
            .get()
            .saturating_sub(blocker.damage_after_mitigation.get()),
    }))
}
