use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

use dtnext_rules::multiplay::{BattleCounters, Floor, Squad, ID};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};
use tokio::time::Instant;

use super::{
    room::Seat,
    token,
    wire::{self, Frame, Message, Settlement},
    BattleStart, Delivery,
};

const SCENE_TIME: Duration = Duration::from_secs(900);
const LOAD_TIME: Duration = Duration::from_secs(60);
const SETTLE_TIME: Duration = Duration::from_secs(90);
const STEP_MS: u32 = 100;
const MAX_HISTORY: usize = 1024 * 1024;
const HISTORY_BATCH: usize = 96 * 1024;
const MAX_PENDING_ACTIONS: usize = 256;

enum Commit {
    Wait(Instant),
    InFlight,
    Stored,
}

pub(super) struct SceneMember {
    token: String,
    position: i32,
    squad: Squad,
    seat: Option<Seat>,
    ready: bool,
    withdrawn: bool,
    actions: Vec<Vec<u8>>,
    settlement: Option<Settlement>,
    commit: Commit,
}

impl SceneMember {
    pub fn new(position: i32, squad: Squad) -> Self {
        Self {
            token: token(),
            position,
            squad,
            seat: None,
            ready: false,
            withdrawn: false,
            actions: Vec::new(),
            settlement: None,
            commit: Commit::Wait(Instant::now()),
        }
    }

    fn send(&self, frame: Frame) -> io::Result<()> {
        self.seat.as_ref().map_or(Ok(()), |seat| seat.send(frame))
    }
}

pub(super) struct Scene {
    pub id: String,
    stage: String,
    seed: i32,
    players: BTreeMap<String, SceneMember>,
    created: Instant,
    created_at: i64,
    started_at: Option<i64>,
    next_step: Instant,
    history: Vec<Frame>,
    history_bytes: usize,
    checks: BTreeMap<i32, (String, u32, i32)>,
    pause_request: Option<(String, Instant)>,
    paused: bool,
    settling: Option<Instant>,
    ended: Option<End>,
}

struct End {
    when: Instant,
    timestamp: i64,
    reason: u32,
}

impl Scene {
    pub fn new(stage: String, now: i64, players: BTreeMap<String, SceneMember>) -> Self {
        let instant = Instant::now();
        Self {
            id: token(),
            stage,
            seed: (OsRng.next_u32() & (i32::MAX as u32)) as i32,
            players,
            created: instant,
            created_at: now,
            started_at: None,
            next_step: instant,
            history: Vec::new(),
            history_bytes: 0,
            checks: BTreeMap::new(),
            pause_request: None,
            paused: false,
            settling: None,
            ended: None,
        }
    }

    pub fn token_for(&self, uid: &str) -> Option<&str> {
        self.players
            .get(uid)
            .filter(|player| !player.withdrawn)
            .map(|player| player.token.as_str())
    }

    pub fn start_for(&self, uid: &str) -> Option<BattleStart> {
        self.players.get(uid).filter(|player| !player.withdrawn)?;
        Some(BattleStart {
            scene_id: self.id.clone(),
            stage_id: self.stage.clone(),
            partner_uid: self.players.keys().find(|other| *other != uid)?.clone(),
            started_at: self.created_at,
        })
    }

    pub fn connect(&mut self, uid: &str, token: &str, seat: Seat) -> io::Result<()> {
        if self.token_for(uid) != Some(token) {
            return Err(wire::invalid());
        }
        let users: Vec<_> = self
            .players
            .iter()
            .map(|(uid, player)| wire::SceneUser {
                uid,
                squad: &player.squad,
                position: player.position,
            })
            .collect();
        seat.send(wire::scene_join(&wire::SceneStatus {
            code: 0,
            create_ts: wire_time(self.created_at),
            force_end_ts: wire_time(self.created_at.saturating_add(SCENE_TIME.as_secs() as i64)),
            new_token: token,
            stage_id: &self.stage,
            stage_seed: self.seed,
            users: &users,
        })?)?;
        if self.paused {
            seat.send(wire::pause(uid, 100)?)?;
        } else if let Some((requested_by, _)) = &self.pause_request {
            seat.send(wire::pause(requested_by, 1)?)?;
        }
        if let Some(player) = self.players.get_mut(uid) {
            player.seat = Some(seat);
        }
        self.broadcast(wire::player_status(uid, 0)?);
        if self.all_stored() {
            self.send_end(uid);
        }
        Ok(())
    }

