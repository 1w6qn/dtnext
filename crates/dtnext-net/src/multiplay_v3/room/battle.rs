use std::collections::BTreeMap;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use rand::{RngCore, rngs::OsRng};
use serde_json::{Value, json};
use tokio::time::Instant;

use crate::autochess::codec::Writer;
use crate::frame::Frame;
use crate::multiplay_transport::{send_history, Packet};

use super::super::wire::{self, Message, Settlement};
use super::super::{BattleFinish, BattleStart, IDLE_TIMEOUT, seat_token};
use super::{Card, Room, Seat};

const LOAD_TIMEOUT: Duration = Duration::from_secs(60);
const SCENE_TIMEOUT: Duration = Duration::from_secs(20 * 60);
const SETTLE_TIMEOUT: Duration = Duration::from_secs(30);
const DELIVER_RETRY: Duration = Duration::from_secs(5);
const DELIVER_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const STEP_MS: u32 = 100;
const HISTORY_BATCH_BYTES: usize = 128 * 1024;
const HISTORY_BYTES: usize = 1024 * 1024;
const INPUT_LIMIT: usize = 64 * 1024;

pub(in crate::multiplay_v3) struct ScenePlayer {
    pub token: String,
    pub position: i8,
    pub cards: Vec<Card>,
    pub buff: String,
    pub profile: Value,
    seat: Option<Seat>,
    ready: bool,
    pending: Vec<Vec<u8>>,
    pending_bytes: usize,
    settlement: Option<Settlement>,
    delivery: Delivery,
}

enum Delivery {
    Idle,
    Waiting(Instant),
    Sending,
    Recorded,
}

impl ScenePlayer {
    fn send(&self, frame: impl Into<Packet>) -> io::Result<()> {
        if let Some(seat) = &self.seat {
            seat.send(frame)?;
        }
        Ok(())
    }
}

pub(in crate::multiplay_v3) struct Scene {
    pub id: String,
    pub stage: String,
    pub when: i64,
    pub deadline: i64,
    pub seed: i32,
    pub reverse: bool,
    pub verify2: bool,
    pub players: BTreeMap<String, ScenePlayer>,
    pub created: Instant,
    mode: String,
    random_stage: bool,
    mentor: String,
    started: Option<i64>,
    closed: Option<(Instant, i64, u8)>,
    withdrawn: Option<String>,
    next_step: Option<Instant>,
    history: Vec<Arc<Frame>>,
    history_bytes: usize,
    checksums: BTreeMap<i32, (String, u32, i32)>,
    settle_after: Option<Instant>,
    pause: Option<String>,
    paused_by: Option<String>,
}

impl Scene {
    pub fn new(room: &Room, now: i64) -> Self {
        let members = room.members.iter().zip(room.members.values().rev());
        let players = members.map(|((uid, member), partner)| {
            let source = if room.reverse { partner } else { member };
            let profile = json!({
                "uid":uid,
                "nickName":member.profile["nickName"],
                "nickNumber":member.profile["nickNumber"],
                "avatar":member.profile["avatar"],
                "secretary":member.profile["secretary"],
                "secretarySkinId":member.profile["secretarySkinId"],
                "secretarySkinSp":member.profile["secretarySkinSp"],
                "level":member.profile["level"],
                "title":member.profile["title"],
            });
            (uid.clone(), ScenePlayer {
                token: seat_token(room.verify2()),
                position: member.position,
                cards: source.selected.clone(),
                buff: source.buff.clone(),
                profile,
                seat: None,
                ready: false,
                pending: Vec::new(),
                pending_bytes: 0,
                settlement: None,
                delivery: Delivery::Idle,
            })
        }).collect();
        Self {
            id: dtnext_match::random_token(),
            stage: room.stage.clone(),
            when: now,
            deadline: now + SCENE_TIMEOUT.as_secs() as i64,
            seed: (OsRng.next_u32() & i32::MAX as u32) as i32,
            reverse: room.reverse,
            verify2: room.verify2(),
            players,
            created: Instant::now(),
            mode: room.mode.clone(),
            random_stage: room.matching || room.random_stage != 0,
            mentor: room.mentor_uid.clone(),
            started: None,
            closed: None,
            withdrawn: None,
            next_step: None,
            history: Vec::new(),
            history_bytes: 0,
            checksums: BTreeMap::new(),
            settle_after: None,
            pause: None,
            paused_by: None,
        }
    }

