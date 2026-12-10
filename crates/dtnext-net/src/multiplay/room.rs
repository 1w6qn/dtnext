//! Socket-facing projection of the shard-owned Multiplay team runtime.

use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;

use dtnext_shard::multiplay_room::{Command, Effect, Room as RoomState};
use tokio::sync::{Notify, mpsc};

use super::{
    scene::{Scene, SceneMember},
    wire::{self, Message},
};
use crate::autochess::codec::Frame;

const IDLE: u8 = 0;
const READY: u8 = 1;
const IN_BATTLE: u8 = 2;
const IN_SQUAD: u8 = 3;
const OFFLINE: u8 = 4;

#[derive(Clone)]
pub(super) struct Seat {
    pub id: u64,
    pub send: mpsc::Sender<Frame>,
    pub close: Arc<Notify>,
}

impl Seat {
    pub fn send(&self, frame: Frame) -> io::Result<()> {
        self.send.try_send(frame).map_err(|_| {
            self.close.notify_one();
            wire::invalid()
        })
    }
}

#[derive(Default)]
pub(super) struct Room {
    seats: BTreeMap<String, Seat>,
    pub scene: Option<Scene>,
}

impl Room {
    fn send(&self, uid: &str, frame: Frame) {
        if let Some(seat) = self.seats.get(uid) {
            let _ = seat.send(frame);
        }
    }

    fn broadcast(&self, state: &RoomState, frame: Frame) {
        for uid in state.members().keys() {
            self.send(uid, frame.clone());
        }
    }

    pub fn connect(
        &mut self,
        state: &mut RoomState,
        uid: &str,
        token: &str,
        battle: bool,
        seat: Seat,
        now: i64,
    ) -> io::Result<()> {
        if state.closed() {
            return Err(wire::invalid());
        }
        if battle {
            return self
                .scene
                .as_mut()
                .ok_or_else(wire::invalid)?
                .connect(uid, token, seat);
        }
        if !state.authorize(uid, token, now) {
            return Err(wire::invalid());
        }
        seat.send(wire::team_join(0, "")?)?;
        state.attach(uid, seat.id);
        self.seats.insert(uid.to_owned(), seat);
        self.flush(state, Some(now))
    }

    pub fn disconnect(&mut self, state: &mut RoomState, uid: &str, id: u64, battle: bool) {
        if battle {
            if let Some(scene) = &mut self.scene {
                scene.disconnect(uid, id);
            }
        } else if self.seats.get(uid).is_some_and(|seat| seat.id == id) {
            self.seats.remove(uid);
            state.disconnect(uid, id);
        }
    }

    fn status_for(&self, state: &RoomState, viewer: &str) -> io::Result<Frame> {
        let players: Vec<_> = state
            .members()
            .iter()
            .map(|(uid, member)| {
                let brief_data = if uid == viewer {
                    wire::encode_brief(uid, &member.owner_info(), member.squads())?
                } else {
                    let mut visible = vec![None; member.squads().len()];
                    if let Some(index) = member.confirmed() {
                        visible[index] = member.squads()[index].clone();
                    }
                    wire::encode_brief(uid, &member.owner_info(), &visible)?
                };
                Ok((uid, member, brief_data))
            })
            .collect::<io::Result<_>>()?;
        let players: Vec<_> = players
            .iter()
            .map(|(uid, member, brief_data)| wire::TeamPlayer {
                uid,
                brief_data,
                position: member.position(),
                current_squad: member.confirmed().map_or(-1, |index| index as i8),
                state: if state.in_scene() {
                    IN_BATTLE
                } else if member.connection().is_none() {
                    OFFLINE
                } else if member.ready() {
                    READY
                } else if member.confirmed().is_some() {
                    IDLE
                } else {
                    IN_SQUAD
                },
            })
            .collect();
        wire::team_status(&wire::TeamStatus {
            state: if state.in_scene() { 3 } else { 1 },
            stage_id: state.stage(),
            owner_id: state.owner(),
            force_end_ts: state.deadline_ts(),
            players: &players,
            scene: self.scene_info(state, viewer),
        })
    }

