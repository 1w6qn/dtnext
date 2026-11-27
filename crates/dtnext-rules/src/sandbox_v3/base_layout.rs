use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context as _, Result};
use serde_json::Value;

use super::{list, number};

type Cell = [i64; 2];

// Save coordinates are [row, column] relative to the base origin, with north
// and east positive. The web blueprint uses top-to-bottom rows instead.
const DIRECTIONS: [Cell; 4] = [[1, 0], [0, 1], [-1, 0], [0, -1]];
const BRIDGE: &str = "sandbox_2_building_base_settlement_16";
const HUB: &str = "sandbox_2_building_base_settlement_17";

// The entire set of cleared cells in the completed save. The official
// blueprint confirms 11, 11, 10 and 11 obstructions in the four districts.
const DEBRIS: [Cell; 43] = [
    [-8, -9],
    [-8, -5],
    [-8, -2],
    [-8, 2],
    [-8, 5],
    [-8, 8],
    [-5, -9],
    [-5, -6],
    [-5, -3],
    [-5, 4],
    [-5, 7],
    [-5, 11],
    [-5, 14],
    [-2, -14],
    [-2, -11],
    [-2, -8],
    [-2, -5],
    [-2, 5],
    [-2, 8],
    [-2, 11],
    [-2, 14],
    [2, -14],
    [2, -11],
    [2, -8],
    [2, -5],
    [2, 7],
    [2, 11],
    [2, 14],
    [5, -14],
    [5, -11],
    [5, -8],
    [5, -2],
    [5, 1],
    [5, 5],
    [5, 9],
    [5, 13],
    [7, -5],
    [8, -8],
    [8, -2],
    [8, 1],
    [8, 4],
    [8, 7],
    [8, 10],
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Road,
    Canal,
    Railway,
    Agriculture,
    House,
    Industry,
    Decoration,
}

impl Kind {
    fn read(value: &Value) -> Option<Self> {
        Some(match (value.as_i64(), value.as_str()) {
            (Some(1), _) | (_, Some("ROAD")) => Self::Road,
            (Some(2), _) | (_, Some("CANAL")) => Self::Canal,
            (Some(3), _) | (_, Some("RAILWAY")) => Self::Railway,
            (Some(4), _) | (_, Some("PRODUCTION")) => Self::Agriculture,
            (Some(5), _) | (_, Some("HOUSE")) => Self::House,
            (Some(6), _) | (_, Some("POWER")) => Self::Industry,
            (Some(7), _) | (_, Some("BEAUTY")) => Self::Decoration,
            _ => return None,
        })
    }
}

fn trap<'a>(data: &'a Value, id: &str) -> Option<&'a Value> {
    let config = data["itemExtraData"][id]["trapCfgId"].as_str()?;
    data["baseTrapData"].get(config)
}

fn trap_id<'a>(data: &'a Value, id: &str) -> Option<&'a str> {
    trap(data, id)?["trapId"].as_str()
}

pub(super) fn is_derived(data: &Value, id: &str) -> bool {
    matches!(
        trap_id(data, id),
        Some("trap_593_xb2obdg" | "trap_596_xb2obds")
    )
}

pub(super) fn footprint(data: &Value, id: &str, pos: Cell, dir: i64) -> impl Iterator<Item = Cell> {
    let extended = trap_id(data, id) == Some("trap_638_xb2oafkp");
    let half = i64::from(extended);
    (-half..=half).map(move |offset| {
        if dir.rem_euclid(2) == 0 {
            [pos[0].saturating_add(offset), pos[1]]
        } else {
            [pos[0], pos[1].saturating_add(offset)]
        }
    })
}

fn parse_cell(value: &Value) -> Option<Cell> {
    let values = value.as_array()?;
    let [row, col] = values.as_slice() else {
        return None;
    };
    Some([row.as_i64()?, col.as_i64()?])
}

fn neighbor([row, col]: Cell, dir: usize) -> Cell {
    let [dr, dc] = DIRECTIONS[dir];
    [row.saturating_add(dr), col.saturating_add(dc)]
}

