use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use dtnext_rules::multiplay::Squad;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Notify};
use tokio::time::Instant;

use super::{
    scene::{Scene, SceneMember},
    token,
    wire::{self, Message},
};
use crate::autochess::codec::Frame;

const PRIVATE_ROOM_TIME: Duration = Duration::from_secs(180);
const MATCH_CONNECTION_TIME: Duration = Duration::from_secs(15);
const MATCH_ROOM_TIME: Duration = Duration::from_secs(120);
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

pub(super) struct Member {
    profile: Value,
    token: String,
    position: i32,
    squads: Vec<Option<Squad>>,
    confirmed: Option<usize>,
    ready: bool,
    seat: Option<Seat>,
    last_seen: Instant,
}

impl Member {
    fn new(profile: Value, position: i32, stage: &str) -> Self {
        let group = stage.rsplit_once('_').map_or(stage, |(group, _)| group);
        let squads = serde_json::from_value(profile["squads"][group].clone()).unwrap_or_default();
        Self {
            profile,
            token: token(),
            position,
            squads,
            confirmed: None,
            ready: false,
            seat: None,
            last_seen: Instant::now(),
        }
    }

    fn owner_info(&self) -> String {
        json!({
            "nickname":self.profile["nickName"], "level":self.profile["level"],
            "serverName":self.profile["serverName"], "lastOnlineTs":self.profile["lastOnlineTs"],
            "avatar":self.profile["avatar"],
        })
        .to_string()
    }

    fn send(&self, frame: Frame) {
        if let Some(seat) = &self.seat {
            let _ = seat.send(frame);
        }
    }
}

pub(super) struct Room {
    pub id: String,
    pub stage: String,
    pub owner: String,
    pub public: bool,
    pub matched: bool,
    pub members: BTreeMap<String, Member>,
    pub scene: Option<Scene>,
    pub closed: bool,
    address: String,
    deadline: Instant,
    deadline_ts: i32,
}

impl Room {
    pub fn new(
        id: String,
        uid: &str,
        address: String,
        stage: String,
        position: i32,
        profile: Value,
        public: bool,
        matched: bool,
    ) -> Self {
        let wait = if matched {
            MATCH_ROOM_TIME
        } else {
            PRIVATE_ROOM_TIME
        };
        let owner = Member::new(profile, position, &stage);
        Self {
            id,
            stage,
            owner: uid.to_owned(),
            public,
            matched,
            address,
            members: BTreeMap::from([(uid.to_owned(), owner)]),
            scene: None,
            closed: false,
            deadline: Instant::now() + wait,
            deadline_ts: 0,
        }
    }

    pub fn contains(&self, uid: &str) -> bool {
        !self.closed && self.members.contains_key(uid)
    }

    pub fn add(&mut self, uid: &str, profile: Value) {
        let position = 3 - self.members[&self.owner].position;
        self.members
            .insert(uid.to_owned(), Member::new(profile, position, &self.stage));
        self.status();
    }

    fn brief(&self) -> Value {
        let owner = &self.members[&self.owner];
        json!({
            "teamId":self.id, "teamName":self.id, "stage":self.stage,
            "state":if self.scene.is_some() {3} else {1},
            "positions":self.members.values().map(|member| member.position).collect::<Vec<_>>(),
            "ownerInfo":owner.owner_info(),
        })
    }

    pub fn ticket_for(&self, uid: &str) -> Value {
        json!({"brief":self.brief(), "teamId":self.id, "serverAddress":self.address,
            "serverToken":self.members[uid].token})
    }

    pub fn friend_item(&self) -> Value {
        let profile = &self.members[&self.owner].profile;
        json!({"nickName":profile["nickName"],"nickNumber":profile["nickNumber"],
            "uid":self.owner,"level":profile["level"],"multiplayerTeam":self.brief()})
    }