    pub fn battle(&self, uid: &str) -> Option<BattleStart> {
        let mine = self.players.get(uid)?;
        let (partner_uid, partner) = self.players.iter().find(|(other, _)| *other != uid)?;
        let chars = |player: &ScenePlayer| {
            player
                .cards
                .iter()
                .map(|card| {
                    json!({
                        "charId":card.char_id, "currentTmpl":card.template, "skinId":card.skin,
                    })
                })
                .collect::<Vec<_>>()
        };
        Some(BattleStart {
            scene_id: self.id.clone(),
            stage_id: self.stage.clone(),
            mode_id: self.mode.clone(),
            partner_uid: partner_uid.clone(),
            reverse: self.reverse,
            mentor: self.mentor == uid,
            random_stage: self.random_stage,
            photo_players: json!({
                "mine":mine.profile,"mate":partner.profile,
                "mineChars":chars(mine),"mateChars":chars(partner),
            }),
        })
    }

    pub fn finish(&self, uid: &str) -> Option<BattleFinish> {
        let (_, _, reason) = self.closed?;
        let battle = self.battle(uid)?;
        let outcome = match (reason, self.withdrawn.as_deref()) {
            (_, Some(withdrawn)) => {
                json!({"earlyQuit":true,"mateQuit":withdrawn != uid,"win":false})
            }
            (0, _) => {
                let settlement = self.players.get(uid)?.settlement.as_ref()?;
                let mut outcome = settlement.outcome();
                if self.verify2 {
                    let partner = self.players.get(&battle.partner_uid)?.settlement.as_ref()?;
                    for (key, result_key) in [("comment", "comment"), ("buff", "buffId")] {
                        outcome[key] = json!({"mine":settlement.result_info[result_key],"mate":partner.result_info[result_key]});
                    }
                }
                outcome
            }
            _ => return None,
        };
        Some(BattleFinish { battle, outcome })
    }

    pub fn connect(&mut self, uid: &str, token: &str, seat: Seat, now: i64) -> Option<()> {
        let player = self.players.get(uid)?;
        if player.token != token {
            return None;
        }
        seat.send(wire::scene_join(self, uid, now).ok()?).ok()?;
        // 102 不携带暂停信息，重连席需要补发双方已确认的暂停。
        if let Some(by) = &self.paused_by {
            seat.send(wire::uid_number(212, by, 100).ok()?).ok()?;
        }
        let replacing = self.players.get_mut(uid)?.seat.replace(seat).is_some();
        if replacing {
            self.cancel_pause_request();
        }
        if let Some((_, end, reason)) = self.closed {
            let player = self.players.get(uid)?;
            if reason != 0 {
                player.send(wire::number(110, reason)).ok()?;
            } else if let Some(result) = player.settlement.as_ref().filter(|_| self.delivered_all())
            {
                player
                    .send(wire::settled(
                        result.result,
                        self.started.unwrap_or(self.when),
                        end,
                    ))
                    .ok()?;
            }
        } else if !self.verify2
            && self.started.is_some()
            && self.next_step.is_none()
            && self.paused_by.is_none()
        {
            // First battle seat back after a total disconnect: don't catch up offline time.
            self.next_step = Some(Instant::now() + Duration::from_millis(u64::from(STEP_MS)));
        }
        self.broadcast(wire::uid_number(216, uid, 0).ok()?);
        Some(())
    }

