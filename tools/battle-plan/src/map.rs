use anyhow::{Context, Result, bail, ensure};
use dtnext_data::{Package, Record};
mod path;
pub(crate) mod terrain;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

type Cell = u16;
// 当前最大场地 36 × 55。位图仍由固定宽度的字组成，按格号升序枚举。
const WORDS: usize = 32;
pub const MAX_CELLS: usize = 64 * WORDS;
pub const HIDDEN: u16 = u16::MAX;
pub const CARDINAL: u32 = 1000;
pub(crate) const OBSTACLE_COST: u64 = 1_000;

#[derive(Clone, Copy, Default, Debug, PartialEq, serde::Serialize)]
pub struct Point {
    pub row: f32,
    pub col: f32,
}

impl Point {
    pub fn translated(self, d: Self) -> Self {
        Self {
            row: self.row + d.row,
            col: self.col + d.col,
        }
    }
    pub fn distance2(self, p: Self) -> f32 {
        (self.row - p.row).powi(2) + (self.col - p.col).powi(2)
    }
    pub fn towards(self, p: Self, factor: f32) -> Self {
        Self {
            row: self.row + (p.row - self.row) * factor,
            col: self.col + (p.col - self.col) * factor,
        }
    }
    pub fn cell(self, board: &Board) -> Option<Cell> {
        board.cell(
            self.row.round_ties_even() as i16,
            self.col.round_ties_even() as i16,
        )
    }
}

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
    pub(crate) fn rotate(self, r: i16, c: i16) -> (i16, i16) {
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
    pub(crate) fn remove(&mut self, i: Cell) {
        self.0[i as usize / 64] &= !(1u64 << (i % 64));
    }
    pub fn has(&self, i: Cell) -> bool {
        i < MAX_CELLS as u16 && self.0[i as usize / 64] & (1u64 << (i % 64)) != 0
    }
    pub(crate) fn intersects_disc(&self, board: &Board, p: Point, radius: f32) -> bool {
        let cells = |x: f32, bound: u16| {
            let lo = ((x - radius - 0.5).ceil() as i16).max(0);
            let hi = ((x + radius + 0.5).floor() as i16).min(bound as i16 - 1);
            lo..=hi
        };
        for r in cells(p.row, board.rows) {
            let y = ((p.row - f32::from(r)).abs() - 0.5).max(0.);
            for c in cells(p.col, board.cols) {
                if self.has(r as u16 * board.cols + c as u16) {
                    let x = ((p.col - f32::from(c)).abs() - 0.5).max(0.);
                    if x * x + y * y <= radius * radius {
                        return true;
                    }
                }
            }
        }
        false
    }
    pub fn overlap(&self, other: Self) -> u32 {
        self.0
            .iter()
            .zip(other.0)
            .map(|(a, b)| (a & b).count_ones())
            .sum()
    }
    pub fn cells(&self) -> impl Iterator<Item = Cell> {
        self.0
            .iter()
            .copied()
            .enumerate()
            .flat_map(|(word, mut bits)| {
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
    pub(crate) terrain: terrain::Terrain,
    pub deploy: u8,
    pub walk: bool,
    pub hole: bool,
    pub(crate) obstacle: bool,
    pub no_ground_block: bool,
    pub fly: bool,
    pub goal: bool,
    pub origin: bool,
    pub grass: bool,
    pub(crate) fortification: bool,
    pub(crate) stairs: bool,
    pub(crate) blowers: Vec<(u16, crate::rules::Blower)>,
    pub corrosion: bool,
}
impl Tile {
    pub(crate) fn camouflage(&self) -> bool {
        self.grass || self.terrain.reed.is_some_and(|r| r.camouflage())
    }

    pub(crate) fn wind_attack(&self, facing: Facing) -> f32 {
        self.blowers
            .iter()
            .fold(0., |sum, (_, w)| sum + w.attack[w.relative(facing)])
    }
}

impl crate::rules::Blower {
    pub(crate) fn relative(&self, dir: Facing) -> usize {
        if self.dir == dir {
            0
        } else if self.dir.rotate(0, 1) == dir.rotate(0, -1) {
            2
        } else {
            1
        }
    }
}

#[derive(Clone, Debug)]
pub struct Board {
    pub rows: u16,
    pub cols: u16,
    pub tiles: Vec<Tile>,
    pub(crate) has_infection: bool,
    pub(crate) has_wind: bool,
    pub(crate) highland: Option<crate::rules::Highland>,
    edges: BTreeSet<(Cell, Cell)>,
}

impl Board {
    pub(crate) fn layer_damage(&self, from: Cell, to: Cell) -> f32 {
        let Some(rule) = self.highland else { return 1. };
        if from == HIDDEN || to == HIDDEN {
            return 1.;
        }
        let source = &self.tiles[usize::from(from)];
        let target = &self.tiles[usize::from(to)];
        if source.fortification == target.fortification
            || source.stairs
            || target.stairs
            || source.no_ground_block
            || target.no_ground_block
        {
            return 1.;
        }
        if source.fortification {
            rule.up
        } else {
            rule.down
        }
    }
    pub fn cell(&self, r: i16, c: i16) -> Option<Cell> {
        (r >= 0 && c >= 0 && (r as u16) < self.rows && (c as u16) < self.cols)
            .then(|| r as u16 * self.cols + c as u16)
    }
    pub fn rc(&self, i: Cell) -> (i16, i16) {
        ((i / self.cols) as i16, (i % self.cols) as i16)
    }
    pub fn center(&self, cell: Cell) -> Point {
        let (row, col) = self.rc(cell);
        Point {
            row: f32::from(row),
            col: f32::from(col),
        }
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
    pub fn load(
        pkg: &Package,
        row: Record<'_>,
        buf: &[u8],
        warnings: &mut BTreeSet<String>,
    ) -> Result<Self> {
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
            has_infection: false,
            has_wind: false,
            highland: None,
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
            if !regular {
                warnings.insert(format!("terrain:{key}:player_side_mask"));
            }
            let terrain = terrain::load(key, t, pkg, buf, warnings)?;
            out.has_infection |= terrain
                .as_ref()
                .is_some_and(|effect| effect.infection.is_some());
            match key {
                _ if terrain.is_some() => {}
                // 通道只作标识，传送时机和目的地由路径的消失、出现指令控制。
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
                | "tile_telin"
                | "tile_telout"
                | "tile_grass"
                | "tile_smog"
                | "tile_rcm_crate"
                | "tile_passable_wall"
                | "tile_passable_wall_forbidden"
                | "tile_stairs" => {}
                "tile_fence" | "tile_fence_bound" if pass & 1 == 0 => {}
                _ => {
                    warnings.insert(format!("terrain:{key}:effect_not_simulated"));
                }
            }
            let hole = key == "tile_hole";
            out.tiles.push(Tile {
                terrain: terrain.unwrap_or_default(),
                deploy: if regular && !hole { build as u8 } else { 0 },
                walk: pass & 1 != 0 || hole,
                hole,
                obstacle: false,
                no_ground_block: t.i64("HeightType").unwrap_or_default() == 1
                    || key == "tile_fence_bound",
                fly: pass & 2 != 0,
                goal: matches!(key, "tile_end" | "tile_flyend"),
                origin: matches!(key, "tile_start" | "tile_flystart"),
                grass: matches!(key, "tile_grass" | "tile_smog"),
                fortification: matches!(key, "tile_passable_wall" | "tile_passable_wall_forbidden"),
                stairs: key == "tile_stairs",
                blowers: Vec::new(),
                corrosion: terrain.is_some_and(|v| v.corrosion),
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
}
