use std::collections::BTreeSet;
use std::io;
use std::time::{Duration, Instant};

use super::wire::ProtoBuilder;
use super::{fields, Context, Fields};

pub(super) const LOADING: u64 = 1;
pub(super) const PREPARE: u64 = 2;
pub(super) const BATTLE: u64 = 3;
pub(super) const SETTLE: u64 = 5;

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DuelConfig {
    pub stage_id: String,
    #[serde(rename = "modeType")]
    pub mode: u64,
    pub max_rounds: u64,
    pub loading_ms: u64,
    pub prepare_ms: u64,
    pub battle_ms: u64,
    pub character_limit: usize,
}

#[derive(Clone)]
pub(super) struct DuelStage {
    pub kind: u64,
    pub round: u64,
    pub deadline: Instant,
    end_time: u64,
    seed: u64,
}

impl DuelStage {
    pub(super) fn loading(context: &Context, seed: u64, duration: u64) -> Self {
        Self::new(context, LOADING, 1, seed, duration)
    }

    fn new(context: &Context, kind: u64, round: u64, seed: u64, duration: u64) -> Self {
        Self {
            kind,
            round,
            seed,
            deadline: Instant::now() + Duration::from_millis(duration),
            end_time: context.now_millis().saturating_add(duration),
        }
    }

    pub(super) fn change(&mut self, context: &Context, kind: u64, duration: u64) {
        *self = Self::new(context, kind, self.round, self.seed, duration);
    }

    pub(super) fn body(&self) -> ProtoBuilder {
        let mut body = ProtoBuilder::new();
        body.varint(1, self.kind)
            .varint(2, self.round)
            .varint(3, self.end_time)
            .varint(4, self.seed);
        body
    }
}

#[derive(Clone)]
pub(super) struct Lineup {
    available: BTreeSet<u64>,
    used: BTreeSet<u64>,
    deployed: Vec<(u64, u64, u64)>,
    limit: usize,
}

impl Lineup {
    pub(super) fn from_player(player: &serde_json::Value, limit: usize) -> Self {
        let available = player["creatures"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|creature| creature["uniqueId"].as_u64())
            .collect();
        Self {
            available,
            used: BTreeSet::new(),
            deployed: Vec::new(),
            limit,
        }
    }

    pub(super) fn prepare(&mut self, request: &Fields<'_>) -> io::Result<bool> {
        let mut deployed = Vec::new();
        for bytes in request.messages(3) {
            let slot = fields(bytes)?;
            let id = slot.num(1).unwrap_or_default();
            let row = slot.num(2).unwrap_or_default();
            let column = slot.num(3).unwrap_or_default();
            if deployed.len() >= self.limit
                || !self.available.contains(&id)
                || self.used.contains(&id)
                || row > i32::MAX as u64
                || column > i32::MAX as u64
                || deployed
                    .iter()
                    .any(|&(other, r, c)| id == other || (row, column) == (r, c))
            {
                return Ok(false);
            }
            deployed.push((id, row, column));
        }
        self.deployed = deployed;
        Ok(true)
    }

    pub(super) fn battle_entry(&self, uid: &str) -> ProtoBuilder {
        let mut lineup = ProtoBuilder::new();
        for &(id, row, column) in &self.deployed {
            let mut slot = ProtoBuilder::new();
            slot.varint(1, id).varint(2, row).varint(3, column);
            lineup.bytes(1, slot.as_slice());
        }
        lineup.packed_varints(2, self.used.iter().copied());
        let mut entry = ProtoBuilder::new();
        entry.string(1, uid).bytes(2, lineup.as_slice());
        entry
    }

    fn snapshot(&self, uid: &str) -> ProtoBuilder {
        let mut snapshot = ProtoBuilder::new();
        snapshot.string(1, uid);
        snapshot.packed_varints(2, self.deployed.iter().map(|&(id, _, _)| id));
        snapshot
    }

    pub(super) fn next_round(&mut self) {
        self.used
            .extend(self.deployed.drain(..).map(|(id, _, _)| id));
    }
}

#[derive(Clone)]
pub(super) struct RoundResult {
    pub(super) winner: Option<String>,
    snapshots: Vec<ProtoBuilder>,
}

impl RoundResult {
    pub(super) fn new<'a>(
        winner: Option<String>,
        lineups: impl Iterator<Item = (&'a str, &'a Lineup)>,
    ) -> Self {
        Self {
            winner,
            snapshots: lineups.map(|(uid, lineup)| lineup.snapshot(uid)).collect(),
        }
    }

    pub(super) fn packet_body(&self) -> ProtoBuilder {
        let mut body = ProtoBuilder::new();
        if let Some(winner) = &self.winner {
            body.string(1, winner);
        }
        for snapshot in &self.snapshots {
            body.bytes(2, snapshot.as_slice());
        }
        body
    }
}
