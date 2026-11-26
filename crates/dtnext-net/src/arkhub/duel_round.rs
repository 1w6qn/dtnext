use std::collections::BTreeSet;
use std::io;

use super::wire::ProtoBuilder;
use super::{fields, Fields};

pub(super) const LOADING: u64 = 1;
pub(super) const PREPARE: u64 = 2;
pub(super) const BATTLE: u64 = 3;
pub(super) const SETTLE: u64 = 5;

#[derive(Clone)]
pub(super) struct Lineup {
    available: BTreeSet<u64>,
    used: BTreeSet<u64>,
    deployed: Vec<(u64, u64, u64)>,
    limit: usize,
}

impl Lineup {
    pub(super) fn new(available: impl Iterator<Item = u64>, limit: usize) -> Self {
        Self {
            available: available.collect(),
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
