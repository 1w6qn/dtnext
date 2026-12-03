use clap::ValueEnum;
use serde::{Deserialize, Serialize};

#[derive(
    Clone, Copy, Default, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
pub struct Cell {
    pub row: i32,
    pub col: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
pub enum Placement {
    Melee,
    Ranged,
    All,
}

impl Placement {
    pub fn accepts(self, operator: Self) -> bool {
        self == operator || self == Self::All || operator == Self::All
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Right,
    Up,
    Left,
    Down,
}

impl Direction {
    pub const ALL: [Self; 4] = [Self::Right, Self::Up, Self::Left, Self::Down];

    pub fn offset(self, delta: Cell) -> Cell {
        let Cell { row, col } = delta;
        let (row, col) = match self {
            Self::Right => (row, col),
            Self::Up => (col, -row),
            Self::Left => (-row, -col),
            Self::Down => (-col, row),
        };
        Cell { row, col }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Right => "右",
            Self::Up => "上",
            Self::Left => "左",
            Self::Down => "下",
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Debug, ValueEnum, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Goal {
    Perfect,
    Clear,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Deploy {
    pub operator: usize,
    pub cell: Cell,
    pub direction: Direction,
}

#[derive(Clone, Copy, Debug)]
pub enum Action {
    Deploy { at: f64, choice: Deploy },
    Skill { at: f64, operator: usize },
}