struct Grid {
    section: i64,
    cleared: BTreeSet<Cell>,
}

impl Grid {
    fn new(data: &Value, base: &Value) -> Self {
        let level = number(&base["level"]);
        let section = list(&data["basementUpdateDatas"])
            .iter()
            .find(|row| number(&row["baseLevel"]) == level)
            .and_then(|row| row["levelId"].as_str())
            .and_then(|id| id.strip_prefix("level_sandbox2_"))
            .and_then(|id| id.parse().ok())
            .unwrap_or_default();
        let cleared = list(&base["debris"])
            .iter()
            .filter_map(parse_cell)
            .collect();
        Self { section, cleared }
    }

    fn open(&self, [row, col]: Cell) -> bool {
        if !(-9..=9).contains(&row) || !(-15..=15).contains(&col) {
            return false;
        }
        let locked = match self.section {
            1 => col < 0 || row < 0,
            2 => col < 0,
            3 => col < 0 && row > 0,
            4 | 5 => false,
            _ => return false,
        };
        if locked {
            return false;
        }
        // The first four blueprint maps have separate silhouettes. The
        // fourth already unlocks every district and has its own open mask.
        if self.section == 4 {
            return true;
        }
        ![
            ([7, -15], [9, -10]),
            ([-9, -15], [-5, -11]),
            ([-9, 10], [-7, 15]),
            ([7, 13], [9, 15]),
            ([1, -3], [3, -1]),
            ([-3, -3], [-1, -1]),
            ([1, 1], [3, 3]),
            ([-3, 1], [-1, 3]),
            ([-1, -1], [1, 1]),
        ]
        .iter()
        .any(|([r0, c0], [r1, c1])| (*r0..=*r1).contains(&row) && (*c0..=*c1).contains(&col))
    }

    fn uncleared(&self, cell: Cell) -> bool {
        DEBRIS.contains(&cell) && !self.cleared.contains(&cell)
    }
}

#[derive(Clone, Copy)]
struct Building<'a> {
    id: &'a str,
    pos: Cell,
    dir: i64,
    kind: Option<Kind>,
}

struct Board<'a> {
    buildings: Vec<Building<'a>>,
    occupied: BTreeMap<Cell, usize>,
}

impl<'a> Board<'a> {
    fn read(data: &'a Value, base: &'a Value) -> Self {
        let mut board = Self {
            buildings: Vec::new(),
            occupied: BTreeMap::new(),
        };
        for (id, positions) in base["building"].as_object().into_iter().flatten() {
            if is_derived(data, id) {
                continue;
            }
            let kind = trap(data, id).and_then(|row| Kind::read(&row["buildType"]));
            for entry in list(positions) {
                if let Some(pos) = parse_cell(&entry["pos"]) {
                    // Retain imported buildings in score calculations even if
                    // their old placements would fail today's validation.
                    board.add(
                        data,
                        Building {
                            id,
                            pos,
                            dir: number(&entry["dir"]),
                            kind,
                        },
                    );
                }
            }
        }
        board
    }

    fn add(&mut self, data: &Value, building: Building<'a>) {
        let index = self.buildings.len();
        for cell in footprint(data, building.id, building.pos, building.dir) {
            self.occupied.entry(cell).or_insert(index);
        }
        self.buildings.push(building);
    }

    fn at(&self, cell: Cell) -> Option<(usize, Building<'a>)> {
        let &index = self.occupied.get(&cell)?;
        Some((index, self.buildings[index]))
    }
}

#[derive(Clone, Copy)]
struct Derived {
    id: &'static str,
    dir: i64,
}

