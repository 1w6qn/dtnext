use std::collections::BTreeMap;
use std::fmt::Write;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Result};
use dtnext_rules::multiplay::ID;
use dtnext_store::AuxStore;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::Instant;

const CHECKPOINT: &str = "multiplay-authority-v1:checkpoint";
const PRESENCE: &str = "multiplay-authority-v1:presence";

#[derive(Serialize, Deserialize)]
struct Presence(#[serde(with = "crate::time_codec")] Instant);

pub const MAX_CHECKPOINT_BYTES: usize = 128 * 1024 * 1024;
const PREFIX: &str = "multiplay-outcome-v1:";
const MAX_OUTCOMES: usize = 4096;
const RETRY: Duration = Duration::from_secs(3);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    version: u32,
    scene: String,
    uid: String,
    args: Value,
}

impl Record {
    fn key(&self) -> String {
        // The native UID need not be numeric in development mode. Encode it
        // rather than letting a delimiter create ambiguous receipt identities.
        let mut key = String::with_capacity(PREFIX.len() + self.scene.len() + 1 + self.uid.len() * 2);
        write!(key, "{PREFIX}{}:", self.scene).unwrap();
        for byte in self.uid.bytes() {
            write!(key, "{byte:02x}").unwrap();
        }
        key
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "unsupported Multiplay outbox version");
        ensure!(
            self.scene.len() == 32 && self.scene.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid Multiplay scene identity"
        );
        ensure!(
            !self.uid.is_empty() && self.uid.len() <= 256,
            "invalid Multiplay participant"
        );
        ensure!(
            self.args["activityId"] == ID && self.args["sceneId"] == self.scene,
            "inconsistent Multiplay outbox identity"
        );
        ensure!(
            self.args["partnerUid"]
                .as_str()
                .is_some_and(|uid| !uid.is_empty() && uid != self.uid),
            "invalid Multiplay partner"
        );
        ensure!(
            self.args["startedAt"].as_i64().is_some(),
            "missing Multiplay creation time"
        );
        ensure!(
            self.args["stageId"]
                .as_str()
                .is_some_and(|stage| !stage.is_empty()),
            "missing Multiplay stage"
        );
        for field in ["eligible", "won", "abandoned", "matched"] {
            ensure!(
                self.args[field].is_boolean(),
                "missing Multiplay outcome flag {field}"
            );
        }
        ensure!(
            self.args["won"] != true || self.args["eligible"] == true,
            "inconsistent Multiplay victory"
        );
        dtnext_rules::multiplay::Floor::deserialize(&self.args["floor"])?;
        dtnext_rules::multiplay::BattleCounters::deserialize(&self.args["counters"])?;
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Phase {
    Preparing,
    Ready(Instant),
    InFlight(u64),
}

struct Pending {
    record: Record,
    phase: Phase,
}

/// I/O work is executed outside the service lock. Preparation persists both
/// players atomically in this journal, not atomically in their separate shards.
#[derive(Clone)]
pub struct Preparation {
    pub scene: String,
    rows: Vec<(String, Vec<u8>)>,
    store: Option<Arc<AuxStore>>,
}

impl Preparation {
    pub fn persist(&self) -> Result<()> {
        if let Some(store) = &self.store {
            store.aux_apply_durable(&self.rows, &[])?;
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Delivery {
    pub scene: String,
    pub uid: String,
    pub args: Value,
    key: String,
    attempt: u64,
}

pub enum Work {
    Prepare(Preparation),
    Apply(Delivery),
}

#[derive(Default)]
pub(crate) struct Outbox {
    store: Option<Arc<AuxStore>>,
    pending: BTreeMap<String, Pending>,
    preparations: BTreeMap<String, (Instant, bool)>,
    next_attempt: u64,
    last_presence: Option<Instant>,
}

impl Outbox {
    pub fn open(path: Option<&Path>) -> Result<Self> {
        let Some(path) = path else {
            return Ok(Self::default());
        };
        let store = Arc::new(AuxStore::open(path, 1024 * 1024)?);
        let rows = store.aux_scan_page(PREFIX, None, MAX_OUTCOMES + 1)?;
        ensure!(
            rows.len() <= MAX_OUTCOMES,
            "Multiplay outcome journal exceeds capacity"
        );
        let mut pending = BTreeMap::new();
        for (key, bytes) in rows {
            ensure!(
                bytes.len() <= 4 * 1024 * 1024,
                "Multiplay outcome row exceeds size limit"
            );
            let record: Record = dtnext_json::from_slice(&bytes)?;
            record.validate()?;
            ensure!(
                record.key() == key,
                "Multiplay outcome journal key mismatch"
            );
            // The previous process may have died after player commit but before
            // deleting this row. RecordOutcome's scene receipt deduplicates it.
            pending.insert(
                key,
                Pending {
                    record,
                    phase: Phase::Ready(Instant::now()),
                },
            );
        }
        Ok(Self {
            store: Some(store),
            pending,
            ..Self::default()
        })
    }

    pub(crate) fn has_store(&self) -> bool {
        self.store.is_some()
    }

    pub(crate) fn load_checkpoint(&self) -> Result<Option<Vec<u8>>> {
        let Some(store) = &self.store else {
            return Ok(None);
        };
        let bytes = store.aux_get(CHECKPOINT)?;
        ensure!(
            bytes
                .as_ref()
                .is_none_or(|row| row.len() <= MAX_CHECKPOINT_BYTES),
            "Multiplay checkpoint size exceeds limit"
        );
        Ok(bytes)
    }

    pub(crate) fn load_presence(&self) -> Result<Option<Instant>> {
        let Some(store) = &self.store else {
            return Ok(None);
        };
        store
            .aux_get(PRESENCE)?
            .map(|bytes| dtnext_json::from_slice::<Presence>(&bytes).map(|stamp| stamp.0))
            .transpose()
            .map_err(Into::into)
    }

    // Advance the durable room state and remove a confirmed outbox row in
    // one transaction. Recovery cannot forget which player already applied.
    pub(crate) fn save_checkpoint(
        &mut self,
        bytes: Option<Vec<u8>>,
        completed: Option<&Delivery>,
        online_match: bool,
    ) -> Result<()> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        ensure!(
            completed.is_none() || bytes.is_some(),
            "cannot complete Multiplay delivery without a checkpoint"
        );
        let mut rows = Vec::new();
        if let Some(bytes) = bytes {
            ensure!(
                bytes.len() <= MAX_CHECKPOINT_BYTES,
                "Multiplay checkpoint size exceeds limit"
            );
            rows.push((CHECKPOINT.to_owned(), bytes));
        }
        // 有人在线匹配时单独刷新停机前的时间锚，不为心跳重写整份战斗历史。
        let now = Instant::now();
        let refresh_presence = online_match
            && (!rows.is_empty()
                || self
                    .last_presence
                    .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(1)));
        if refresh_presence {
            rows.push((PRESENCE.to_owned(), serde_json::to_vec(&Presence(now))?));
        }
        let removals = completed.map(|row| std::slice::from_ref(&row.key)).unwrap_or_default();
        store.aux_apply_durable(&rows, removals)?;
        if refresh_presence {
            self.last_presence = Some(now);
        }
        Ok(())
    }
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn has_capacity(&self, reserved: usize) -> bool {
        self.pending
            .len()
            .saturating_add(reserved)
            .saturating_add(2)
            <= MAX_OUTCOMES
    }

    pub fn blocks(&self, uid: &str) -> bool {
        self.pending.values().any(|row| row.record.uid == uid)
    }

    pub fn contains_scene(&self, scene: &str) -> bool {
        self.pending.values().any(|row| row.record.scene == scene)
    }

    pub fn enqueue(&mut self, scene: &str, outcomes: Vec<(String, Value)>) -> Result<()> {
        if self.contains_scene(scene) {
            return Ok(());
        }
        ensure!(
            outcomes.len() == 2 && self.pending.len() + outcomes.len() <= MAX_OUTCOMES,
            "Multiplay outcome journal is full"
        );
        let mut rows = Vec::with_capacity(outcomes.len());
        for (uid, args) in outcomes {
            let record = Record {
                version: 1,
                scene: scene.to_owned(),
                uid,
                args,
            };
            record.validate()?;
            let key = record.key();
            if rows
                .iter()
                .any(|(other, _): &(String, Pending)| other == &key)
            {
                bail!("duplicate Multiplay participant");
            }
            rows.push((
                key,
                Pending {
                    record,
                    phase: Phase::Preparing,
                },
            ));
        }
        // Validation precedes any publication. No partial pair is admitted.
        self.pending.extend(rows);
        self.preparations
            .insert(scene.to_owned(), (Instant::now(), false));
        Ok(())
    }

    pub fn work(&mut self, limit: usize) -> Vec<Work> {
        let now = Instant::now();
        let mut work = Vec::new();
        for (scene, (retry, in_flight)) in &mut self.preparations {
            if work.len() >= limit {
                break;
            }
            if *in_flight || now < *retry {
                continue;
            }
            let rows = self
                .pending
                .iter()
                .filter(|(_, row)| row.record.scene == *scene)
                .map(|(key, row)| Ok((key.clone(), serde_json::to_vec(&row.record)?)))
                .collect::<Result<Vec<_>>>();
            if let Ok(rows) = rows {
                *in_flight = true;
                work.push(Work::Prepare(Preparation {
                    scene: scene.clone(),
                    rows,
                    store: self.store.clone(),
                }));
            }
        }
        for (key, row) in &mut self.pending {
            if work.len() >= limit {
                break;
            }
            if !matches!(row.phase, Phase::Ready(retry) if now >= retry) {
                continue;
            }
            self.next_attempt = self.next_attempt.wrapping_add(1);
            row.phase = Phase::InFlight(self.next_attempt);
            work.push(Work::Apply(Delivery {
                scene: row.record.scene.clone(),
                uid: row.record.uid.clone(),
                args: row.record.args.clone(),
                key: key.clone(),
                attempt: self.next_attempt,
            }));
        }
        work
    }

    pub fn prepared(&mut self, preparation: &Preparation, success: bool) {
        let Some((retry, in_flight)) = self.preparations.get_mut(&preparation.scene) else {
            return;
        };
        if !*in_flight {
            return;
        }
        if !success {
            *in_flight = false;
            *retry = Instant::now() + RETRY;
            return;
        }
        self.preparations.remove(&preparation.scene);
        for row in self
            .pending
            .values_mut()
            .filter(|row| row.record.scene == preparation.scene)
        {
            row.phase = Phase::Ready(Instant::now());
        }
    }

    pub fn delivered(&mut self, delivery: &Delivery, success: bool) -> bool {
        let Some(row) = self.pending.get_mut(&delivery.key) else {
            return false;
        };
        if !matches!(row.phase, Phase::InFlight(attempt) if attempt == delivery.attempt) {
            return false;
        }
        if success {
            self.pending.remove(&delivery.key);
        } else {
            row.phase = Phase::Ready(Instant::now() + RETRY);
        }
        success
    }
}
