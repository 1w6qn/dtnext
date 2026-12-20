//! Strict centerline adapter for already-extracted native LevelData JSON.
//! This establishes geometry only, not Unity movement timing or combat parity.

use serde::Deserialize;

use super::{
    Cell, Failure,
    empty_board::{CenterPath, Step},
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeGeometry {
    map_data: MapData,
    routes: Vec<Route>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MapData {
    map: Matrix,
    tiles: Vec<Tile>,
    effects: Vec<serde_json::Value>,
    block_edges: Vec<serde_json::Value>,
    layer_rects: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Matrix {
    column_size: u16,
    row_size: u16,
    matrix_data: Vec<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tile {
    tile_key: String,
    passable_mask: u8,
    height_type: u8,
    effects: Vec<serde_json::Value>,
    blackboard: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Route {
    start_position: Position,
    end_position: Position,
    checkpoints: Vec<serde_json::Value>,
    motion_mode: u8,
    spawn_offset: Vector,
    spawn_random_range: Vector,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
struct Position {
    col: u16,
    row: u16,
}

#[derive(Deserialize)]
struct Vector {
    x: f32,
    y: f32,
}

impl Vector {
    fn is_zero(&self) -> bool {
        self.x == 0.0 && self.y == 0.0
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Checkpoint {
    #[serde(rename = "type")]
    kind: u8,
    position: Position,
    randomize_reach_offset: bool,
    reach_distance: f32,
    reach_offset: Vector,
    time: f32,
}

impl NativeGeometry {
    /// Resolve only the supported featureless ground and flight centerlines.
    pub fn center_path(&self, route_index: usize) -> Result<CenterPath, Failure> {
        let route = self.routes.get(route_index).ok_or(Failure::Unavailable)?;
        if route.motion_mode == 0 {
            return self.straight_ground_path(route_index);
        }
        let m = &self.map_data.map;
        if route.motion_mode != 1
            || route.checkpoints.is_empty()
            || route.checkpoints.len() > super::empty_board::MAX_ROUTE_STEPS
            || [&route.spawn_offset, &route.spawn_random_range]
                .iter()
                .any(|v| !v.is_zero())
            || !self.map_data.effects.is_empty()
            || !self.map_data.block_edges.is_empty()
            || !self.map_data.layer_rects.is_empty()
            || m.matrix_data.len() != usize::from(m.column_size) * usize::from(m.row_size)
        {
            return Err(Failure::Unavailable);
        }

        let start = route.start_position;
        let exit = route.end_position;
        let cell = |p: Position| Cell { x: p.col, y: p.row };
        let check_tile = |p: Position| {
            if p.col >= m.column_size || p.row >= m.row_size {
                return Err(Failure::Unavailable);
            }
            let idx = usize::from(m.row_size - 1 - p.row) * usize::from(m.column_size)
                + usize::from(p.col);
            let t = self
                .map_data
                .tiles
                .get(m.matrix_data[idx])
                .ok_or(Failure::Unavailable)?;
            // Bit 1 is flight passability; a flight-only tile is not a ground obstacle here.
            if !matches!(t.passable_mask, 2 | 3)
                || !t.effects.is_empty()
                || !t.blackboard.is_empty()
            {
                return Err(Failure::Unavailable);
            }
            Ok(())
        };

        check_tile(start)?;
        let mut from = start;
        let mut steps = Vec::new();
        let checkpoints = route.checkpoints.iter().map(|raw| {
            let waypoint: Checkpoint =
                serde_json::from_value(raw.clone()).map_err(|_| Failure::Unavailable)?;
            if waypoint.kind != 0
                || waypoint.time != 0.0
                || waypoint.reach_distance != 0.0
                || waypoint.randomize_reach_offset
                || !waypoint.reach_offset.is_zero()
            {
                return Err(Failure::Unavailable);
            }
            Ok(waypoint.position)
        });
        let leg_count = route.checkpoints.len() + 1;
        for (index, to) in checkpoints.chain(std::iter::once(Ok(exit))).enumerate() {
            let to = to?;
            check_tile(to)?;
            if from == to || (from.col != to.col && from.row != to.row) {
                return Err(Failure::Unavailable);
            }
            while from != to {
                if steps.len() == super::empty_board::MAX_ROUTE_STEPS {
                    return Err(Failure::Unavailable);
                }
                from.col = from.col.saturating_add_signed(to.col.cmp(&from.col) as i16);
                from.row = from.row.saturating_add_signed(to.row.cmp(&from.row) as i16);
                if from == exit && (index + 1 != leg_count || from != to) {
                    return Err(Failure::Unavailable);
                }
                check_tile(from)?;
                steps.push(Step::EnterAdjacentCell(cell(from)));
            }
        }
        if start == exit {
            return Err(Failure::Unavailable);
        }
        Ok(CenterPath {
            start: cell(start),
            exit: cell(exit),
            steps,
        })
    }

    /// Admit only a featureless, fully open axis-aligned ground corridor.
    /// A diagonal permission flag cannot shorten this particular geometry.
    /// Never approximate around corners, across blockers, or through checkpoints.
    pub fn straight_ground_path(&self, route_index: usize) -> Result<CenterPath, Failure> {
        let r = self.routes.get(route_index).ok_or(Failure::Unavailable)?;
        let m = &self.map_data.map;
        let a = r.start_position;
        let b = r.end_position;
        let distance = u32::from(a.col.abs_diff(b.col)) + u32::from(a.row.abs_diff(b.row));
        if r.motion_mode != 0
            || !r.checkpoints.is_empty()
            || [&r.spawn_offset, &r.spawn_random_range]
                .iter()
                .any(|v| v.x != 0.0 || v.y != 0.0)
            || !self.map_data.effects.is_empty()
            || !self.map_data.block_edges.is_empty()
            || !self.map_data.layer_rects.is_empty()
            || m.matrix_data.len() != usize::from(m.column_size) * usize::from(m.row_size)
            || distance == 0
            || distance > super::empty_board::MAX_ROUTE_STEPS as u32
            || (a.col != b.col && a.row != b.row)
            || [a, b]
                .iter()
                .any(|p| p.col >= m.column_size || p.row >= m.row_size)
        {
            return Err(Failure::Unavailable);
        }
        let cell = |p: Position| Cell { x: p.col, y: p.row };
        let mut p = a;
        let mut steps = Vec::with_capacity(distance as usize);
        loop {
            // Matrix rows start at the screen top; route rows count from the bottom.
            let idx = usize::from(m.row_size - 1 - p.row) * usize::from(m.column_size)
                + usize::from(p.col);
            let t = self
                .map_data
                .tiles
                .get(m.matrix_data[idx])
                .ok_or(Failure::Unavailable)?;
            let expected = if p.col == a.col && p.row == a.row {
                "tile_start"
            } else if p.col == b.col && p.row == b.row {
                "tile_end"
            } else {
                "tile_road"
            };
            if t.tile_key != expected
                || t.passable_mask != 3
                || t.height_type != 0
                || !t.effects.is_empty()
                || !t.blackboard.is_empty()
            {
                return Err(Failure::Unavailable);
            }
            if p.col == b.col && p.row == b.row {
                break;
            }
            if p.col < b.col {
                p.col += 1;
            } else if p.col > b.col {
                p.col -= 1;
            } else if p.row < b.row {
                p.row += 1;
            } else {
                p.row -= 1;
            }
            steps.push(Step::EnterAdjacentCell(cell(p)));
        }
        Ok(CenterPath {
            start: cell(a),
            exit: cell(b),
            steps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires the existing same-version offline LevelData export"]
    fn e79_r1_flight_follows_all_eight_move_checkpoints() {
        let file = std::env::var_os("DTNEXT_NPC_LEVEL_JSON").expect("e79 R1 LevelData export");
        let bytes = std::fs::read(file).unwrap();
        let raw: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            raw["waves"][0]["fragments"][0]["actions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|action| {
                    action["actionType"] == 0
                        && action["routeIndex"] == 2
                        && action["key"] == "enemy_1005_yokai"
                })
        );
        let mut geometry: NativeGeometry = serde_json::from_slice(&bytes).unwrap();
        let path = geometry.center_path(2).unwrap();
        assert_eq!(path.start, Cell { x: 8, y: 0 });
        assert_eq!(path.exit, Cell { x: 0, y: 0 });
        let steps: Vec<_> = path
            .steps
            .iter()
            .map(|step| match step {
                Step::EnterAdjacentCell(cell) => (cell.x, cell.y),
                Step::Wait(_) => panic!("flight route has no wait"),
            })
            .collect();
        assert_eq!(
            steps,
            [
                (7, 0),
                (7, 1),
                (7, 2),
                (7, 3),
                (6, 3),
                (5, 3),
                (5, 2),
                (5, 1),
                (5, 0),
                (4, 0),
                (3, 0),
                (3, 1),
                (3, 2),
                (3, 3),
                (2, 3),
                (2, 2),
                (2, 1),
                (2, 0),
                (1, 0),
                (0, 0),
            ]
        );
        assert_eq!(geometry.center_path(0).unwrap().steps.len(), 8);
        assert_eq!(geometry.center_path(1).unwrap().steps.len(), 8);

        // An otherwise compatible high, flight-only tile must not be treated as ground.
        let m = &geometry.map_data.map;
        let flight_only_index = geometry
            .map_data
            .tiles
            .iter()
            .position(|tile| tile.passable_mask == 2)
            .unwrap();
        let checkpoint = usize::from(m.row_size - 1 - 3) * usize::from(m.column_size) + 7;
        geometry.map_data.map.matrix_data[checkpoint] = flight_only_index;
        assert_eq!(geometry.center_path(2).unwrap().steps.len(), 20);

        let first = geometry.routes[2].checkpoints[0].clone();
        for (key, value) in [
            ("type", serde_json::json!(1)),
            ("time", serde_json::json!(1.0)),
            ("randomizeReachOffset", serde_json::json!(true)),
            ("reachOffset", serde_json::json!({"x": 0.125, "y": 0.0})),
            ("reachDistance", serde_json::json!(0.25)),
            ("position", serde_json::json!({"col": 7, "row": 1})),
            ("position", serde_json::json!({"col": 9, "row": 0})),
        ] {
            geometry.routes[2].checkpoints[0] = first.clone();
            geometry.routes[2].checkpoints[0][key] = value;
            assert!(
                matches!(geometry.center_path(2), Err(Failure::Unavailable)),
                "{key}"
            );
        }
    }

    #[test]
    #[ignore = "requires the existing same-version offline LevelData export"]
    fn e79_r1_only_the_two_ground_corridors_are_admitted() {
        let path = std::env::var_os("DTNEXT_NPC_LEVEL_JSON").expect("e79 R1 LevelData export");
        let bytes = std::fs::read(path).unwrap();
        let mut geometry: NativeGeometry = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(
            (
                geometry.map_data.map.column_size,
                geometry.map_data.map.row_size
            ),
            (9, 5)
        );
        assert_eq!(geometry.routes.len(), 3);
        for index in [0, 1] {
            let path = geometry.straight_ground_path(index).unwrap();
            assert_eq!(path.start, Cell { x: 8, y: 0 });
            assert_eq!(path.exit, Cell { x: 0, y: 0 });
            let steps: Vec<_> = path
                .steps
                .iter()
                .map(|step| match step {
                    Step::EnterAdjacentCell(cell) => *cell,
                    Step::Wait(_) => panic!("route has no wait"),
                })
                .collect();
            assert_eq!(
                steps,
                (0..8).rev().map(|x| Cell { x, y: 0 }).collect::<Vec<_>>()
            );
        }
        assert!(matches!(
            geometry.straight_ground_path(2),
            Err(Failure::Unavailable)
        ));
        assert!(matches!(
            geometry.straight_ground_path(3),
            Err(Failure::Unavailable)
        ));
        // The first tile in the final matrix row is the exit. Redirecting it
        // to a different tile rejects the entire path, rather than detouring.
        geometry.map_data.map.matrix_data[36] = 9;
        assert!(matches!(
            geometry.straight_ground_path(0),
            Err(Failure::Unavailable)
        ));
    }
}
