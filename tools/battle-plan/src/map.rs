use anyhow::{Context, Result, bail, ensure};
use dtnext_data::Record;
use dtnext_plan_stream::Budget;
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, BinaryHeap},
};

type Cell = u16;
const WORDS: usize = 8;
pub const MAX_CELLS: usize = 64 * WORDS;
pub const HIDDEN: u16 = u16::MAX;
pub const CARDINAL: u32 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Facing {
    Right,
    Up,
    Left,
    Down,
}
impl Facing {
    pub const ALL: [Self; 4] = [Self::Right, Self::Up, Self::Left, Self::Down];
    fn rotate(self, r: i16, c: i16) -> (i16, i16) {
        match self {
            Self::Right => (r, c),
            Self::Up => (c, -r),
            Self::Left => (-r, -c),
            Self::Down => (-c, r),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Hash)]
pub struct Mask([u64; WORDS]);
impl Mask {
    pub fn add(&mut self, i: Cell) {
        self.0[i as usize / 64] |= 1u64 << (i % 64);
    }
    pub fn has(self, i: Cell) -> bool {
        i < MAX_CELLS as u16 && self.0[i as usize / 64] & (1u64 << (i % 64)) != 0
    }
    pub fn overlap(self, other: Self) -> u32 {
        self.0
            .iter()
            .zip(other.0)
            .map(|(a, b)| (a & b).count_ones())
            .sum()
    }
    pub fn cells(self) -> impl Iterator<Item = Cell> {
        self.0.into_iter().enumerate().flat_map(|(word, mut bits)| {
            std::iter::from_fn(move || {
                if bits == 0 {
                    return None;
                }
                let i = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                Some((word * 64 + i) as Cell)
            })
        })
    }
}
#[derive(Clone, Debug, Default)]
pub struct Tile {
    pub deploy: u8,
    pub walk: bool,
    pub fly: bool,
    pub goal: bool,
    pub origin: bool,
}
#[derive(Clone, Debug)]
pub struct Board {
    pub rows: u16,
    pub cols: u16,
    pub tiles: Vec<Tile>,
    edges: BTreeSet<(Cell, Cell)>,
}

impl Board {
    pub fn cell(&self, r: i16, c: i16) -> Option<Cell> {
        (r >= 0 && c >= 0 && (r as u16) < self.rows && (c as u16) < self.cols)
            .then(|| r as u16 * self.cols + c as u16)
    }
    pub fn rc(&self, i: Cell) -> (i16, i16) {
        ((i / self.cols) as i16, (i % self.cols) as i16)
    }
    fn parse_pos(&self, p: Record<'_>) -> Result<Cell> {
        let r = i16::try_from(p.i64("Row").unwrap_or_default())?;
        let c = i16::try_from(p.i64("Col").unwrap_or_default())?;
        self.cell(r, c).context("coordinate_out_of_bounds")
    }
    pub fn pos(&self, rec: Record<'_>, field: &str) -> Result<Cell> {
        self.parse_pos(rec.table(field).context("missing_position")?)
    }
    pub fn mask(&self, i: Cell, dir: Facing, offsets: &[(i16, i16)]) -> Mask {
        let mut m = Mask::default();
        let (r, c) = self.rc(i);
        for &(dr, dc) in offsets {
            let (dr, dc) = dir.rotate(dr, dc);
            if let Some(idx) = self.cell(r + dr, c + dc) {
                m.add(idx)
            }
        }
        m
    }
    pub fn distance2(&self, a: Cell, b: Cell) -> i32 {
        let (r1, c1) = self.rc(a);
        let (r2, c2) = self.rc(b);
        i32::from(r1 - r2).pow(2) + i32::from(c1 - c2).pow(2)
    }
    pub fn load(row: Record<'_>, warnings: &mut BTreeSet<String>) -> Result<Self> {
        let data = row.table("MapData").context("missing_map")?;
        let map = data.table("Map").context("missing_grid")?;
        let rows: u16 = map.i64("RowSize").context("missing_rows")?.try_into()?;
        let cols: u16 = map.i64("ColumnSize").context("missing_cols")?.try_into()?;
        let n = rows as usize * cols as usize;
        let matrix = map.list("MatrixData").context("missing_matrix")?;
        ensure!(
            n > 0 && n <= MAX_CELLS && matrix.len() == n,
            "invalid_board_dimensions"
        );
        let tiles = data.list("Tiles").context("missing_tiles")?;
        let mut out = Self {
            rows,
            cols,
            tiles: Vec::with_capacity(n),
            edges: BTreeSet::new(),
        };
        // MatrixData row 0 is the screen top; route coordinates count from the bottom.
        // Invert once here so operators, checkpoints and all output share one origin.
        // Tile definitions are dictionary entries, not the board order.
        for i in 0..n {
            let k = usize::try_from(
                matrix
                    .i64(n - (i / cols as usize + 1) * cols as usize + i % cols as usize)
                    .context("missing_tile_reference")?,
            )?;
            let t = tiles.table(k).context("unknown_tile_reference")?;
            let key = t.str("TileKey").context("missing_tile_key")?;
            let build = t.i64("BuildableType").unwrap_or_default();
            let pass = t.i64("PassableMask").unwrap_or_default();
            ensure!(
                (0..=3).contains(&build) && (0..=3).contains(&pass),
                "invalid_tile_masks"
            );
            // AdvancedBuildableMask is [NonSerialized]; in PC assets its
            // declaration slot can actually contain the blackboard vector.
            // Never read a vector offset as a deployment restriction.
            let regular = t.i64("PlayerSideMask").unwrap_or_default() == 0;
            let special = t.has("AdvancedBuildableMask") || t.has("Blackboard") || t.has("Effects");
            if !regular
                || special
                || !matches!(
                    key,
                    "tile_wall"
                        | "tile_road"
                        | "tile_floor"
                        | "tile_start"
                        | "tile_end"
                        | "tile_forbidden"
                        | "tile_hole"
                        | "tile_flystart"
                        | "tile_flyend"
                        | "tile_empty"
                )
            {
                warnings.insert("terrain_effects_not_simulated".into());
            }
            let hole = key == "tile_hole";
            out.tiles.push(Tile {
                deploy: if regular && !hole { build as u8 } else { 0 },
                walk: pass & 1 != 0 && !hole,
                fly: pass & 2 != 0,
                goal: matches!(key, "tile_end" | "tile_flyend"),
                origin: matches!(key, "tile_start" | "tile_flystart"),
            })
        }
        for p in row.records("TilesDisallowToLocate") {
            let i = out.parse_pos(p)?;
            out.tiles[i as usize].deploy = 0;
        }
        for e in data.records("BlockEdges") {
            if e.i64("BlockMask").unwrap_or(1) & 1 == 0 {
                continue;
            }
            let from = out.pos(e, "Pos")?;
            let (r, c) = out.rc(from);
            let (dr, dc) = match e.i64("Direction").unwrap_or_default() {
                0 => (1, 0),
                1 => (0, 1),
                2 => (-1, 0),
                3 => (0, -1),
                _ => bail!("unknown_block_edge"),
            };
            if let Some(to) = out.cell(r + dr, c + dc) {
                out.edges.insert((from, to));
                out.edges.insert((to, from));
            }
        }
        Ok(out)
    }
    fn allowed(&self, a: Cell, b: Cell, air: bool) -> bool {
        let tile = &self.tiles[b as usize];
        if air {
            tile.fly
        } else {
            tile.walk && !self.edges.contains(&(a, b))
        }
    }
    pub fn path(
        &self,
        start: Cell,
        end: Cell,
        air: bool,
        diag: bool,
        budget: &Budget,
    ) -> Result<Vec<(Cell, u32)>> {
        if start == end {
            return Ok(vec![]);
        }
        let mut dist = [u32::MAX; MAX_CELLS];
        let mut pred = [HIDDEN; MAX_CELLS];
        let mut queue = BinaryHeap::new();
        queue.push(Reverse((0u32, start)));
        dist[start as usize] = 0;
        while let Some(Reverse((d, p))) = queue.pop() {
            if d != dist[p as usize] {
                continue;
            }
            if p == end {
                break;
            }
            if budget.should_stop() {
                bail!("interrupted")
            }
            let (r, c) = self.rc(p);
            for (dr, dc) in [
                (0, -1),
                (-1, 0),
                (0, 1),
                (1, 0),
                (-1, -1),
                (-1, 1),
                (1, -1),
                (1, 1),
            ] {
                let diagonal = dr != 0 && dc != 0;
                if diagonal && !diag {
                    continue;
                }
                let Some(v) = self.cell(r + dr, c + dc) else {
                    continue;
                };
                if !self.allowed(p, v, air) {
                    continue;
                }
                if diagonal && !air {
                    let x = self.cell(r + dr, c).unwrap();
                    let y = self.cell(r, c + dc).unwrap();
                    if !self.allowed(p, x, false)
                        || !self.allowed(p, y, false)
                        || !self.allowed(x, v, false)
                        || !self.allowed(y, v, false)
                    {
                        continue;
                    }
                }
                let step = if diagonal { 1414 } else { CARDINAL };
                let next = d + step;
                if next < dist[v as usize] {
                    pred[v as usize] = p;
                    dist[v as usize] = next;
                    queue.push(Reverse((next, v)));
                }
            }
        }
        ensure!(dist[end as usize] != u32::MAX, "unreachable_waypoint");
        let mut p = end;
        let mut result = Vec::new();
        while p != start {
            let q = pred[p as usize];
            let d = if self.distance2(p, q) == 2 {
                1414
            } else {
                CARDINAL
            };
            result.push((p, d));
            p = q;
        }
        result.reverse();
        Ok(result)
    }
}