    pub fn connect(
        &mut self,
        uid: &str,
        token: &str,
        battle: bool,
        seat: Seat,
        now: i64,
    ) -> io::Result<()> {
        if self.closed {
            return Err(wire::invalid());
        }
        if battle {
            return self
                .scene
                .as_mut()
                .ok_or_else(wire::invalid)?
                .connect(uid, token, seat);
        }
        self.refresh_deadline(now);
        let member = self
            .members
            .get_mut(uid)
            .filter(|player| player.token == token)
            .ok_or_else(wire::invalid)?;
        seat.send(wire::team_join(0, "")?)?;
        member.last_seen = Instant::now();
        member.seat = Some(seat);
        self.status();
        Ok(())
    }

    pub fn disconnect(&mut self, uid: &str, id: u64, battle: bool) {
        if battle {
            if let Some(scene) = &mut self.scene {
                scene.disconnect(uid, id);
            }
        } else if let Some(member) = self
            .members
            .get_mut(uid)
            .filter(|member| member.seat.as_ref().is_some_and(|seat| seat.id == id))
        {
            member.seat = None;
            member.last_seen = Instant::now();
            member.ready = false;
            self.status();
        }
    }

    fn status_for(&self, viewer: &str) -> io::Result<Frame> {
        let players: Vec<_> = self
            .members
            .iter()
            .map(|(uid, member)| {
                let brief_data = if uid == viewer {
                    wire::encode_brief(uid, &member.owner_info(), &member.squads)?
                } else {
                    let mut visible = vec![None; member.squads.len()];
                    if let Some(index) = member.confirmed {
                        visible[index] = member.squads[index].clone();
                    }
                    wire::encode_brief(uid, &member.owner_info(), &visible)?
                };
                Ok((uid, member, brief_data))
            })
            .collect::<io::Result<_>>()?;
        let status: Vec<_> = players
            .iter()
            .map(|(uid, member, brief_data)| wire::TeamPlayer {
                uid,
                brief_data,
                position: member.position,
                current_squad: member.confirmed.map_or(-1, |index| index as i8),
                state: if self.scene.is_some() {
                    IN_BATTLE
                } else if member.seat.is_none() {
                    OFFLINE
                } else if member.ready {
                    READY
                } else if member.confirmed.is_some() {
                    IDLE
                } else {
                    IN_SQUAD
                },
            })
            .collect();
        wire::team_status(&wire::TeamStatus {
            state: if self.scene.is_some() { 3 } else { 1 },
            stage_id: &self.stage,
            owner_id: &self.owner,
            force_end_ts: self.deadline_ts,
            players: &status,
            scene: self.scene_info(viewer),
        })
    }

