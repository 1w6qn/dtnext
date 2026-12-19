//! Offline movement calibration only. These inputs are cell-center paths,
//! not a parser for arbitrary Unity routes and not eligible for live rooms.

use std::collections::BTreeMap;

use super::{BattleSpec, Cell, Disposition, EnemyResolution, Failure, Release, ServerEvaluator};

const TICKS_PER_SECOND: u32 = 30;
pub(super) const MAX_ROUTE_STEPS: usize = 256;
const CELL_DISTANCE: u64 = 1_000;

#[derive(Debug, Clone, Copy)]
pub enum Step {
    EnterAdjacentCell(Cell),
    Wait(u32),
}

/// Each path is an already-resolved chain of orthogonal tile-center movements.
/// The calibration input must not contain pathfinding, offsets, teleportation,
/// random motion, speed changes, absolute waits, blockers or special skills.
#[derive(Debug, Clone)]
pub struct CenterPath {
    pub start: Cell,
    pub exit: Cell,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone)]
pub struct EmptyBoardCalibration {
    pub release: Release,
    pub level: String,
    pub paths: BTreeMap<String, CenterPath>,
    /// Calibrated speed in milli-tiles per second; not a context-free Unity stat.
    pub speeds: BTreeMap<String, u32>,
}

impl CenterPath {
    fn exit_tick(&self, start: u32, speed: u32, deadline: u32) -> Result<u32, Failure> {
        if self.steps.is_empty() || self.steps.len() > MAX_ROUTE_STEPS || speed == 0 {
            return Err(Failure::Unavailable);
        }
        // Accumulate time in (ticks * speed), instead of rounding each
        // tile boundary. A fixed wait takes an exact integral number of ticks.
        let mut clock = u64::from(start) * u64::from(speed);
        let mut from = self.start;
        let mut reached = false;
        for step in &self.steps {
            if reached {
                return Err(Failure::Unavailable);
            }
            match *step {
                Step::EnterAdjacentCell(to) => {
                    if u32::from(from.x.abs_diff(to.x)) + u32::from(from.y.abs_diff(to.y)) != 1 {
                        return Err(Failure::Unavailable);
                    }
                    clock += CELL_DISTANCE * u64::from(TICKS_PER_SECOND);
                    from = to;
                    reached = from == self.exit;
                }
                Step::Wait(ticks) => {
                    if ticks > deadline {
                        return Err(Failure::Unavailable);
                    }
                    clock += u64::from(ticks) * u64::from(speed);
                }
            }
            if clock > u64::from(deadline) * u64::from(speed) {
                return Err(Failure::Unavailable);
            }
        }
        if self.start == self.exit || !reached {
            return Err(Failure::Unavailable);
        }
        Ok(clock.div_ceil(u64::from(speed)) as u32)
    }
}

