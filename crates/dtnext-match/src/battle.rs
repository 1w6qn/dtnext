use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Result};
use dtnext_rules::multiplay::{BattleCounters, Floor, Squad, ID};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::time::Instant;

use crate::outbox::{Delivery, Outbox, Preparation, Work};

pub const SCENE_TIME: Duration = Duration::from_secs(900);
const LOAD_TIME: Duration = Duration::from_secs(60);
const SETTLE_TIME: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Settlement {
    pub result: i32,
    pub checksum: u32,
    pub hp: i32,
    pub kills: i32,
    pub battle_stats: Value,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct BattleStart {
    pub scene_id: String,
    pub stage_id: String,
    pub partner_uid: String,
    pub started_at: i64,
}

#[derive(Deserialize, Serialize)]
pub struct Member {
    token: String,
    position: i32,
    squad: Squad,
    #[serde(skip)]
    connection: Option<u64>,
    ready: bool,
    withdrawn: bool,
    settlement: Option<Settlement>,
}

impl Member {
    pub fn position(&self) -> i32 {
        self.position
    }
    pub fn squad(&self) -> &Squad {
        &self.squad
    }
    pub fn connected(&self) -> bool {
        self.connection.is_some()
    }
    pub fn withdrawn(&self) -> bool {
        self.withdrawn
    }
}

#[derive(Deserialize, Serialize)]
struct End {
    #[serde(with = "crate::time_codec")]
    when: Instant,
    timestamp: i64,
    reason: u32,
}

/// Authority for one shared scene. Rejoin tokens, connection generations,
/// readiness, withdrawal and report agreement do not depend on TCP bindings.
#[derive(Deserialize, Serialize)]
pub struct Battle {
    id: String,
    stage: String,
    seed: i32,
    players: BTreeMap<String, Member>,
    #[serde(with = "crate::time_codec")]
    created: Instant,
    created_at: i64,
    started_at: Option<i64>,
    #[serde(with = "crate::time_codec::option")]
    settling: Option<Instant>,
    ended: Option<End>,
    matched: bool,
    #[serde(skip)]
    enqueued: bool,
    attached: bool,
    stored: BTreeSet<String>,
    frozen: Option<Vec<(String, Value)>>,
}

pub enum Finish {
    Settled {
        result: u8,
        started_at: i64,
        finished_at: i64,
    },
    Interrupted(u32),
}

impl Battle {
    fn new(stage: String, now: i64, matched: bool, squads: BTreeMap<String, (i32, Squad)>) -> Self {
        Self {
            id: token(),
            stage,
            seed: (OsRng.next_u32() & i32::MAX as u32) as i32,
            players: squads
                .into_iter()
                .map(|(uid, (position, squad))| {
                    (
                        uid,
                        Member {
                            token: token(),
                            position,
                            squad,
                            connection: None,
                            ready: false,
                            withdrawn: false,
                            settlement: None,
                        },
                    )
                })
                .collect(),
            created: Instant::now(),
            created_at: now,
            started_at: None,
            settling: None,
            ended: None,
            matched,
            enqueued: false,
            attached: true,
            stored: BTreeSet::new(),
            frozen: None,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn stage(&self) -> &str {
        &self.stage
    }
    pub fn seed(&self) -> i32 {
        self.seed
    }
    pub fn created_at(&self) -> i64 {
        self.created_at
    }
    pub fn started(&self) -> bool {
        self.started_at.is_some()
    }
    pub fn settling(&self) -> bool {
        self.settling.is_some()
    }
    pub fn ended(&self) -> bool {
        self.ended.is_some()
    }
    pub fn members(&self) -> &BTreeMap<String, Member> {
        &self.players
    }

    pub fn token_for(&self, uid: &str) -> Option<&str> {
        self.players
            .get(uid)
            .filter(|p| !p.withdrawn)
            .map(|p| p.token.as_str())
    }

    pub fn start_for(&self, uid: &str) -> Option<BattleStart> {
        self.players.get(uid).filter(|p| !p.withdrawn)?;
        // Native rejoin may repeat BattleStart while a sealed result is waiting
        // for its receipt. Preserve that same-scene handshake, never resurrect
        // an already detached transport projection.
        if !self.attached {
            return None;
        }
        Some(BattleStart {
            scene_id: self.id.clone(),
            stage_id: self.stage.clone(),
            partner_uid: self.players.keys().find(|other| *other != uid)?.clone(),
            started_at: self.created_at,
        })
    }

    pub fn attach(&mut self, uid: &str, token: &str, connection: u64) -> Result<()> {
        ensure!(
            self.token_for(uid) == Some(token),
            "invalid Multiplay rejoin token"
        );
        self.players
            .get_mut(uid)
            .expect("authorized participant")
            .connection = Some(connection);
        Ok(())
    }

    pub fn authorized(&self, uid: &str, connection: u64) -> bool {
        self.players
            .get(uid)
            .is_some_and(|p| !p.withdrawn && p.connection == Some(connection))
    }

    pub fn disconnect(&mut self, uid: &str, connection: u64) -> bool {
        let Some(member) = self
            .players
            .get_mut(uid)
            .filter(|p| p.connection == Some(connection))
        else {
            return false;
        };
        member.connection = None;
        true
    }

    pub fn ready(&mut self, uid: &str, connection: u64, now: i64) -> Result<bool> {
        ensure!(
            self.authorized(uid, connection),
            "stale Multiplay connection"
        );
        ensure!(self.ended.is_none(), "Multiplay scene already ended");
        self.players
            .get_mut(uid)
            .expect("authorized participant")
            .ready = true;
        let starts = self.started_at.is_none()
            && self
                .players
                .values()
                .all(|p| p.ready && p.connection.is_some());
        if starts {
            self.started_at = Some(now)
        }
        Ok(starts)
    }

    pub fn withdraw(&mut self, uid: &str, connection: u64, now: i64) -> Result<()> {
        ensure!(
            self.authorized(uid, connection),
            "stale Multiplay connection"
        );
        ensure!(self.ended.is_none(), "Multiplay scene already ended");
        self.players
            .get_mut(uid)
            .expect("authorized participant")
            .withdrawn = true;
        if self.players.values().all(|p| p.withdrawn) {
            self.finish(3, now)
        } else {
            self.check_settlements(now)
        }
        Ok(())
    }

    pub fn report(
        &mut self,
        uid: &str,
        connection: u64,
        report: Settlement,
        now: i64,
    ) -> Result<()> {
        ensure!(
            self.authorized(uid, connection) && self.started() && !self.ended(),
            "inactive Multiplay report"
        );
        ensure!(valid_report(&report), "invalid Multiplay report");
        let player = self.players.get_mut(uid).expect("authorized participant");
        ensure!(
            player
                .settlement
                .as_ref()
                .is_none_or(|previous| previous == &report),
            "conflicting Multiplay report retry"
        );
        player.settlement = Some(report);
        self.settling.get_or_insert_with(Instant::now);
        self.check_settlements(now);
        Ok(())
    }

    fn check_settlements(&mut self, now: i64) {
        if !self
            .players
            .values()
            .all(|p| p.settlement.is_some() || p.withdrawn)
        {
            return;
        }
        let reports: Vec<_> = self
            .players
            .values()
            .filter(|p| !p.withdrawn)
            .filter_map(|p| p.settlement.as_ref())
            .collect();
        let reason = match reports.as_slice() {
            [] => 3,
            [a, b] if (a.result, a.hp, a.checksum) != (b.result, b.hp, b.checksum) => 5,
            _ => 0,
        };
        self.finish(reason, now);
    }

    /// Only the trusted lockstep adapter may report a desync/overflow. First
    /// decision wins; later client frames cannot change an enqueued outcome.
    pub fn finish(&mut self, reason: u32, now: i64) {
        if self.ended.is_none() {
            self.ended = Some(End {
                when: Instant::now(),
                timestamp: now,
                reason,
            });
            self.frozen = Some(self.compute_outcomes());
            // Counters are frozen; retain only the small terminal summary for rejoin.
            for member in self.players.values_mut() {
                if let Some(report) = &mut member.settlement {
                    report.battle_stats = Value::Null;
                }
            }
        }
    }

    pub fn advance_time(&mut self, now: i64) {
        if self.ended() {
            return;
        }
        let elapsed = self.created.elapsed();
        if elapsed >= SCENE_TIME {
            self.finish(
                if self.players.values().all(|p| !p.connected()) {
                    6
                } else {
                    4
                },
                now,
            );
        } else if !self.started() && elapsed >= LOAD_TIME {
            self.finish(1, now);
        } else if self
            .settling
            .is_some_and(|start| start.elapsed() >= SETTLE_TIME)
        {
            self.finish(2, now);
        }
    }

    pub fn all_stored(&self) -> bool {
        self.ended() && self.players.keys().all(|uid| self.stored.contains(uid))
    }

    pub fn finish_for(&self, uid: &str) -> Option<Finish> {
        if !self.all_stored() {
            return None;
        }
        let end = self.ended.as_ref()?;
        let player = self.players.get(uid)?;
        if end.reason == 0 && !player.withdrawn {
            let report = player.settlement.as_ref()?;
            Some(Finish::Settled {
                result: report.result as u8,
                started_at: self.started_at.unwrap_or(self.created_at),
                finished_at: end.timestamp,
            })
        } else {
            Some(Finish::Interrupted(
                if player.withdrawn && end.reason == 0 {
                    3
                } else {
                    end.reason
                },
            ))
        }
    }

    pub fn retire(&self) -> bool {
        // A transient shard/journal outage must not evict a rejoinable result.
        // Outstanding results already reserve bounded admission capacity.
        self.ended
            .as_ref()
            .is_some_and(|end| self.all_stored() && end.when.elapsed() >= Duration::from_secs(3))
    }

    fn outcomes(&self) -> Vec<(String, Value)> {
        self.frozen.clone().unwrap_or_default()
    }

    fn compute_outcomes(&self) -> Vec<(String, Value)> {
        let Some(end) = &self.ended else {
            return Vec::new();
        };
        self.players.iter().filter_map(|(uid, player)| {
            let partner = self.players.keys().find(|other| *other != uid)?;
            let report = player.settlement.as_ref();
            let eligible = end.reason == 0 && !player.withdrawn && report.is_some();
            let abandoned = player.withdrawn || (self.started() && matches!(end.reason, 2 | 4 | 6) && !player.connected() && report.is_none());
            let counters = report.filter(|_| eligible).map_or_else(BattleCounters::default, |r| battle_counters(&r.battle_stats));
            Some((uid.clone(), json!({
                "activityId": ID, "sceneId": self.id, "stageId": self.stage, "partnerUid": partner,
                "startedAt": self.created_at, "floor": if player.position == 1 { Floor::Upper } else { Floor::Lower },
                "eligible": eligible, "won": eligible && report.is_some_and(|r| r.result == 0),
                "abandoned": abandoned, "matched": self.matched, "counters": counters,
            })))
        }).collect()
    }
}

#[derive(Default)]
pub struct Battles {
    scenes: BTreeMap<String, Battle>,
    outbox: Outbox,
}

impl Battles {
    pub(crate) fn open(path: Option<&Path>) -> Result<Self> {
        Ok(Self {
            outbox: Outbox::open(path)?,
            ..Self::default()
        })
    }

    pub fn checkpoint_enabled(&self) -> bool {
        self.outbox.has_store()
    }

    pub fn load_checkpoint(&self) -> Result<Option<Vec<u8>>> {
        self.outbox.load_checkpoint()
    }

    pub fn restore_connections(&self, lobby: &mut crate::lobby::Lobby) -> Result<()> {
        lobby.restore_connections(self.outbox.load_presence()?)
    }

    pub fn save_checkpoint(
        &mut self,
        bytes: Option<Vec<u8>>,
        completed: Option<&Delivery>,
        lobby: &crate::lobby::Lobby,
    ) -> Result<()> {
        self.outbox
            .save_checkpoint(bytes, completed, lobby.has_online_match())
    }

    pub fn scenes(&self) -> &BTreeMap<String, Battle> {
        &self.scenes
    }

    pub fn restore_scenes(&mut self, scenes: BTreeMap<String, Battle>) -> Result<()> {
        ensure!(
            scenes.len() <= 4096,
            "too many Multiplay scenes in checkpoint"
        );
        let mut live = BTreeSet::new();
        for (id, battle) in &scenes {
            ensure!(
                id == &battle.id && id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid Multiplay scene identity"
            );
            ensure!(
                battle.players.len() == 2
                    && battle
                        .players
                        .keys()
                        .all(|uid| !uid.is_empty() && uid.len() <= 256),
                "invalid Multiplay participants"
            );
            ensure!(
                battle
                    .stored
                    .iter()
                    .all(|uid| battle.players.contains_key(uid)),
                "invalid Multiplay settlement receipt"
            );
            ensure!(
                !battle.ended()
                    || battle.all_stored()
                    || battle.frozen.as_ref().is_some_and(|rows| rows.len() == 2),
                "missing sealed Multiplay outcomes"
            );
            if battle.attached {
                ensure!(
                    battle.players.keys().all(|uid| live.insert(uid)),
                    "duplicate Multiplay scene participant"
                );
            }
        }
        self.scenes = scenes;
        for battle in self.scenes.values_mut() {
            // An already delivered detached scene is reclaimed next tick.
            battle.enqueued = battle.all_stored();
        }
        Ok(())
    }
    pub fn create(
        &mut self,
        stage: String,
        now: i64,
        matched: bool,
        squads: BTreeMap<String, (i32, Squad)>,
    ) -> Result<String> {
        ensure!(
            squads.len() == 2 && squads.keys().all(|uid| !uid.is_empty() && uid.len() <= 256),
            "invalid Multiplay participants"
        );
        let reserved = self
            .scenes
            .values()
            .filter(|battle| !battle.enqueued)
            .count()
            .saturating_mul(2);
        ensure!(
            self.outbox.has_capacity(reserved),
            "Multiplay settlement queue is full"
        );
        ensure!(
            squads.keys().all(|uid| !self.outbox.blocks(uid)
                && !self
                    .scenes
                    .values()
                    .any(|battle| battle.attached && battle.players.contains_key(uid))),
            "Multiplay participant still has an active scene or pending receipt"
        );
        let battle = Battle::new(stage, now, matched, squads);
        let id = battle.id.clone();
        self.scenes.insert(id.clone(), battle);
        Ok(id)
    }

    pub fn is_empty(&self) -> bool {
        self.scenes.is_empty() && self.outbox.is_empty()
    }
    pub fn get(&self, id: &str) -> Option<&Battle> {
        self.scenes.get(id)
    }
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Battle> {
        self.scenes.get_mut(id)
    }

    /// Transport projection retirement never discards a pending outcome. When
    /// a room closes early, its detached scene still produces interruption
    /// receipts through the same outbox and cannot leak an ACTIVE player entry.
    pub fn release(&mut self, id: &str, now: i64) {
        if let Some(battle) = self.scenes.get_mut(id) {
            battle.attached = false;
            if !battle.ended() {
                for member in battle.players.values_mut() {
                    member.connection = None
                }
                battle.finish(if battle.started() { 6 } else { 1 }, now);
            }
        }
    }

    pub fn work(&mut self, now: i64, limit: usize) -> Result<Vec<Work>> {
        for battle in self.scenes.values_mut() {
            battle.advance_time(now);
            if battle.ended() && !battle.enqueued && !battle.all_stored() {
                self.outbox.enqueue(&battle.id, battle.outcomes())?;
                battle.enqueued = true;
            }
        }
        self.scenes.retain(|id, battle| {
            battle.attached || !battle.enqueued || self.outbox.contains_scene(id)
        });
        Ok(self.outbox.work(limit))
    }

    pub fn prepared(&mut self, preparation: &Preparation, success: bool) {
        self.outbox.prepared(preparation, success);
    }

    pub fn delivered(&mut self, delivery: &Delivery, success: bool) -> bool {
        if self.outbox.delivered(delivery, success) {
            if let Some(battle) = self.scenes.get_mut(&delivery.scene) {
                battle.stored.insert(delivery.uid.clone());
            }
            true
        } else {
            false
        }
    }
}

fn token() -> String {
    let mut bytes = [0_u8; 16];
    OsRng.fill_bytes(&mut bytes);
    format!("{:032x}", u128::from_be_bytes(bytes))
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
