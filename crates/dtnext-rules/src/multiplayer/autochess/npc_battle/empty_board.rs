// 仅供离线校准中心点路径，不能用于实时房间。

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

// 路径必须是已解析的正交移动，排除寻路、偏移、传送、变速和阻挡等行为。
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
        // 以 tick 与速度的乘积累积时间，避免每过一格都引入舍入误差。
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