    fn scene_info<'a>(&'a self, state: &'a RoomState, uid: &str) -> wire::SceneInfo<'a> {
        if let Some(scene) = &self.scene {
            if let Some(token) = scene.token_for(uid) {
                return wire::SceneInfo {
                    scene_id: &scene.id,
                    address: state.address(),
                    token,
                };
            }
        }
        wire::SceneInfo {
            scene_id: "",
            address: "",
            token: "",
        }
    }

    fn status(&self, state: &RoomState) {
        for uid in state.members().keys() {
            if let Ok(frame) = self.status_for(state, uid) {
                self.send(uid, frame);
            }
        }
    }

    /// State transitions emit domain effects; encoding and bounded delivery are
    /// intentionally kept here, including the existing partial-send failures.
    pub fn flush(&mut self, state: &mut RoomState, now: Option<i64>) -> io::Result<()> {
        for effect in state.drain_effects() {
            match effect {
                Effect::Status => self.status(state),
                Effect::StatusFor(uid) => self.send(&uid, self.status_for(state, &uid)?),
                Effect::Ack { uid, message } => self.send(&uid, wire::empty(message)),
                Effect::Kick {
                    uid: Some(uid),
                    operation,
                } => self.send(&uid, wire::kick(operation)),
                Effect::Kick {
                    uid: None,
                    operation,
                } => self.broadcast(state, wire::kick(operation)),
                Effect::Chat {
                    uid,
                    operation,
                    param,
                } => self.broadcast(state, wire::chat(&uid, operation, param)?),
                Effect::StartScene => self.start_scene(state, now.ok_or_else(wire::invalid)?)?,
                Effect::SceneStarted(uid) => {
                    self.send(&uid, wire::team_start(0, &self.scene_info(state, &uid))?);
                }
            }
        }
        self.seats
            .retain(|uid, _| state.members().contains_key(uid));
        Ok(())
    }

    pub fn message(
        &mut self,
        state: &mut RoomState,
        uid: &str,
        id: u64,
        battle: bool,
        message: Message,
        now: i64,
    ) -> io::Result<()> {
        if battle {
            return self
                .scene
                .as_mut()
                .ok_or_else(wire::invalid)?
                .message(uid, id, message, now);
        }
        let command = match message {
            Message::TeamStatus => Command::Status,
            Message::TeamLeave => Command::Leave,
            Message::TeamSquadChange {
                operation,
                index,
                squad,
            } => Command::SquadChange {
                operation,
                index,
                squad,
            },
            Message::TeamReady(ready) => Command::Ready(ready),
            Message::TeamSceneStart => Command::StartScene,
            Message::TeamChat { operation, param } => Command::Chat { operation, param },
            Message::TeamKick(uid) => Command::Kick(uid),
            Message::TeamSetting(stage) => Command::Setting(stage),
            _ => Command::Ignore,
        };
        state
            .command(uid, id, command)
            .map_err(|_| wire::invalid())?;
        self.flush(state, Some(now))
    }

    fn start_scene(&mut self, state: &mut RoomState, now: i64) -> io::Result<()> {
        let Some(squads) = state.scene_squads(now).map_err(|_| wire::invalid())? else {
            return Ok(());
        };
        if squads.len() != 2 {
            return Err(wire::invalid());
        }
        let players = squads
            .into_iter()
            .map(|(uid, (position, squad))| (uid, SceneMember::new(position, squad)))
            .collect();
        self.scene = Some(Scene::new(state.stage().to_owned(), now, players));
        state.scene_started();
        for uid in state.members().keys() {
            self.send(uid, wire::team_start(0, &self.scene_info(state, uid))?);
        }
        self.status(state);
        Ok(())
    }

    pub fn tick(&mut self, state: &mut RoomState, now: i64) {
        if state.closed() {
            return;
        }
        if let Some(scene) = &mut self.scene {
            scene.tick(now);
            if !scene.retire() {
                return;
            }
            self.scene = None;
            state.scene_retired(now);
            // Private-room reset publishes its refreshed status before checking
            // the next expiration/window condition.
            let _ = self.flush(state, Some(now));
        }
        state.tick(now);
        let _ = self.flush(state, Some(now));
    }
}