    pub fn ended(&self) -> bool {
        self.closed.is_some()
    }

    pub fn expired(&self) -> bool {
        let Some((when, _, _)) = self.closed else { return false };
        let elapsed = when.elapsed();
        if elapsed < IDLE_TIMEOUT {
            return false;
        }
        if self.delivered_all() {
            return true;
        }
        if elapsed < DELIVER_TIMEOUT || self.players.values().any(|p| matches!(p.delivery, Delivery::Sending)) {
            return false;
        }
        for (uid, player) in &self.players {
            if matches!(player.delivery, Delivery::Waiting(_)) {
                tracing::warn!(scene = %self.id, uid, "Multiplay outcome expired without shard confirmation");
            }
        }
        true
    }

    pub fn delivered_all(&self) -> bool {
        self.players
            .values()
            .all(|player| matches!(player.delivery, Delivery::Idle | Delivery::Recorded))
    }

    pub fn outcomes(&mut self, limit: usize) -> Vec<(String, i64, BattleFinish)> {
        let Some((_, now, _)) = self.closed else {
            return Vec::new();
        };
        let instant = Instant::now();
        let mut outcomes = Vec::new();
        for uid in self.players.iter().filter(|(_, player)| {
            matches!(player.delivery, Delivery::Waiting(retry) if retry <= instant)
        }).map(|(uid, _)| uid.clone()).take(limit).collect::<Vec<_>>() {
            if let Some(finish) = self.finish(&uid) {
                self.players.get_mut(&uid).unwrap().delivery = Delivery::Sending;
                outcomes.push((uid, now, finish));
            }
        }
        outcomes
    }

    pub fn delivered(&mut self, uid: &str, recorded: bool) {
        let pending = !self.delivered_all();
        if let Some(player) = self.players.get_mut(uid) {
            player.delivery = if recorded {
                Delivery::Recorded
            } else {
                Delivery::Waiting(Instant::now() + DELIVER_RETRY)
            };
        }
        if pending && self.delivered_all() {
            if let Some((_, end, 0)) = self.closed {
                let start = self.started.unwrap_or(self.when);
                for player in self.players.values() {
                    if let Some(result) = &player.settlement {
                        let _ = player.send(wire::settled(result.result, start, end));
                    }
                }
            }
        }
    }

    pub fn remaining(&self) -> Duration {
        SCENE_TIMEOUT.saturating_sub(self.created.elapsed())
    }

    pub fn disconnect(&mut self, uid: &str, id: u64) {
        if let Some(player) = self.players.get_mut(uid) {
            if player.seat.as_ref().is_some_and(|seat| seat.id == id) {
                player.seat = None;
                if let Ok(frame) = wire::uid_number(216, uid, 2) {
                    self.broadcast(frame);
                }
                self.cancel_pause_request();
                if !self.verify2 && self.players.values().all(|player| player.seat.is_none()) {
                    // Automatic suspension affects stepping, not the manual pause or deadline.
                    self.next_step = None;
                }
            }
        }
    }

    fn cancel_pause_request(&mut self) {
        if let Some(requester) = self.pause.take() {
            if let Ok(frame) = wire::uid_number(212, &requester, 3) {
                self.broadcast(frame);
            }
        }
    }

    fn broadcast(&self, frame: impl Into<Arc<Frame>>) {
        let frame: Arc<Frame> = frame.into();
        for player in self.players.values() {
            let _ = player.send(Arc::clone(&frame));
        }
    }

    fn close(&mut self, reason: u8, now: i64) {
        self.closed = Some((Instant::now(), now, reason));
        self.pause = None;
        self.paused_by = None;
        self.history.clear();
        self.checksums.clear();
        for player in self.players.values_mut() {
            player.pending.clear();
            if reason == 0 || self.withdrawn.is_some() {
                player.delivery = Delivery::Waiting(Instant::now());
            }
            if reason != 0 {
                let _ = player.send(wire::number(110, reason));
            }
        }
    }