    pub fn disconnect(&mut self, uid: &str, id: u64) {
        if let Some(player) = self
            .players
            .get_mut(uid)
            .filter(|player| player.seat.as_ref().is_some_and(|seat| seat.id == id))
        {
            player.seat = None;
            if let Ok(frame) = wire::player_status(uid, 2) {
                self.broadcast(frame);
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

    pub fn message(&mut self, uid: &str, id: u64, message: Message, now: i64) -> io::Result<()> {
        let player = self
            .players
            .get_mut(uid)
            .filter(|player| {
                !player.withdrawn && player.seat.as_ref().is_some_and(|seat| seat.id == id)
            })
            .ok_or_else(wire::invalid)?;
        if self.ended.is_some() {
            if self.all_stored() && matches!(message, Message::Settle(_) | Message::SceneEnd) {
                self.send_end(uid);
            }
            return Ok(());
        }
        match message {
            Message::SceneReady => {
                player.ready = true;
                player.send(wire::empty(104))?;
                if self.started_at.is_none()
                    && self
                        .players
                        .values()
                        .all(|player| player.ready && player.seat.is_some())
                {
                    self.started_at = Some(now);
                    self.next_step = Instant::now();
                }
            }
            Message::SceneEnd | Message::Settle(Settlement { result: 2, .. }) => {
                player.withdrawn = true;
                self.pause_request = None;
                self.paused = false;
                self.broadcast(wire::player_status(uid, 1)?);
                if self.players.values().all(|player| player.withdrawn) {
                    self.finish(3, now);
                } else {
                    self.check_settlements(now);
                }
            }
            Message::History(index) => self.history(uid, index)?,
            Message::Action(actions)
                if self.started_at.is_some() && !self.paused && self.settling.is_none() =>
            {
                if player.actions.len() + actions.len() > MAX_PENDING_ACTIONS {
                    return Err(wire::invalid());
                }
                player.actions.extend(
                    actions
                        .into_iter()
                        .filter_map(|action| wire::bound_action(action, player.position)),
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
                            self.finish(5, now);
                        }
                    }
                } else if self.checks.len() < 1024 {
                    self.checks.insert(sequence, (uid.to_owned(), checksum, hp));
                }
            }
            Message::Settle(report) if self.started_at.is_some() => {
                if !valid_report(&report)
                    || player
                        .settlement
                        .as_ref()
                        .is_some_and(|previous| previous != &report)
                {
                    return Err(wire::invalid());
                }
                player.settlement = Some(report);
                self.settling.get_or_insert_with(Instant::now);
                self.check_settlements(now);
            }
            Message::Pause(operation) if self.started_at.is_some() && self.settling.is_none() => {
                self.pause(uid, operation)?
            }
            Message::Mark {
                operation,
                row,
                col,
            } if self.started_at.is_some()
                && self.settling.is_none()
                && (0..=2).contains(&operation)
                && (0..=127).contains(&row)
                && (0..=127).contains(&col) =>
            {
                self.broadcast(wire::mark(uid, operation, row, col)?);
            }
            Message::PlayerStatus => {
                for (target, other) in &self.players {
                    let status = if other.withdrawn {
                        1
                    } else if other.seat.is_none() {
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

    fn check_settlements(&mut self, now: i64) {
        if !self
            .players
            .values()
            .all(|player| player.settlement.is_some() || player.withdrawn)
        {
            return;
        }
        let reports: Vec<_> = self
            .players
            .values()
            .filter(|player| !player.withdrawn)
            .filter_map(|player| player.settlement.as_ref())
            .collect();
        let reason = match reports.as_slice() {
            [] => 3,
            [a, b] if (a.result, a.hp, a.checksum) != (b.result, b.hp, b.checksum) => 5,
            _ => 0,
        };
        self.finish(reason, now);
    }

    fn finish(&mut self, reason: u32, now: i64) {
        self.ended.get_or_insert_with(|| End {
            when: Instant::now(),
            timestamp: now,
            reason,
        });
    }

    fn emit_step(&mut self) -> io::Result<()> {
        let actions: Vec<_> = self
            .players
            .values_mut()
            .flat_map(|player| std::mem::take(&mut player.actions))
            .collect();
        let index = self.history.len() as u32;
        let check = if index > 0 && index % 10 == 0 {
            index as i32
        } else {
            -1
        };
        let frame = wire::step(index, STEP_MS, check, 0, &actions)?;
        self.history_bytes += frame.body.len();
        if self.history_bytes > MAX_HISTORY {
            return Err(wire::invalid());
        }
        self.broadcast(frame.clone());
        self.history.push(frame);
        Ok(())
    }

    pub fn tick(&mut self, now: i64) {
        if self.ended.is_some() {
            return;
        }
        if self
            .pause_request
            .as_ref()
            .is_some_and(|(_, since)| since.elapsed() >= Duration::from_secs(10))
        {
            if let Some((uid, _)) = self.pause_request.take() {
                if let Ok(frame) = wire::pause(&uid, 3) {
                    self.broadcast(frame);
                }
            }
        }
        let elapsed = self.created.elapsed();
        if elapsed >= SCENE_TIME {
            self.finish(
                if self.players.values().all(|player| player.seat.is_none()) {
                    6
                } else {
                    4
                },
                now,
            );
        } else if self.started_at.is_none() && elapsed >= LOAD_TIME {
            self.finish(1, now);
        } else if let Some(start) = self.settling {
            if start.elapsed() >= SETTLE_TIME {
                self.finish(2, now);
            }
        } else if self.started_at.is_some()
            && !self.paused
            && self
                .players
                .values()
                .any(|player| !player.withdrawn && player.seat.is_some())
            && Instant::now() >= self.next_step
        {
            self.next_step = Instant::now() + Duration::from_millis(u64::from(STEP_MS));
            if self.emit_step().is_err() {
                self.finish(5, now);
            }
        }
    }

    pub fn deliveries(
        &mut self,
        room: &str,
        matched: bool,
        output: &mut Vec<Delivery>,
        limit: usize,
    ) {
        let Some(end) = &self.ended else { return };
        let now = Instant::now();
        let ids: Vec<_> = self.players.keys().cloned().collect();
        for uid in &ids {
            if output.len() >= limit {
                break;
            }
            let player = self.players.get_mut(uid).expect("scene member exists");
            if !matches!(player.commit, Commit::Wait(retry) if now >= retry) {
                continue;
            }
            let Some(partner) = ids.iter().find(|other| *other != uid) else {
                continue;
            };
            let report = player.settlement.as_ref();
            let eligible = end.reason == 0 && !player.withdrawn && report.is_some();
            let abandoned = player.withdrawn
                || (self.started_at.is_some()
                    && matches!(end.reason, 2 | 4 | 6)
                    && player.seat.is_none()
                    && report.is_none());
            let counters = report
                .filter(|_| eligible)
                .map_or_else(BattleCounters::default, |report| {
                    battle_counters(&report.battle_stats)
                });
            player.commit = Commit::InFlight;
            output.push(Delivery {room:room.to_owned(), scene:self.id.clone(), uid:uid.clone(), args:json!({
                "activityId":ID, "sceneId":self.id, "stageId":self.stage, "partnerUid":partner,
                "startedAt":self.created_at, "floor":if player.position == 1 {Floor::Upper} else {Floor::Lower},
                "eligible":eligible, "won":eligible && report.is_some_and(|report| report.result == 0),
                "abandoned":abandoned, "matched":matched, "counters":counters,
            })});
        }
    }

    pub fn delivered(&mut self, uid: &str, success: bool) {
        if let Some(player) = self.players.get_mut(uid) {
            player.commit = if success {
                Commit::Stored
            } else {
                Commit::Wait(Instant::now() + Duration::from_secs(3))
            };
        }
        if self.all_stored() {
            for uid in self.players.keys() {
                self.send_end(uid);
            }
        }
    }

    fn all_stored(&self) -> bool {
        self.ended.is_some()
            && self
                .players
                .values()
                .all(|player| matches!(player.commit, Commit::Stored))
    }

    fn send_end(&self, uid: &str) {
        let Some(end) = &self.ended else { return };
        let player = &self.players[uid];
        if end.reason == 0 && !player.withdrawn {
            if let Some(report) = &player.settlement {
                let _ = player.send(wire::settle(
                    report.result as u8,
                    true,
                    wire_time(self.started_at.unwrap_or(self.created_at)),
                    wire_time(end.timestamp),
                ));
            }
        } else {
            let _ = player.send(wire::scene_end(if player.withdrawn && end.reason == 0 {
                3
            } else {
                end.reason
            }));
        }
    }

    pub fn retire(&self) -> bool {
        self.ended.as_ref().is_some_and(|end| {
            (self.all_stored() && end.when.elapsed() >= Duration::from_secs(3))
                || end.when.elapsed() >= SETTLE_TIME
        })
    }
}

fn wire_time(timestamp: i64) -> i32 {
    timestamp.clamp(0, i64::from(i32::MAX)) as i32
}

fn valid_report(report: &Settlement) -> bool {
    matches!(report.result, 0 | 1)
        && (0..=10_000).contains(&report.hp)
        && (0..=10_000).contains(&report.kills)
        && report.battle_stats["stats"].is_object()
        && report.battle_stats["stats"]["leftHp"]
            .as_i64()
            .is_none_or(|hp| hp == i64::from(report.hp))
        && report.battle_stats["isCheat"]
            .as_str()
            .is_none_or(|flag| flag.is_empty() || flag == "0")
}

fn battle_counters(report: &Value) -> BattleCounters {
    let stats = &report["stats"];
    let mut counters = BattleCounters::default();
    for (field, id, event) in [
        ("enemyStats", "enemyId", "killed"),
        ("charStats", "charId", "born"),
    ] {
        for (key, count) in counter_rows(&stats[field]) {
            let kind = &key["counterType"];
            let valid = if event == "killed" {
                (matches!(kind.as_str(), Some("HP_ZERO" | "FALLDOWN"))
                    || matches!(kind.as_i64(), Some(0 | 1)))
                    && !matches!(key["isInvalidKilled"].as_bool(), Some(true))
                    && key["isInvalidKilled"].as_i64().unwrap_or(0) == 0
            } else {
                kind == "SPAWN" || kind == 0
            };
            if let Some(unit) = key[id].as_str().filter(|_| valid) {
                let total = counters
                    .events
                    .entry(unit.to_owned())
                    .or_default()
                    .entry(event.to_owned())
                    .or_default();
                *total += count;
            }
        }
    }
    for (key, count) in counter_rows(&stats["skillTrigStats"]) {
        if let Some(skill) = key.as_str() {
            *counters.skill_triggers.entry(skill.to_owned()).or_default() += count;
        }
    }
    if let Some(extra) = stats["extraBattleInfo"].as_object() {
        for (key, value) in extra {
            let Some((unit, event)) = key
                .strip_prefix("SIMPLE,")
                .and_then(|key| key.split_once(','))
            else {
                continue;
            };
            if let Some(count) = stat_count(value) {
                counters
                    .recorded_events
                    .entry(unit.to_owned())
                    .or_default()
                    .insert(event.to_owned(), count);
            }
        }
    }
    counters
}

fn counter_rows(value: &Value) -> impl Iterator<Item = (&Value, i64)> {
    value.as_array().into_iter().flatten().filter_map(|row| {
        let key = row.get("Key")?;
        let count = stat_count(&row["Value"])?;
        Some((key, count))
    })
}

fn stat_count(value: &Value) -> Option<i64> {
    value
        .as_i64()
        .or_else(|| value.as_str()?.parse().ok())
        .filter(|count| (0..=10_000).contains(count))
}
