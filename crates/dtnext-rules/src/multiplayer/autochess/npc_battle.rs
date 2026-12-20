//! Developer-only contract for an independently simulated Stronghold NPC.
//!
//! Deliberately not mounted into any lobby, protocol, save or matchmaking
//! endpoint. A production adapter needs a verified local asset extractor,
//! complete native-engine parity and a private opt-in room before using it.
//! The ordinary Unity seat's client wave list is not an authoritative source.

#[cfg(feature = "stronghold-npc-lab")]
pub mod empty_board;
#[cfg(feature = "stronghold-npc-lab")]
pub mod native_geometry;
#[cfg(feature = "stronghold-npc-lab")]
pub mod first_contact;

use std::{collections::{BTreeMap, BTreeSet}, fmt};

const MAX_NATIVE_SEATS: u8 = 4;
const MAX_WAVE_INSTANCES: usize = 1024;
const MAX_TICKS: u32 = 30 * 60 * 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub activity: String,
    pub version: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundKey {
    pub local_room: String,
    pub npc_seat: u8,
    pub round: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cell { pub x: u16, pub y: u16 }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeSpawn {
    pub local_instance: u16,
    pub enemy_key: String,
    pub start_tick: u32,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedUnit {
    pub local_instance: u16,
    pub unit_key: String,
    pub direction: u8,
    pub cell: Cell,
    pub equipment: Vec<String>,
}

/// Read from local, same-release content by the server adapter. Runtime
/// packets and client report data do not implement this interface.
pub trait LocalLevelContent {
    fn resolve_round(&self, release: &Release, level: &str) -> Option<LevelContent>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelContent {
    pub release: Release,
    pub level: String,
    pub deadline: u32,
    pub deployable: BTreeSet<Cell>,
    pub path_ids: BTreeSet<String>,
    pub native_spawns: Vec<NativeSpawn>,
}

/// A fragment from a same-release local level extractor, in native expanded
/// wave order. Ticks are already normalized by the extractor; this does not
/// decode Unity route, delay or interval fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaveFragment {
    pub enemy_key: String,
    pub path: String,
    pub start_ticks: Vec<u32>,
}

impl LevelContent {
    /// Preserve the native fragment order while assigning one-based local
    /// ordinals. The battle engine can later sort by time without changing
    /// the identities consumed by cooperative settlement.
    pub fn from_wave_fragments(
        release: Release,
        level: String,
        deadline: u32,
        deployable: BTreeSet<Cell>,
        path_ids: BTreeSet<String>,
        fragments: &[WaveFragment],
    ) -> Result<Self, Failure> {
        let mut native_spawns = Vec::new();
        for fragment in fragments {
            if fragment.start_ticks.is_empty()
                || fragment.start_ticks.len() > MAX_WAVE_INSTANCES - native_spawns.len()
            {
                return Err(Failure::InvalidSpawn);
            }
            for &start_tick in &fragment.start_ticks {
                native_spawns.push(NativeSpawn {
                    local_instance: (native_spawns.len() + 1) as u16,
                    enemy_key: fragment.enemy_key.clone(),
                    start_tick,
                    path: fragment.path.clone(),
                });
            }
        }
        let content = Self { release, level, deadline, deployable, path_ids, native_spawns };
        content.validate_spawns()?;
        Ok(content)
    }

    fn validate_spawns(&self) -> Result<(), Failure> {
        if self.deadline == 0 || self.deadline > MAX_TICKS || self.native_spawns.is_empty()
            || self.native_spawns.len() > MAX_WAVE_INSTANCES
        {
            return Err(Failure::InvalidSpawn);
        }
        let mut ids = BTreeSet::new();
        if self.native_spawns.iter().any(|row| {
            row.local_instance == 0 || usize::from(row.local_instance) > self.native_spawns.len()
                || row.enemy_key.is_empty() || row.path.is_empty()
                || !ids.insert(row.local_instance) || row.start_tick >= self.deadline
                || !self.path_ids.contains(&row.path)
        }) {
            return Err(Failure::InvalidSpawn);
        }
        Ok(())
    }
}

/// An authenticated room is expected to build this from its own owned board
/// and round clock, not from packet-provided arrays. It includes no user UID,
/// login token, replay or precomputed result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NpcBoard {
    pub round: RoundKey,
    pub level: String,
    pub seed: u64,
    pub units: Vec<OwnedUnit>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BattleSpec {
    level: LevelContent,
    board: NpcBoard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    Unavailable,
    WrongContent,
    InvalidBoard,
    InvalidSpawn,
    MissingResults,
    EvaluatorResultInvalid,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{self:?}") }
}

impl std::error::Error for Failure {}

impl BattleSpec {
    pub fn seal(
        level_source: &impl LocalLevelContent, expected: &Release, mut board: NpcBoard,
    ) -> Result<Self, Failure> {
        if expected.activity.is_empty() || expected.version.is_empty() || expected.content.is_empty()
            || board.level.is_empty() || board.round.local_room.is_empty() || board.round.round == 0
            || board.round.npc_seat >= MAX_NATIVE_SEATS
        {
            return Err(Failure::WrongContent);
        }
        let mut level = level_source.resolve_round(expected, &board.level).ok_or(Failure::Unavailable)?;
        if level.release != *expected || level.level != board.level {
            return Err(Failure::WrongContent);
        }
        level.validate_spawns()?;
        let mut ids = BTreeSet::new();
        let mut cells = BTreeSet::new();
        if board.limit == 0 || board.units.len() > board.limit || board.units.iter().any(|unit| {
            unit.local_instance == 0 || unit.unit_key.is_empty() || unit.direction > 3
                || !ids.insert(unit.local_instance) || !cells.insert(unit.cell)
                || !level.deployable.contains(&unit.cell) || unit.equipment.iter().any(String::is_empty)
        }) {
            return Err(Failure::InvalidBoard);
        }
        board.units.sort_by_key(|row| row.local_instance);
        level.native_spawns.sort_by_key(|row| (row.start_tick, row.local_instance));
        Ok(Self { level, board })
    }

    pub fn level(&self) -> &LevelContent { &self.level }
    pub fn board(&self) -> &NpcBoard { &self.board }
}

/// Implemented by a version-verified, deterministic local engine. No wire
/// handler can inject an outcome. A missing evaluator is not a win or a leak.
pub trait ServerEvaluator {
    fn evaluate(&self, spec: &BattleSpec) -> Result<Vec<EnemyResolution>, Failure>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition { Defeated, Escaped }

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnemyResolution {
    pub local_instance: u16,
    pub exit_tick: u32,
    pub disposition: Disposition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedNpcOutcome {
    round: RoundKey,
    leaks: Vec<u16>,
}

impl VerifiedNpcOutcome {
    pub fn round(&self) -> &RoundKey { &self.round }
    pub fn leaks(&self) -> &[u16] { &self.leaks }
}

pub fn run(
    spec: &BattleSpec, evaluator: &impl ServerEvaluator,
) -> Result<VerifiedNpcOutcome, Failure> {
    let spawn_time: BTreeMap<_, _> = spec.level.native_spawns.iter()
        .map(|spawn| (spawn.local_instance, spawn.start_tick)).collect();
    let mut outcomes = evaluator.evaluate(spec)?;
    if spawn_time.len() != outcomes.len() { return Err(Failure::MissingResults); }
    let mut seen = BTreeSet::new();
    if outcomes.iter().any(|row| {
        !seen.insert(row.local_instance) || row.exit_tick > spec.level.deadline
            || spawn_time.get(&row.local_instance).is_none_or(|&tick| row.exit_tick < tick)
    }) {
        return Err(Failure::EvaluatorResultInvalid);
    }
    outcomes.sort_by_key(|row| (row.exit_tick, row.local_instance));
    let leaks = outcomes.into_iter().filter(|row| row.disposition == Disposition::Escaped)
        .map(|row| row.local_instance).collect();
    Ok(VerifiedNpcOutcome { round: spec.board.round.clone(), leaks })
}
