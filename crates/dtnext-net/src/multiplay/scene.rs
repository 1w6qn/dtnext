//! Socket/lockstep projection. Rejoin and settlement authority is in dtnext-match.

use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

use dtnext_match::{battle::Finish, Battle, SCENE_TIME};
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::{
    room::Seat,
    wire::{self, Frame, Message, Settlement},
};

const STEP_MS: u32 = 100;
const MAX_HISTORY: usize = 1024 * 1024;
const HISTORY_BATCH: usize = 96 * 1024;
const MAX_PENDING_ACTIONS: usize = 256;

#[derive(Default, Deserialize, Serialize)]
struct SceneMember {
    #[serde(skip)]
    seat: Option<Seat>,
    actions: Vec<Vec<u8>>,
}

impl SceneMember {
    fn send(&self, frame: Frame) -> io::Result<()> {
        self.seat.as_ref().map_or(Ok(()), |seat| seat.send(frame))
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct Scene {
    pub id: String,
    players: BTreeMap<String, SceneMember>,
    #[serde(skip, default = "Instant::now")]
    next_step: Instant,
    #[serde(with = "history_codec")]
    history: Vec<Frame>,
    history_bytes: usize,
    checks: BTreeMap<i32, (String, u32, i32)>,
    #[serde(with = "dtnext_match::time_codec::pause")]
    pause_request: Option<(String, Instant)>,
    paused: bool,
}

impl Scene {
    pub fn validate_checkpoint(&self, battle: &Battle) -> anyhow::Result<()> {
        anyhow::ensure!(self.id == battle.id(), "invalid Multiplay scene identity");
        anyhow::ensure!(
            self.players.keys().eq(battle.members().keys()),
            "invalid Multiplay scene participants"
        );
        anyhow::ensure!(
            self.history
                .iter()
                .map(|frame| frame.body.len())
                .sum::<usize>()
                == self.history_bytes
                && self.history_bytes <= MAX_HISTORY,
            "invalid Multiplay frame history"
        );
        anyhow::ensure!(
            self.players
                .values()
                .all(|player| player.actions.len() <= MAX_PENDING_ACTIONS)
                && self.checks.len() <= 1024,
            "invalid Multiplay lockstep queue"
        );
        Ok(())
    }
    pub fn new(battle: &Battle) -> Self {
        Self {
            id: battle.id().to_owned(),
            players: battle
                .members()
                .keys()
                .map(|uid| (uid.clone(), SceneMember::default()))
                .collect(),
            next_step: Instant::now(),
            history: Vec::new(),
            history_bytes: 0,
            checks: BTreeMap::new(),
            pause_request: None,
            paused: false,
        }
    }

    pub fn connect(
        &mut self,
        battle: &mut Battle,
        uid: &str,
        token: &str,
        seat: Seat,
    ) -> io::Result<()> {
        if battle.token_for(uid) != Some(token) {
            return Err(wire::invalid());
        }
        let users: Vec<_> = battle
            .members()
            .iter()
            .map(|(uid, member)| wire::SceneUser {
                uid,
                squad: member.squad(),
                position: member.position(),
            })
            .collect();
        seat.send(wire::scene_join(&wire::SceneStatus {
            code: 0,
            create_ts: wire_time(battle.created_at()),
            force_end_ts: wire_time(
                battle
                    .created_at()
                    .saturating_add(SCENE_TIME.as_secs() as i64),
            ),
            new_token: token,
            stage_id: battle.stage(),
            stage_seed: battle.seed(),
            users: &users,
        })?)?;
        if self.paused {
            seat.send(wire::pause(uid, 100)?)?
        } else if let Some((requested_by, _)) = &self.pause_request {
            seat.send(wire::pause(requested_by, 1)?)?
        }
        battle
            .attach(uid, token, seat.id)
            .map_err(|_| wire::invalid())?;
        self.players.get_mut(uid).ok_or_else(wire::invalid)?.seat = Some(seat);
        self.broadcast(wire::player_status(uid, 0)?);
        self.send_end(battle, uid);
        Ok(())
    }

    pub fn disconnect(&mut self, battle: &mut Battle, uid: &str, id: u64) {
        if battle.disconnect(uid, id) {
            if let Some(player) = self.players.get_mut(uid) {
                player.seat = None
            }
            if let Ok(frame) = wire::player_status(uid, 2) {
                self.broadcast(frame)
            }
        }
    }

    fn broadcast(&self, frame: Frame) {
        for player in self.players.values() {
            let _ = player.send(frame.clone());
        }
    }

    fn history(&self, uid: &str, index: u32) -> io::Result<()> {
        let player = &self.players[uid];
        let frames = self.history.get(index as usize..).unwrap_or(&[]);
        let mut bytes = 2;
        let mut start = 0;
        for (index, frame) in frames.iter().enumerate() {
            if bytes + frame.body.len() > HISTORY_BATCH && index > start {
                player.send(wire::history(&frames[start..index])?)?;
                start = index;
                bytes = 2;
            }
            bytes += frame.body.len();
        }
        player.send(wire::history(&frames[start..])?)
    }

    fn pause(&mut self, uid: &str, operation: i8) -> io::Result<()> {
        let requested_by = self.pause_request.as_ref().map(|(uid, _)| uid.as_str());
        let broadcast = match operation {
            1 if !self.paused && self.pause_request.is_none() => {
                self.pause_request = Some((uid.to_owned(), Instant::now()));
                1
            }
            1 if requested_by.is_some_and(|request| request != uid) => {
                self.pause_request = None;
                self.paused = true;
                100
            }
            2 if self.paused => {
                self.pause_request = None;
                self.paused = false;
                self.next_step = Instant::now();
                101
            }
            3 if requested_by == Some(uid) => {
                self.pause_request = None;
                3
            }
            4 if requested_by.is_some_and(|request| request != uid) => {
                self.pause_request = None;
                4
            }
            _ => return Ok(()),
        };
        self.broadcast(wire::pause(uid, broadcast)?);
        Ok(())
    }

    pub fn message(
        &mut self,
        battle: &mut Battle,
        uid: &str,
        id: u64,
        message: Message,
        now: i64,
    ) -> io::Result<()> {
        if !battle.authorized(uid, id) {
            return Err(wire::invalid());
        }
        if battle.ended() {
            if matches!(message, Message::Settle(_) | Message::SceneEnd) {
                self.send_end(battle, uid)
            }
            return Ok(());
        }
        match message {
            Message::SceneReady => {
                if battle.ready(uid, id, now).map_err(|_| wire::invalid())? {
                    self.next_step = Instant::now()
                }
                self.players[uid].send(wire::empty(104))?;
            }
            Message::SceneEnd | Message::Settle(Settlement { result: 2, .. }) => {
                battle.withdraw(uid, id, now).map_err(|_| wire::invalid())?;
                self.pause_request = None;
                self.paused = false;
                self.broadcast(wire::player_status(uid, 1)?);
            }
            Message::History(index) => self.history(uid, index)?,
            Message::Action(actions) if battle.started() && !self.paused && !battle.settling() => {
                let player = self.players.get_mut(uid).ok_or_else(wire::invalid)?;
                if player.actions.len() + actions.len() > MAX_PENDING_ACTIONS {
                    return Err(wire::invalid());
                }
                let position = battle.members()[uid].position();
                player.actions.extend(
                    actions
                        .into_iter()
                        .filter_map(|action| wire::bound_action(action, position)),
                );
                player.send(wire::empty(202))?;
            }
            Message::Check {
                sequence,
                checksum,
                hp,
            } if sequence >= 0 && (sequence as usize) < self.history.len() => {
                if let Some((other, old_checksum, old_hp)) = self.checks.get(&sequence) {
                    if other != uid {
                        let agreed = *old_checksum == checksum && *old_hp == hp;
                        self.checks.remove(&sequence);
                        if !agreed {
                            self.broadcast(wire::check(sequence));
                            battle.finish(5, now)
                        }
                    }
                } else if self.checks.len() < 1024 {
                    self.checks.insert(sequence, (uid.to_owned(), checksum, hp));
                }
            }
            Message::Settle(report) if battle.started() => battle
                .report(uid, id, report, now)
                .map_err(|_| wire::invalid())?,
            Message::Pause(operation) if battle.started() && !battle.settling() => {
                self.pause(uid, operation)?
            }
            Message::Mark {
                operation,
                row,
                col,
            } if battle.started()
                && !battle.settling()
                && (0..=2).contains(&operation)
                && (0..=127).contains(&row)
                && (0..=127).contains(&col) =>
            {
                self.broadcast(wire::mark(uid, operation, row, col)?);
            }
            Message::PlayerStatus => {
                for (target, other) in battle.members() {
                    let status = if other.withdrawn() {
                        1
                    } else if !other.connected() {
                        2
                    } else {
                        0
                    };
                    self.players[uid].send(wire::player_status(target, status)?)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn emit_step(&mut self) -> io::Result<()> {
        let actions: Vec<_> = self
            .players
            .values_mut()
            .flat_map(|p| std::mem::take(&mut p.actions))
            .collect();
        let index = self.history.len() as u32;
        let check = if index > 0 && index % 10 == 0 {
            index as i32
        } else {
            -1
        };
        let frame = wire::step(index, STEP_MS, check, 0, &actions)?;
        let next_bytes = self.history_bytes + frame.body.len();
        if next_bytes > MAX_HISTORY {
            return Err(wire::invalid());
        }
        self.history_bytes = next_bytes;
        self.broadcast(frame.clone());
        self.history.push(frame);
        Ok(())
    }

    pub fn tick(&mut self, battle: &mut Battle, now: i64) {
        battle.advance_time(now);
        if battle.ended() {
            // Terminal rejoin only needs the service summary. Drop lockstep
            // buffers while a failed player commit waits in the durable outbox.
            self.history = Vec::new();
            self.history_bytes = 0;
            self.checks.clear();
            self.pause_request = None;
            self.paused = false;
            for player in self.players.values_mut() {
                player.actions.clear();
            }
            return;
        }
        if self
            .pause_request
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= Duration::from_secs(10))
        {
            if let Some((uid, _)) = self.pause_request.take() {
                if let Ok(frame) = wire::pause(&uid, 3) {
                    self.broadcast(frame)
                }
            }
        }
        if battle.started()
            && !battle.settling()
            && !self.paused
            && battle
                .members()
                .values()
                .any(|p| !p.withdrawn() && p.connected())
            && Instant::now() >= self.next_step
        {
            self.next_step = Instant::now() + Duration::from_millis(u64::from(STEP_MS));
            if self.emit_step().is_err() {
                battle.finish(5, now)
            }
        }
    }

    pub fn notify_end(&self, battle: &Battle) {
        for uid in self.players.keys() {
            self.send_end(battle, uid)
        }
    }

    fn send_end(&self, battle: &Battle, uid: &str) {
        let Some(finish) = battle.finish_for(uid) else {
            return;
        };
        let frame = match finish {
            Finish::Settled {
                result,
                started_at,
                finished_at,
            } => wire::settle(result, true, wire_time(started_at), wire_time(finished_at)),
            Finish::Interrupted(reason) => wire::scene_end(reason),
        };
        let _ = self.players[uid].send(frame);
    }
}

fn wire_time(timestamp: i64) -> i32 {
    timestamp.clamp(0, i64::from(i32::MAX)) as i32
}

mod history_codec {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(frames: &[Frame], s: S) -> Result<S::Ok, S::Error> {
        frames
            .iter()
            .map(|frame| (frame.message_id, STANDARD.encode(&frame.body)))
            .collect::<Vec<_>>()
            .serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Frame>, D::Error> {
        Vec::<(u32, String)>::deserialize(d)?
            .into_iter()
            .map(|(message_id, encoded)| {
                let body = STANDARD.decode(encoded).map_err(serde::de::Error::custom)?;
                Ok(Frame { message_id, body })
            })
            .collect()
    }
}
