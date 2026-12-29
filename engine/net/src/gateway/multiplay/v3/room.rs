mod battle;
mod cards;
mod commands;
mod draft;
mod lifecycle;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::Arc;
use std::time::Duration;

use rand::seq::{IteratorRandom, SliceRandom};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tokio::time::Instant;

use crate::gateway::autochess::codec::Writer;
use crate::gateway::frame::Frame;
use crate::gateway::transport::Packet;
use dtnext_rules::multiplay_verify2;

use super::wire::{self, Choice, Message};
use super::{seat_token, IDLE_TIMEOUT, MATCH_TIMEOUT};
pub(super) use battle::Scene;

pub(super) const PREPARE: i8 = 1;
const SHOW: i8 = 2;
const PICK: i8 = 3;
const SQUAD: i8 = 4;
const IN_BATTLE: i8 = 6;
const END: i8 = 7;
const ROOM_DURATION: Duration = Duration::from_secs(900);
const MATCH_PREPARATION: Duration = Duration::from_secs(120);

fn random_difficulty(profile: &Value, mode: &str) -> i8 {
    match profile["modeDifficulty"][mode].as_str() {
        Some("ORDINARY") => 1,
        Some("DIFFICULTY") => 2,
        Some("EXTREMELY") => 3,
        _ => 0,
    }
}

pub(super) struct Seat {
    pub id: u64,
    pub send: mpsc::Sender<Packet>,
}

impl Seat {
    pub fn send(&self, frame: impl Into<Packet>) -> io::Result<()> {
        self.send.try_send(frame.into()).map_err(|_| wire::invalid())
    }
}

pub(super) struct Member {
    pub token: String,
    pub profile: Value,
    pub position: i8,
    pub seat: Option<Seat>,
    pub state: u8,
    pub likes: bool,
    pub prefer: Vec<Card>,
    pub backup: Vec<Card>,
    pub backup_overlap: Vec<i32>,
    pub temporary: Vec<Card>,
    pub selected: Vec<Card>,
    pub buff: String,
    squad_min: usize,
    squad_max: usize,
}

#[derive(Clone, Debug)]
pub(super) struct Card {
    pub id: i32,
    pub inst_id: i32,
    pub char_id: String,
    pub level: i32,
    pub phase: i32,
    pub favor: i32,
    pub potential: i32,
    pub template: String,
    pub main_skill_level: i32,
    pub skills: Vec<(i32, i32)>,
    pub skill: i32,
    pub equip: String,
    pub equips: BTreeMap<String, (i32, i32, i32)>,
    pub skin: String,
}

pub(super) struct Room {
    pub id: String,
    pub activity: String,
    pub address: String,
    pub owner: String,
    pub matching: bool,
    pub mentor: i64,
    pub mentor_uid: String,
    stages: BTreeMap<String, Vec<String>>,
    owner_stages: BTreeMap<String, Vec<String>>,
    pub mode: String,
    pub stage: String,
    pub random_stage: i8,
    pub position: i8,
    pub reverse: bool,
    pub phase: i8,
    pub deadline: i64,
    created: Instant,
    pub members: BTreeMap<String, Member>,
    pub scenes: Vec<Scene>,
    pub turn: Option<String>,
    pub picks: i8,
    pub pick_max: i8,
    pub must_pick: bool,
    pub disputed: BTreeSet<String>,
    pick_number: usize,
    pick_starts: usize,
    pick_deadline: Option<Instant>,
    pub pick_end: i64,
    preparation: Option<Instant>,
    last_presence: Instant,
    continued: BTreeSet<String>,
}

impl Room {
    pub fn new(
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        stages: BTreeMap<String, Vec<String>>,
        matching: bool,
        mentor: i64,
        reverse: bool,
    ) -> Self {
        let (mode, stage) = stages
            .iter()
            .find_map(|(id, values)| values.first().map(|stage| (id.clone(), stage.clone())))
            .expect("validated multiplayer stage pool");
        let (mode, stage) = if activity == multiplay_verify2::ID {
            stages.get("mode_normal_ordinary").and_then(|pool| pool.choose(&mut OsRng))
                .map_or((mode, stage), |stage| ("mode_normal_ordinary".to_owned(), stage.clone()))
        } else {
            (mode, stage)
        };
        let random_stage = random_difficulty(&profile, &mode);
        let mut members = BTreeMap::new();
        members.insert(uid.to_owned(), Member::new(profile, 1, &mode, activity == multiplay_verify2::ID));
        let now = Instant::now();
        Self {
            id: dtnext_match::random_token()[..14].to_owned(),
            activity: activity.to_owned(),
            address,
            owner: uid.to_owned(),
            matching,
            mentor,
            mentor_uid: String::new(),
            owner_stages: stages.clone(),
            stages,
            mode,
            stage,
            random_stage,
            position: 0,
            reverse,
            phase: PREPARE,
            deadline: 0,
            created: now,
            members,
            scenes: Vec::new(),
            turn: None,
            picks: 0,
            pick_max: 0,
            must_pick: false,
            disputed: BTreeSet::new(),
            pick_number: 0,
            pick_starts: 0,
            pick_deadline: None,
            pick_end: 0,
            preparation: None,
            last_presence: now,
            continued: BTreeSet::new(),
        }
    }

