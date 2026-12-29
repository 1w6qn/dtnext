use super::{exchange_invalid, exchange_players, valid_exchange_id, PreparedSide};
use crate::{anyhow_to_shard, ShardError};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const PREFIX: &str = "exchange:";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    players: [String; 2],
    sides: [PreparedSide; 2],
}

impl Decision {
    fn encode(&self) -> Result<Vec<u8>> {
        let bytes = serde_json::to_vec(self)?;
        // 写入前确认恢复时可独立解码，包括嵌套深度限制。
        dtnext_json::from_slice::<Self>(&bytes)?;
        Ok(bytes)
    }
}

pub(crate) struct ExchangeJournal {
    store: dtnext_store::AuxStore,
    state: Mutex<JournalState>,
    guarded: AtomicBool,
    pub(in crate::multiplayer::arkhub) enabled: bool,
}

struct JournalState {
    pending: BTreeMap<String, Exchange>,
    replacing: BTreeSet<String>,
}

#[must_use]
pub(crate) struct SaveReplacement<'a> {
    journal: &'a ExchangeJournal,
    uid: &'a str,
}

impl Drop for SaveReplacement<'_> {
    fn drop(&mut self) {
        self.journal.lock().replacing.remove(self.uid);
    }
}

struct Exchange {
    players: [String; 2],
    expires: Instant,
    prepared: [Option<PreparedSide>; 2],
    committed: bool,
    writing: bool,
    applied: BTreeSet<String>,
}

impl Exchange {
    fn involves(&self, uid: &str) -> bool {
        self.players.iter().any(|player| player == uid)
    }

    fn active(&self, now: Instant) -> bool {
        self.committed || self.writing || self.expires > now
    }
}

