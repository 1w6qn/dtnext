use dtnext_rules::arkhub::DuelLineup;
use serde_json::Value;
use std::io;
use std::time::{Duration, Instant};

use super::messages::{DUEL_STAGE_CHANGE_NOTIFY, START_DUEL_RESP};
use super::play::{reward_items, rows};
use super::wire::ProtoBuilder;
use super::{code_body, fields, packet, sequenced, Context, Fields, Packet, Session, OK};

pub(super) const DUEL_UNAVAILABLE: u64 = 204;
pub(super) const DUEL_FINISHED: u64 = 205;
pub(super) const DUEL_BATTLE: u64 = 0x800;
pub(super) const LOADING: u64 = 1;
pub(super) const PREPARE: u64 = 2;
pub(super) const BATTLE: u64 = 3;
pub(super) const SETTLE: u64 = 5;

pub(super) fn start_response(sequence: &[u8], code: u64) -> Packet {
    sequenced(START_DUEL_RESP, sequence, code_body(code))
}

pub(super) fn started(session: &mut Session, sequence: &[u8]) -> Vec<Packet> {
    session.state_mask |= DUEL_BATTLE;
    vec![start_response(sequence, OK), session.mask_packet()]
}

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

    pub(super) fn stage_packet<'a>(
        &self,
        lineups: impl IntoIterator<Item = (&'a str, &'a Lineup)>,
    ) -> Packet {
        let mut body = self.body();
        if self.kind == BATTLE {
            for (uid, lineup) in lineups {
                body.bytes(5, lineup.battle_entry(uid).as_slice());
            }
        }
        packet(DUEL_STAGE_CHANGE_NOTIFY, body)
    }

    pub(super) fn settlement_packet(
        &self,
        outcome: u64,
        winner: Option<&str>,
        reward: &Value,
        rounds: &[RoundResult],
    ) -> Packet {
        let mut result = code_body(outcome);
        if let Some(winner) = winner {
            result.string(2, winner);
        }
        reward_items(&mut result, 3, reward);
        for round in rounds {
            result.bytes(4, round.packet_body().as_slice());
        }
        let mut body = self.body();
        body.bytes(6, result.as_slice());
        packet(DUEL_STAGE_CHANGE_NOTIFY, body)
    }
}

#[derive(Clone)]
pub(super) struct Lineup(DuelLineup);

impl Lineup {
    pub(super) fn from_player(player: &Value, limit: usize) -> Self {
        let available = rows(player, "creatures")
            .filter_map(|creature| creature["uniqueId"].as_u64());
        Self(DuelLineup::new(available, limit))
    }

    pub(super) fn prepare(&mut self, request: &Fields<'_>) -> io::Result<bool> {
        self.0.prepare(request.messages(3).map(|bytes| {
            let slot = fields(bytes)?;
            Ok((slot.num(1).unwrap_or_default(), slot.num(2).unwrap_or_default(), slot.num(3).unwrap_or_default()))
        }))
    }

    fn battle_entry(&self, uid: &str) -> ProtoBuilder {
        let mut lineup = ProtoBuilder::new();
        for &(id, row, column) in self.0.deployed() {
            let mut slot = ProtoBuilder::new();
            slot.varint(1, id).varint(2, row).varint(3, column);
            lineup.bytes(1, slot.as_slice());
        }
        lineup.packed_varints(2, self.0.used());
        let mut entry = ProtoBuilder::new();
        entry.string(1, uid).bytes(2, lineup.as_slice());
        entry
    }

    fn snapshot(&self, uid: &str) -> ProtoBuilder {
        let mut snapshot = ProtoBuilder::new();
        snapshot.string(1, uid);
        snapshot.packed_varints(2, self.0.deployed().iter().map(|&(id, _, _)| id));
        snapshot
    }

    pub(super) fn next_round(&mut self) {
        self.0.next_round();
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

    fn packet_body(&self) -> ProtoBuilder {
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