    pub fn add(&mut self, uid: &str, profile: Value) {
        let position = 3 - self.members[&self.owner].position;
        let verify2 = self.verify2();
        self.members
            .insert(uid.to_owned(), Member::new(profile, position, &self.mode, verify2));
        self.last_presence = Instant::now();
    }

    pub fn pair(&mut self) {
        self.preparation = Some(Instant::now() + MATCH_PREPARATION);
    }

    pub fn team_info(&self, uid: &str) -> Value {
        json!({"teamId": self.id, "mentorUid": self.mentor_uid, "serverAddress": self.address, "serverToken":self.members[uid].token})
    }

    pub fn verify2(&self) -> bool {
        self.activity == multiplay_verify2::ID
    }

    pub fn queue_expired(&self) -> bool {
        self.matching && self.members.len() == 1 && self.created.elapsed() >= MATCH_TIMEOUT
    }

    fn private_room_expired(&self) -> bool {
        !self.matching && self.phase < IN_BATTLE && self.created.elapsed() >= ROOM_DURATION
    }

    pub fn restrict_stages(&mut self, partner_stages: &BTreeMap<String, Vec<String>>) -> bool {
        let shared: BTreeMap<String, Vec<String>> = self
            .owner_stages
            .iter()
            .filter_map(|(mode, stages)| {
                let available = partner_stages.get(mode)?;
                let shared: Vec<_> = stages
                    .iter()
                    .filter(|stage| available.contains(stage))
                    .cloned()
                    .collect();
                (!shared.is_empty()).then(|| (mode.clone(), shared))
            })
            .collect();
        let Some((mode, stages)) = shared.first_key_value() else {
            return false;
        };
        let selection = if self.matching {
            shared.iter()
                .flat_map(|(mode, stages)| stages.iter().map(move |stage| (mode, stage)))
                .choose(&mut OsRng)
        } else if !shared
            .get(&self.mode)
            .is_some_and(|pool| pool.contains(&self.stage))
        {
            Some((mode, &stages[0]))
        } else {
            None
        };
        if let Some((mode, stage)) = selection {
            self.mode.clone_from(mode);
            self.stage.clone_from(stage);
            let owner = self.members.get_mut(&self.owner).expect("room owner");
            self.random_stage = random_difficulty(&owner.profile, mode);
            owner.load(mode);
        }
        self.stages = shared;
        true
    }

    pub fn active_scene(&self) -> Option<&Scene> {
        self.scenes.last().filter(|scene| !scene.ended())
    }

    fn broadcast(&self, frame: Frame) {
        let frame = Arc::new(frame);
        for member in self.members.values() {
            member.send(Arc::clone(&frame));
        }
    }

    pub(super) fn member_state_for(&self, viewer: &str, uid: &str, member: &Member) -> u8 {
        if self.verify2() {
            return member.state.min(7);
        }
        // 结算页只对已点继续的队友显示 STAGE_NOTREADY，本人仍处于 IN_SETTLE。
        if self.matching && self.phase == END && uid != viewer && self.continued.contains(uid) {
            return 0;
        }
        member.state
    }

    fn status(&self) -> io::Result<()> {
        for (uid, member) in &self.members {
            if member.seat.is_some() {
                member.send(wire::team_status(self, uid)?);
            }
        }
        Ok(())
    }

    pub fn connect_room(&mut self, uid: &str, token: &str, seat: Seat, now: i64) -> Option<()> {
        if self.matching && self.members.len() != 2 {
            return None;
        }
        let member = self.members.get_mut(uid)?;
        if member.token != token {
            return None;
        }
        seat.send(wire::team_join(0, now).ok()?).ok()?;
        member.seat = Some(seat);
        self.last_presence = Instant::now();
        if self.deadline == 0 {
            self.deadline = now + self.remaining_seconds();
        }
        if self.matching && self.phase == PREPARE && self.both_online() {
            self.start_show(now);
        }
        self.status().ok()
    }

    pub fn connect_scene(&mut self, uid: &str, token: &str, seat: Seat, now: i64) -> Option<()> {
        self.scenes.last_mut()?.connect(uid, token, seat, now)
    }

    pub fn disconnect(&mut self, uid: &str, id: u64, battle: bool) {
        if battle {
            for scene in &mut self.scenes {
                scene.disconnect(uid, id);
            }
            return;
        }
        if let Some(member) = self.members.get_mut(uid) {
            if member.seat.as_ref().is_some_and(|seat| seat.id == id) {
                member.seat = None;
                self.last_presence = Instant::now();
                let _ = self.status();
            }
        }
    }

    fn both_online(&self) -> bool {
        self.members.len() == 2 && self.members.values().all(|member| member.seat.is_some())
    }

    fn remove(&mut self, uid: &str) {
        if uid == self.owner || self.matching || self.phase != PREPARE {
            for (other, member) in &self.members {
                if other != uid {
                    member.send(wire::number(618, 0));
                }
            }
            self.members.clear();
        } else {
            self.members.remove(uid);
            self.stages.clone_from(&self.owner_stages);
        }
    }
}