impl ExchangeJournal {
    fn lock(&self) -> std::sync::MutexGuard<'_, JournalState> {
        self.state.lock().expect("ArkHub exchange journal")
    }

    pub(crate) fn open(path: &Path, enabled: bool) -> Result<Option<Self>> {
        // 已经落定的交换与当前包或活动开放状态无关。
        if !enabled && !path.try_exists()? {
            return Ok(None);
        }
        let store = dtnext_store::AuxStore::open(path, 1024 * 1024)?;
        let mut pending = BTreeMap::new();
        for (key, bytes) in store.aux_scan(PREFIX)? {
            let id = &key[PREFIX.len()..];
            anyhow::ensure!(valid_exchange_id(id), "invalid ArkHub exchange key {key}");
            let decision: Decision = dtnext_json::from_slice(&bytes).with_context(|| format!(
                "unusable in-flight ArkHub exchange {id}: durable player results are required; original decision retained, no business replay"))?;
            let Decision {
                players,
                sides: [left, right],
            } = decision;
            anyhow::ensure!(
                players[0] != players[1] && players.iter().all(|p| !p.is_empty() && p.len() <= 64),
                "invalid ArkHub participants {key}"
            );
            left.validate()?;
            right.validate()?;
            pending.insert(
                id.to_owned(),
                Exchange {
                    players,
                    expires: Instant::now(),
                    prepared: [Some(left), Some(right)],
                    committed: true,
                    writing: false,
                    applied: BTreeSet::new(),
                },
            );
        }
        Ok(Some(Self {
            store,
            guarded: AtomicBool::new(!pending.is_empty()),
            state: Mutex::new(JournalState {
                pending,
                replacing: BTreeSet::new(),
            }),
            enabled,
        }))
    }

    // 对方分片也能预留本 UID。占位与 reserve 在同一锁内判定，磁盘写入期间释放锁。
    pub(crate) fn begin_save_replace<'a>(
        &'a self,
        uid: &'a str,
    ) -> Result<SaveReplacement<'a>, &'static str> {
        let mut state = self.lock();
        let now = Instant::now();
        if state
            .pending
            .values()
            .any(|row| row.active(now) && row.involves(uid))
            || !state.replacing.insert(uid.to_owned())
        {
            return Err("奇象交换或存档替换尚未完成，请在恢复后重试");
        }
        Ok(SaveReplacement { journal: self, uid })
    }

    pub(super) fn reserve(&self, id: &str, players: [String; 2]) -> bool {
        let mut state = self.lock();
        if players.iter().any(|uid| state.replacing.contains(uid)) {
            return false;
        }
        let pending = &mut state.pending;
        let now = Instant::now();
        pending.retain(|_, row| row.active(now));
        if pending
            .values()
            .any(|row| row.players.iter().any(|uid| players.contains(uid)))
            || pending.contains_key(id)
        {
            return false;
        }
        pending.insert(
            id.to_owned(),
            Exchange {
                players,
                expires: now + Duration::from_secs(90),
                prepared: [None, None],
                committed: false,
                writing: false,
                applied: BTreeSet::new(),
            },
        );
        true
    }

    pub(super) fn abort(&self, id: &str, uid: &str) {
        let mut state = self.lock();
        if state
            .pending
            .get(id)
            .is_some_and(|row| !row.committed && !row.writing && row.involves(uid))
        {
            state.pending.remove(id);
            self.refresh_guard(&state);
        }
    }

    pub(in crate::multiplayer::arkhub) fn preparing(&self, uid: &str) -> bool {
        let state = self.lock();
        let now = Instant::now();
        state
            .pending
            .values()
            .any(|row| !row.committed && row.active(now) && row.involves(uid))
    }

    pub(super) fn prepare(
        &self,
        id: &str,
        uid: &str,
        prepared: PreparedSide,
    ) -> Result<(), ShardError> {
        let mut state = self.lock();
        let row = state
            .pending
            .get_mut(id)
            .filter(|r| r.expires > Instant::now() && !r.committed && !r.writing)
            .ok_or_else(exchange_invalid)?;
        let side = row
            .players
            .iter()
            .position(|p| p == uid)
            .ok_or_else(exchange_invalid)?;
        if row.prepared[side].is_some() {
            return Err(exchange_invalid());
        }
        row.prepared[side] = Some(prepared);
        self.guarded.store(true, Ordering::Release);
        Ok(())
    }

    pub(crate) fn guards_player(&self, uid: &str) -> bool {
        self.guarded.load(Ordering::Acquire)
            && self.lock().pending.values().any(|row| {
                row.active(Instant::now())
                    && !row.applied.contains(uid)
                    && row
                        .players
                        .iter()
                        .position(|p| p == uid)
                        .is_some_and(|s| row.prepared[s].is_some())
            })
    }

    pub(crate) fn admit_player_write(
        &self,
        uid: &str,
        changes: &serde_json::Map<String, Value>,
        full: bool,
    ) -> anyhow::Result<()> {
        // 竞争写入可能失败或回滚，此处不能撤销仍有效的预留。
        let state = self.lock();
        let conflict = state.pending.values().any(|row| {
            if row.applied.contains(uid) || !row.active(Instant::now()) {
                return false;
            }
            row.players
                .iter()
                .position(|p| p == uid)
                .and_then(|i| row.prepared[i].as_ref())
                .is_some_and(|side| !side.compatible(changes, full))
        });
        anyhow::ensure!(
            !conflict,
            "overlapping ArkHub exchange is committing; retry after publication"
        );
        Ok(())
    }

    fn refresh_guard(&self, state: &JournalState) {
        self.guarded.store(
            state
                .pending
                .values()
                .any(|row| row.prepared.iter().any(Option::is_some)),
            Ordering::Release,
        );
    }

    pub(super) fn commit(&self, id: &str, args: &Value) -> Result<(), ShardError> {
        let players = exchange_players(args)?;
        let decision = {
            let mut state = self.lock();
            let row = state
                .pending
                .get_mut(id)
                .filter(|row| {
                    row.players == players
                        && row.expires > Instant::now()
                        && !row.committed
                        && !row.writing
                })
                .ok_or_else(exchange_invalid)?;
            let [Some(left), Some(right)] = &row.prepared else {
                return Err(exchange_invalid());
            };
            let decision = Decision {
                players,
                sides: [left.clone(), right.clone()],
            };
            row.writing = true;
            decision
        };
        let key = format!("{PREFIX}{id}");
        let bytes = match decision.encode() {
            Ok(bytes) => bytes,
            Err(error) => {
                self.lock()
                    .pending
                    .get_mut(id)
                    .expect("reserved exchange")
                    .writing = false;
                return Err(anyhow_to_shard(error));
            }
        };
        if let Err(error) = self.store.aux_set_durable(&key, &bytes) {
            match self.store.aux_get(&key) {
                Ok(Some(observed)) if observed == bytes => {}
                Ok(None) => {
                    self.lock()
                        .pending
                        .get_mut(id)
                        .expect("reserved exchange")
                        .writing = false;
                    return Err(anyhow_to_shard(error));
                }
                _ => {
                    return Err(anyhow_to_shard(error.context(
                        "ArkHub decision outcome unknown; reservation retained until recovery",
                    )))
                }
            }
        }
        let mut state = self.lock();
        let row = state
            .pending
            .get_mut(id)
            .expect("exchange writer retains its reservation");
        row.writing = false;
        row.committed = true;
        Ok(())
    }

    pub(super) fn decision(&self, uid: &str) -> Option<(String, PreparedSide)> {
        self.lock().pending.iter().find_map(|(id, row)| {
            let side = row.players.iter().position(|p| p == uid)?;
            if !row.committed {
                return None;
            }
            Some((id.clone(), row.prepared[side].as_ref()?.clone()))
        })
    }

    pub(crate) fn players(&self) -> Vec<String> {
        self.lock()
            .pending
            .values()
            .filter(|row| row.committed)
            .flat_map(|row| {
                row.players
                    .iter()
                    .filter(|uid| !row.applied.contains(*uid))
                    .cloned()
            })
            .collect()
    }

    pub(super) fn applied(&self, id: &str, uid: &str) -> Result<(), ShardError> {
        {
            let pending = &mut self.lock().pending;
            let Some(row) = pending.get_mut(id) else {
                return Ok(());
            };
            if row.writing {
                return Ok(());
            }
            if !row.applied.iter().any(|player| player != uid) {
                row.applied.insert(uid.to_owned());
                return Ok(());
            }
            row.writing = true;
        }
        let removed = self.store.aux_remove_durable(&format!("{PREFIX}{id}"));
        let mut state = self.lock();
        let pending = &mut state.pending;
        match removed {
            Ok(()) => {
                pending.remove(id);
                self.refresh_guard(&state);
            }
            Err(error) => {
                pending
                    .get_mut(id)
                    .expect("exchange cleanup retains its decision")
                    .writing = false;
                return Err(anyhow_to_shard(error));
            }
        }
        Ok(())
    }
}