impl ServerEvaluator for EmptyBoardCalibration {
    fn evaluate(&self, spec: &BattleSpec) -> Result<Vec<EnemyResolution>, Failure> {
        if spec.level().release != self.release || spec.level().level != self.level {
            return Err(Failure::WrongContent);
        }
        if !spec.board().units.is_empty() {
            return Err(Failure::Unavailable);
        }

        let mut rows = spec
            .level()
            .native_spawns
            .iter()
            .map(|spawn| {
                let path = self.paths.get(&spawn.path).ok_or(Failure::Unavailable)?;
                let speed = *self
                    .speeds
                    .get(&spawn.enemy_key)
                    .ok_or(Failure::Unavailable)?;
                Ok(EnemyResolution {
                    local_instance: spawn.local_instance,
                    exit_tick: path.exit_tick(spawn.start_tick, speed, spec.level().deadline)?,
                    disposition: Disposition::Escaped,
                })
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        rows.sort_by_key(|row| (row.exit_tick, row.local_instance));
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multiplayer::autochess::npc_battle::{
        run, LevelContent, LocalLevelContent, NpcBoard, OwnedUnit, RoundKey, WaveFragment,
    };

    fn cell(x: u16, y: u16) -> Cell {
        Cell { x, y }
    }

    impl LocalLevelContent for LevelContent {
        fn resolve_round(&self, _: &Release, _: &str) -> Option<LevelContent> {
            Some(self.clone())
        }
    }

    #[test]
    fn empty_board_calibration_preserves_occurrences_and_exit_order() {
        let release = Release {
            activity: "offline-test".into(),
            version: "0".into(),
            content: "cell-center-calibration".into(),
        };
        let fragments = [
            WaveFragment { enemy_key: "fast".into(), path: "path".into(), start_ticks: vec![7] },
            WaveFragment { enemy_key: "slow".into(), path: "path".into(), start_ticks: vec![1] },
            WaveFragment { enemy_key: "fast".into(), path: "path".into(), start_ticks: vec![7] },
        ];
        let load = |fragments: &[WaveFragment]| LevelContent::from_wave_fragments(
            release.clone(), "grid".into(), 45,
            [cell(0, 1)].into_iter().collect(), ["path".into()].into_iter().collect(), fragments,
        );
        let level = load(&fragments).unwrap();
        let mut invalid = fragments[0].clone();
        invalid.start_ticks.clear();
        assert_eq!(load(&[invalid.clone()]), Err(Failure::InvalidSpawn));
        invalid.start_ticks = vec![0; 1025];
        assert_eq!(load(&[invalid.clone()]), Err(Failure::InvalidSpawn));
        invalid.start_ticks = vec![45];
        assert_eq!(load(&[invalid.clone()]), Err(Failure::InvalidSpawn));
        invalid.start_ticks = vec![0, 1];
        invalid.path = "missing".into();
        assert_eq!(load(&[invalid]), Err(Failure::InvalidSpawn));
        let mut board = NpcBoard {
            round: RoundKey {
                local_room: "offline".into(),
                npc_seat: 1,
                round: 1,
            },
            level: level.level.clone(),
            seed: 5,
            units: vec![],
            limit: 1,
        };
        let mut cpu = EmptyBoardCalibration {
            release: release.clone(),
            level: level.level.clone(),
            paths: [(
                "path".into(),
                CenterPath {
                    start: cell(0, 0),
                    exit: cell(1, 1),
                    steps: vec![
                        Step::EnterAdjacentCell(cell(0, 1)),
                        Step::Wait(4),
                        Step::EnterAdjacentCell(cell(1, 1)),
                    ],
                },
            )]
            .into_iter()
            .collect(),
            speeds: [("slow".into(), 1501), ("fast".into(), 5000)]
                .into_iter()
                .collect(),
        };
        let mut wrong_ordinal = level.clone();
        wrong_ordinal.native_spawns[0].local_instance += 2048;
        assert_eq!(
            BattleSpec::seal(&wrong_ordinal, &release, board.clone()),
            Err(Failure::InvalidSpawn),
        );
        let spec = BattleSpec::seal(&level, &release, board.clone()).unwrap();
        let rows = cpu.evaluate(&spec).unwrap();
        assert_eq!(
            spec.level()
                .native_spawns
                .iter()
                .map(|s| s.local_instance)
                .collect::<Vec<_>>(),
            [2, 1, 3]
        );
        // Fast: 7 + 6 + 4 + 6 = 23 (ordered by ID on the tie).
        // Slow: ceil(1 + 30_000/1501 + 4 + 30_000/1501) = 45.
        assert_eq!(
            rows.iter()
                .map(|s| (s.local_instance, s.exit_tick))
                .collect::<Vec<_>>(),
            [(1, 23), (3, 23), (2, 45)]
        );
        assert_eq!(rows, cpu.evaluate(&spec).unwrap());
        assert_eq!(run(&spec, &cpu).unwrap().leaks(), [1, 3, 2]);

        board.units.push(OwnedUnit {
            local_instance: 1,
            cell: cell(0, 1),
            unit_key: "unmodeled".into(),
            equipment: vec![],
            direction: 0,
        });
        let with_unit = BattleSpec::seal(&level, &release, board).unwrap();
        assert_eq!(run(&with_unit, &cpu), Err(Failure::Unavailable));
        cpu.speeds.insert("slow".into(), 1200);
        assert_eq!(run(&spec, &cpu), Err(Failure::Unavailable));
        cpu.speeds.remove("slow");
        assert_eq!(run(&spec, &cpu), Err(Failure::Unavailable));
        cpu.speeds.insert("slow".into(), 1501);
        cpu.paths.get_mut("path").unwrap().steps[0] = Step::EnterAdjacentCell(cell(1, 1));
        assert_eq!(run(&spec, &cpu), Err(Failure::Unavailable));
        cpu.release.version = "1".into();
        assert_eq!(run(&spec, &cpu), Err(Failure::WrongContent));
    }
}
