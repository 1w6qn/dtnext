//! Strict straight-route adapter for already-extracted native LevelData JSON.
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

#[derive(Deserialize, Clone, Copy)]
struct Position {
    col: u16,
    row: u16,
}

#[derive(Deserialize)]
struct Vector {
    x: f32,
    y: f32,
}

impl NativeGeometry {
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