fn corridors(data: &Value, grid: &Grid, board: &Board<'_>) -> BTreeMap<Cell, Derived> {
    let mut axes = BTreeMap::<Cell, u8>::new();
    let supports_passages = |building: Building<'_>| {
        trap(data, building.id).is_some_and(|row| number(&row["derivedItemNMaxCnt"][BRIDGE]) > 0)
    };
    for &building in board
        .buildings
        .iter()
        .filter(|building| supports_passages(**building))
    {
        let [row, col] = building.pos;
        for (direction, dx, dy) in [(1, 0, 1), (0, 1, 0)] {
            let mut gap = Vec::new();
            for span in 1..=3 {
                let pos = [row.saturating_add(span * dx), col.saturating_add(span * dy)];
                if !grid.open(pos) || grid.uncleared(pos) {
                    break;
                }
                if let Some((_, other)) = board.at(pos) {
                    if supports_passages(other) {
                        for p in gap {
                            *axes.entry(p).or_default() |= 1 << direction;
                        }
                    }
                    break;
                }
                gap.push(pos);
            }
        }
    }
    axes.into_iter()
        .map(|(pos, axis)| {
            let (id, dir) = match axis {
                1 => (BRIDGE, 0),
                2 => (BRIDGE, 3),
                _ => (HUB, 3),
            };
            (pos, Derived { id, dir })
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Rail {
    Origin,
    Destination,
    Straight,
    Corner,
    Transfer,
}

impl Rail {
    fn read(data: &Value, item: &str) -> Option<Self> {
        Some(match trap_id(data, item)? {
            "trap_615_xb2osta" => Self::Origin,
            "trap_617_xb2otml" => Self::Destination,
            "trap_633_xb2otrk" => Self::Straight,
            "trap_634_xb2ocrv" => Self::Corner,
            "trap_616_xb2osit" => Self::Transfer,
            _ => return None,
        })
    }

    fn exits(self, dir: i64) -> u8 {
        let dir = dir.rem_euclid(4) as usize;
        let mask = |other| (1_u8 << dir) | (1_u8 << ((dir + other) % DIRECTIONS.len()));
        match self {
            Self::Origin | Self::Destination => 0b1111,
            Self::Straight | Self::Transfer => mask(2),
            Self::Corner => mask(1),
        }
    }

    fn station(self) -> bool {
        matches!(self, Self::Origin | Self::Destination | Self::Transfer)
    }
}

fn active_rail(data: &Value, board: &Board<'_>) -> BTreeSet<Cell> {
    let tracks: BTreeMap<_, _> = board
        .buildings
        .iter()
        .filter_map(|building| {
            let rail = Rail::read(data, building.id)?;
            Some((building.pos, (rail, rail.exits(building.dir))))
        })
        .collect();
    let mut active = BTreeSet::new();
    for (&origin, &(rail, _)) in &tracks {
        if rail != Rail::Origin {
            continue;
        }
        for start in 0..DIRECTIONS.len() {
            let mut pos = origin;
            let mut direction = start;
            let mut route = BTreeSet::new();
            loop {
                pos = neighbor(pos, direction);
                let Some(&(rail, exits)) = tracks.get(&pos) else {
                    break;
                };
                let incoming = (direction + 2) % DIRECTIONS.len();
                if rail == Rail::Origin || exits & (1 << incoming) == 0 || !route.insert(pos) {
                    break;
                }
                if rail == Rail::Destination {
                    active.extend(route);
                    break;
                }
                direction = (exits & !(1 << incoming)).trailing_zeros() as usize;
            }
        }
    }
    active
}

pub(super) struct Layout {
    derived_score: i64,
    placement_score: i64,
}

impl Layout {
    pub(super) fn placement_score(&self) -> i64 {
        self.placement_score
    }

    pub(super) fn derived_score(&self) -> i64 {
        self.derived_score
    }
}

pub(super) fn calculate(data: &Value, base: &Value) -> Layout {
    let grid = Grid::new(data, base);
    let mut board = Board::read(data, base);
    let derived = corridors(data, &grid, &board);
    let mut derived_score = 0;
    for (&pos, &Derived { id, dir }) in &derived {
        let cfg = trap(data, id);
        let kind = cfg.and_then(|row| Kind::read(&row["buildType"]));
        derived_score += cfg.map_or(0, |row| number(&row["buildScore"]));
        board.add(data, Building { id, pos, dir, kind });
    }
    Layout {
        placement_score: placement_score(data, &board),
        derived_score,
    }
}

fn road_crossings(data: &Value, board: &Board<'_>) -> BTreeSet<Cell> {
    let is_road = |cell| {
        board
            .at(cell)
            .is_some_and(|(_, item)| item.kind == Some(Kind::Road))
    };
    board
        .buildings
        .iter()
        .filter_map(|building| {
            let cfg = trap(data, building.id)?;
            let can_cross = list(&cfg["derivedBuildType"])
                .iter()
                .any(|value| Kind::read(value) == Some(Kind::Road));
            let pos = building.pos;
            (can_cross
                && (0..2).any(|dir| is_road(neighbor(pos, dir)) && is_road(neighbor(pos, dir + 2))))
            .then_some(pos)
        })
        .collect()
}

fn placement_score(data: &Value, board: &Board<'_>) -> i64 {
    let crossings = road_crossings(data, board);
    let railway = active_rail(data, board);
    let mut score = 0;
    for rule in list(&data["buildRuleData"]) {
        let Some(kind) = Kind::read(&rule["buildType1"]) else {
            continue;
        };
        let neighbors: Vec<_> = list(&rule["buildType2"])
            .iter()
            .filter_map(Kind::read)
            .collect();
        let amount = number(&rule["extraBuildScore"]);
        if kind == Kind::Railway {
            score += amount * railway.len() as i64;
            continue;
        }
        for (index, building) in board.buildings.iter().enumerate() {
            if building.kind != Some(kind)
                && !(kind == Kind::Road && crossings.contains(&building.pos))
            {
                continue;
            }
            let matches = |cell| {
                board.at(cell).is_some_and(|(neighbor, other)| {
                    neighbor != index
                        && (other.kind.is_some_and(|kind| neighbors.contains(&kind))
                            || crossings.contains(&cell) && neighbors.contains(&Kind::Road))
                })
            };
            if footprint(data, building.id, building.pos, building.dir)
                .any(|cell| (0..DIRECTIONS.len()).any(|dir| matches(neighbor(cell, dir))))
            {
                score += amount;
            }
        }
    }
    score
}

pub(super) fn validate_placement(
    data: &Value,
    base: &Value,
    item: &str,
    pos: Cell,
    dir: i64,
) -> Result<()> {
    trap(data, item).context("未知的基地建筑")?;
    ensure!(!is_derived(data, item), "基地通道由相邻设施自动生成");
    ensure!((0..4).contains(&dir), "建筑朝向无效");
    let grid = Grid::new(data, base);
    let board = Board::read(data, base);
    let passages = corridors(data, &grid, &board);
    for cell in footprint(data, item, pos, dir) {
        ensure!(grid.open(cell), "建筑占用尚未开放或不可部署的地块");
        ensure!(!grid.uncleared(cell), "请先清理该地块");
        ensure!(
            board.at(cell).is_none() && !passages.contains_key(&cell),
            "该地块已有建筑"
        );
    }
    if Rail::read(data, item).is_some_and(Rail::station) {
        for building in &board.buildings {
            if Rail::read(data, building.id).is_some_and(Rail::station) {
                let dr = pos[0].abs_diff(building.pos[0]);
                let dc = pos[1].abs_diff(building.pos[1]);
                ensure!(dr > 2 || dc > 2 || dr + dc > 3, "补给车站台间距过近");
            }
        }
    }
    Ok(())
}

pub(super) fn validate_clean(data: &Value, base: &Value, pos: Cell) -> Result<()> {
    let grid = Grid::new(data, base);
    ensure!(
        grid.open(pos) && grid.uncleared(pos),
        "该位置没有可清理的地块"
    );
    ensure!(Board::read(data, base).at(pos).is_none(), "该地块已有建筑");
    Ok(())
}