    fn step(&mut self) -> io::Result<()> {
        let mut movements = Vec::new();
        for player in self.players.values_mut() {
            movements.append(&mut player.pending);
            player.pending_bytes = 0;
        }
        let frame = Arc::new(wire::step(self.history.len() as u32, STEP_MS, &movements)?);
        if self.history_bytes + frame.body.len() > HISTORY_BYTES {
            return Err(wire::invalid());
        }
        self.history_bytes += frame.body.len();
        self.broadcast(Arc::clone(&frame));
        self.history.push(frame);
        Ok(())
    }

    pub fn handle(&mut self, uid: &str, id: u64, msg: Message, now: i64) -> io::Result<()> {
        let player = self.players.get(uid).ok_or_else(wire::invalid)?;
        if !player.seat.as_ref().is_some_and(|seat| seat.id == id) {
            return Err(wire::invalid());
        }
        if self.ended() {
            return Ok(());
        }
        let started = self.started.is_some();
        match msg {
            Message::Ready => {
                self.players.get_mut(uid).unwrap().ready = true;
                self.players[uid].send(Frame::empty(104))?;
                if !started
                    && self
                        .players
                        .values()
                        .all(|player| player.ready && player.seat.is_some())
                {
                    self.started = Some(now);
                    self.next_step =
                        Some(Instant::now() + Duration::from_millis(u64::from(STEP_MS)));
                }
            }
            Message::Step if started => {
                // Scene steps are produced once by the room clock and shared by both seats.
            }
            Message::History(seq) if started => send_history(
                118, &self.history, seq as usize, HISTORY_BATCH_BYTES, |frame| player.send(frame),
            )?,
            Message::Action(movements)
                if started
                    && player.ready
                    && self.paused_by.is_none()
                    && self.settle_after.is_none() =>
            {
                let position = player.position as u8;
                let player = self.players.get_mut(uid).unwrap();
                for mut movement in movements {
                    movement[0] = position;
                    player.pending_bytes += movement.len();
                    if player.pending_bytes > INPUT_LIMIT {
                        return Err(wire::invalid());
                    }
                    player.pending.push(movement);
                }
                player.send(Frame::empty(112))?;
            }
            Message::Check(seq, checksum, hp) if started && seq >= 0 => {
                if let Some((first, previous, old_hp)) = self.checksums.get(&seq) {
                    if first != uid {
                        if *previous != checksum || *old_hp != hp {
                            let mut out = Writer::new();
                            out.write_i32(seq);
                            self.broadcast(out.into_frame(116));
                            self.close(5, now);
                            return Ok(());
                        }
                        self.checksums.remove(&seq);
                    }
                } else if self.checksums.len() < 256 {
                    self.checksums.insert(seq, (uid.to_owned(), checksum, hp));
                }
            }
            Message::Mark(mut mark) if started => {
                mark[0] = player.position as u8;
                self.broadcast(Frame {
                    message_id: 120,
                    body: mark,
                });
            }
            Message::Verify2Mark(op, row, col) if started => {
                let mut out = Writer::new();
                out.write_string2(uid)?.write_u8(op).write_i32(row).write_i32(col);
                self.broadcast(out.into_frame(120));
            }
            Message::Pause(action) if started => self.pause(uid, action)?,
            Message::Status => {
                for (uid, other) in &self.players {
                    player.send(wire::uid_number(
                        216,
                        uid,
                        if other.seat.is_some() { 0 } else { 2 },
                    )?)?;
                }
            }
            Message::Quit => {
                self.withdrawn = Some(uid.to_owned());
                player.send(Frame::empty(106))?;
                self.broadcast(wire::uid_number(216, uid, 1)?);
                self.close(3, now);
            }
            Message::End => self.close(3, now),
            Message::Settle(settle)
                if started
                    && player.ready
                    && settle.result <= 1
                    && settle.hp >= 0
                    && settle.kills >= 0 =>
            {
                if player.settlement.is_some() {
                    return Ok(());
                }
                self.players.get_mut(uid).unwrap().settlement = Some(settle);
                self.settle_after
                    .get_or_insert(Instant::now() + SETTLE_TIMEOUT);
                let claims = self
                    .players
                    .values()
                    .filter_map(|member| member.settlement.as_ref())
                    .collect::<Vec<_>>();
                if let [a, b] = claims.as_slice() {
                    let verified = a.result == b.result
                        && a.checksum == b.checksum
                        && a.hp == b.hp
                        && a.kills == b.kills
                        && if self.verify2 { verify2_result_matches(a, b) } else { result_matches(a, b) };
                    self.close(if verified { 0 } else { 5 }, now);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn pause(&mut self, uid: &str, action: i8) -> io::Result<()> {
        // A fresh request cannot stand in for consent from an absent seat.
        // Resuming an already confirmed pause still does not need a partner.
        if action == 1
            && (self.players.len() != 2 || self.players.values().any(|player| player.seat.is_none()))
        {
            return Ok(());
        }
        match action {
            1 if matches!(self.pause.as_deref(), Some(requester) if requester != uid) => {
                self.paused_by = Some(uid.to_owned());
                self.pause = None;
                self.broadcast(wire::uid_number(212, uid, 100)?);
            }
            1 if self.paused_by.is_none() => {
                self.pause = Some(uid.to_owned());
                self.broadcast(wire::uid_number(212, uid, 1)?);
            }
            2 if self.paused_by.is_some() => {
                self.paused_by = None;
                self.next_step = Some(Instant::now() + Duration::from_millis(u64::from(STEP_MS)));
                self.broadcast(wire::uid_number(212, uid, 101)?);
            }
            3 | 4 if self.pause.is_some() => {
                self.pause = None;
                self.broadcast(wire::uid_number(212, uid, action as u8)?);
            }
            _ => {}
        }
        Ok(())
    }

    pub fn tick(&mut self, now: i64) {
        if self.ended() {
            return;
        }
        let instant = Instant::now();
        if self.started.is_none() && self.created.elapsed() >= LOAD_TIMEOUT {
            self.close(1, now);
        } else if self.remaining().is_zero() {
            self.close(4, now);
        } else if self
            .settle_after
            .is_some_and(|deadline| instant >= deadline)
        {
            self.close(2, now);
        } else if self.paused_by.is_none() {
            if let Some(next) = self.next_step.filter(|next| instant >= *next) {
                self.next_step = Some(next + Duration::from_millis(u64::from(STEP_MS)));
                if self.step().is_err() {
                    self.close(4, now);
                }
            }
        }
    }
}

fn result_matches(a: &Settlement, b: &Settlement) -> bool {
    let (Some(a), Some(b)) = (a.result_info.as_object(), b.result_info.as_object()) else {
        return false;
    };
    if a.contains_key("targets") && b.contains_key("targets") {
        // 常规赛的倒地次数按席位计算，双方同步的目标进度需一致。
        let shared = |key: &&String| key.as_str() != "fail";
        a.keys().filter(shared).count() == b.keys().filter(shared).count()
            && a.iter()
                .all(|(key, value)| key == "fail" || b.get(key) == Some(value))
    } else {
        a == b
    }
}

fn verify2_result_matches(a: &Settlement, b: &Settlement) -> bool {
    let (a, b) = (&a.result_info, &b.result_info);
    if let (Some(a), Some(b)) = (a["targets"].as_array(), b["targets"].as_array()) {
        return a.len() == b.len() && a.iter().zip(b).all(|(a, b)| {
            a["complete"].is_boolean() && a["complete"] == b["complete"] && a["progress"] == b["progress"]
        });
    }
    ["goal", "wave"].into_iter().any(|key| !a[key].is_null() && a[key] == b[key])
}
