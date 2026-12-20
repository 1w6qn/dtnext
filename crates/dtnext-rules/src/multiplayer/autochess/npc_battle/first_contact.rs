//! Bounded offline observation: one ordinary blocker and its first hit.
//! Does not implement ServerEvaluator or produce a settlement result.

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

/// Explicit calibration, not inferred native timing or character stats.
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
    /// Resolved physical hit after mitigation, supplied by the fixture.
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

/// Probe only the first blocked target of a single plain unit. An enemy
/// stops on the incoming leg, but remains a target of the unit blocking it.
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
        let Some((contact_tick, approach_cell)) = candidate else {
            continue;
        };
        let key = (contact_tick, spawn.local_instance);
        if chosen.is_none_or(|(previous, _, _)| key < previous) {
            chosen = Some((key, approach_cell, enemy.hit_points));
        }
    }
    let Some(((contact_tick, enemy_instance), approach_cell, hit_points)) = chosen else {
        return Ok(None);
    };
    let Some(hit_tick) = contact_tick.checked_add(blocker.windup_ticks) else {
        return Err(Failure::Unavailable);
    };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiplayer::autochess::npc_battle::{
        LevelContent, NpcBoard, OwnedUnit, RoundKey, WaveFragment, native_geometry::NativeGeometry,
    };

    const SLIME: &str = "enemy_1007_slime";
    const FLYING_PLACEHOLDER: &str = "enemy_1005_yokai";

    fn cell(x: u16, y: u16) -> Cell {
        Cell { x, y }
    }

    #[test]
    #[ignore = "requires local e79 R1 LevelData export"]
    fn e79_r1_first_blocked_hit_observes_real_routes_and_local_ordinals() {
        let file = std::env::var_os("DTNEXT_NPC_LEVEL_JSON").expect("e79 R1 LevelData export");
        let data = std::fs::read(file).unwrap();
        let map: NativeGeometry = serde_json::from_slice(&data).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&data).unwrap();
        let actions = raw["waves"][0]["fragments"][0]["actions"]
            .as_array()
            .unwrap();
        let fixture_fragment = |key: &str, route: u64, at: f64, cadence: f64| {
            let action = actions.iter().find(|a| a["key"] == key).unwrap();
            assert_eq!(action["count"], 2);
            assert_eq!(action["routeIndex"], route);
            assert_eq!(action["preDelay"].as_f64(), Some(at));
            assert_eq!(action["interval"].as_f64(), Some(cadence));
            WaveFragment {
                enemy_key: key.into(),
                path: route.to_string(),
                start_ticks: vec![(at * 30.0) as u32, ((at + cadence) * 30.0) as u32],
            }
        };
        let literal = fixture_fragment(SLIME, 0, 3.0, 5.0);
        // Native raw placeholder, not a resolved faction draw.
        let flyer = fixture_fragment(FLYING_PLACEHOLDER, 2, 12.0, 3.0);
        let paths = [
            ("0".into(), map.center_path(0).unwrap()),
            ("2".into(), map.center_path(2).unwrap()),
        ]
        .into_iter()
        .collect();
        let release = Release {
            activity: "act3autochess".into(),
            version: "V3_1_1".into(),
            content: "e79-offline-r1-contact-fixture".into(),
        };
        let make_spec = |with_unit, fragments: &[WaveFragment]| {
            let level = LevelContent::from_wave_fragments(
                release.clone(),
                "level_act3autochess_01".into(),
                1350,
                [cell(7, 0)].into_iter().collect(),
                ["0".into(), "2".into()].into_iter().collect(),
                fragments,
            )
            .unwrap();
            let unit = OwnedUnit {
                local_instance: 1,
                cell: cell(7, 0),
                unit_key: "fixture-plain-blocker".into(),
                equipment: vec![],
                direction: 0,
            };
            BattleSpec::seal(
                &level,
                &release,
                NpcBoard {
                    round: RoundKey {
                        local_room: "offline".into(),
                        npc_seat: 1,
                        round: 1,
                    },
                    level: level.level.clone(),
                    seed: 0,
                    units: if with_unit { vec![unit] } else { vec![] },
                    limit: 1,
                },
            )
            .unwrap()
        };
        let ground = EnemyCalibration {
            speed_milli_tiles_per_second: NonZeroU32::new(1000).unwrap(),
            hit_points: NonZeroU32::new(100).unwrap(),
            motion: Motion::Ground,
        };
        let enemies = [
            (SLIME.into(), ground),
            (
                FLYING_PLACEHOLDER.into(),
                EnemyCalibration {
                    motion: Motion::Flight,
                    ..ground
                },
            ),
        ]
        .into_iter()
        .collect();
        let blocker = BlockerCalibration {
            unit_key: "fixture-plain-blocker".into(),
            contact_distance_milli_tiles: 750,
            windup_ticks: 5,
            damage_after_mitigation: NonZeroU32::new(35).unwrap(),
        };
        let probe = |with_unit, fragments: &[WaveFragment]| {
            first_blocked_hit(
                &make_spec(with_unit, fragments),
                &release,
                &paths,
                &enemies,
                &blocker,
            )
            .unwrap()
        };
        assert_eq!(probe(false, &[flyer.clone(), literal.clone()]), None);
        assert_eq!(probe(true, &[flyer.clone()]), None);
        // Expanded IDs 1/2 belong to the flight placeholder; the first ground
        // enemy retains ID 3 even though its spawn and contact are earlier.
        assert_eq!(
            probe(true, &[flyer, literal]),
            Some(FirstHit {
                blocker_instance: 1,
                enemy_instance: 3,
                approach_cell: cell(8, 0),
                contact_tick: 98,
                hit_tick: 103,
                remaining_hp: 65,
            })
        );
    }
}