    fn scene_info(&self, uid: &str) -> wire::SceneInfo<'_> {
        if let Some(scene) = &self.scene {
            if let Some(token) = scene.token_for(uid) {
                return wire::SceneInfo {
                    scene_id: &scene.id,
                    address: &self.address,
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

    fn status(&self) {
        for (uid, player) in &self.members {
            if let Ok(frame) = self.status_for(uid) {
                player.send(frame);
            }
        }
    }

    fn broadcast(&self, frame: Frame) {
        for player in self.members.values() {
            player.send(frame.clone());
        }
    }

    fn remove(&mut self, uid: &str, kicked: bool) {
        if uid == self.owner || self.matched {
            self.close();
        } else if let Some(member) = self.members.remove(uid) {
            if kicked {
                member.send(wire::kick(1));
            }
            self.status();
        }
    }

    pub(super) fn close(&mut self) {
        self.broadcast(wire::kick(0));
        self.closed = true;
    }

    pub fn message(
        &mut self,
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
        let member = self
            .members
            .get_mut(uid)
            .filter(|member| member.seat.as_ref().is_some_and(|seat| seat.id == id))
            .ok_or_else(wire::invalid)?;
        match message {
            Message::TeamStatus => {
                let frame = self.status_for(uid)?;
                self.members[uid].send(frame);
            }
            Message::TeamLeave if self.scene.is_none() => {
                member.send(wire::empty(604));
                self.remove(uid, false);
            }
            Message::TeamSquadChange {
                operation,
                index,
                squad,
            } if self.scene.is_none() => {
                let selection = usize::try_from(index).ok();
                if operation == 1 {
                    member.confirmed = None;
                    member.ready = false;
                } else if operation == 2 {
                    let index = if squad.is_empty() {
                        selection
                            .filter(|&index| member.squads.get(index).is_some_and(Option::is_some))
                    } else {
                        let requested = dtnext_json::from_str::<Squad>(&squad).ok();
                        requested.and_then(|requested| {
                            member.squads.iter().position(|saved| {
                                saved.as_ref().is_some_and(|saved| {
                                    saved
                                        .squad
                                        .iter()
                                        .map(|item| item.inst_id)
                                        .eq(requested.squad.iter().map(|item| item.inst_id))
                                })
                            })
                        })
                    };
                    if let Some(index) = index {
                        member.confirmed = Some(index);
                        member.ready = false;
                    }
                }
                member.send(wire::empty(614));
                self.status();
            }
            Message::TeamReady(ready) if self.scene.is_none() => {
                member.ready = ready && member.confirmed.is_some();
                self.status();
                self.start_scene(now)?;
            }
            Message::TeamSceneStart if self.scene.is_some() => {
                let frame = wire::team_start(0, &self.scene_info(uid))?;
                self.members[uid].send(frame);
            }
            Message::TeamSceneStart => self.start_scene(now)?,
            Message::TeamChat { operation, param }
                if self.scene.is_none() && operation == 1 && (0..=8).contains(&param) =>
            {
                self.broadcast(wire::chat(uid, operation, param)?);
            }
            Message::TeamKick(target)
                if self.scene.is_none() && !self.matched && uid == self.owner && target != uid =>
            {
                self.remove(&target, true)
            }
            Message::TeamSetting(stage) if stage == self.stage && uid == self.owner => {
                self.status()
            }
            Message::Unknown => {}
            _ => {}
        }
        Ok(())
    }

    fn start_scene(&mut self, now: i64) -> io::Result<()> {
        if !dtnext_rules::multiplay::battle_window_open(now)
            || self.scene.is_some()
            || self.members.len() != 2
            || !self
                .members
                .values()
                .all(|member| member.ready && member.seat.is_some())
        {
            return Ok(());
        }
        let players = self
            .members
            .iter()
            .filter_map(|(uid, member)| {
                let squad = member.squads.get(member.confirmed?)?.as_ref()?.clone();
                Some((uid.clone(), SceneMember::new(member.position, squad)))
            })
            .collect::<BTreeMap<_, _>>();
        if players.len() != 2 {
            return Err(wire::invalid());
        }
        self.scene = Some(Scene::new(self.stage.clone(), now, players));
        for (uid, player) in &self.members {
            player.send(wire::team_start(0, &self.scene_info(uid))?);
        }
        self.status();
        Ok(())
    }

    pub fn tick(&mut self, now: i64) {
        if self.closed {
            return;
        }
        if let Some(scene) = &mut self.scene {
            scene.tick(now);
            if !scene.retire() {
                return;
            }
            self.scene = None;
            if self.matched {
                self.closed = true;
                return;
            }
            for member in self.members.values_mut() {
                member.ready = false;
            }
            self.deadline_ts = 0;
            self.deadline = Instant::now() + PRIVATE_ROOM_TIME;
            self.refresh_deadline(now);
            self.status();
        }
        let instant = Instant::now();
        self.refresh_deadline(now);
        if instant >= self.deadline || !dtnext_rules::multiplay::battle_window_open(now) {
            self.close();
            return;
        }
        let max_retry = if self.matched {
            MATCH_CONNECTION_TIME
        } else {
            PRIVATE_ROOM_TIME
        };
        let expired: Vec<_> = self
            .members
            .iter()
            .filter(|(_, member)| {
                member.seat.is_none() && instant.duration_since(member.last_seen) >= max_retry
            })
            .map(|(uid, _)| uid.clone())
            .collect();
        for uid in expired {
            self.remove(&uid, false);
        }
    }

    fn refresh_deadline(&mut self, now: i64) {
        if self.deadline_ts == 0 {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            self.deadline_ts = now
                .saturating_add(remaining.as_secs() as i64)
                .min(i64::from(i32::MAX)) as i32;
        }
    }
}
