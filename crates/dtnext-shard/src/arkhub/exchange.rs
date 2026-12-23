use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;
use std::sync::atomic::{AtomicBool, Ordering};
use serde::{Deserialize, Serialize};

use super::*;

const PREFIX: &str = "exchange:";

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ExchangeReceipt {
    id: String,
    result: serde_json::Map<String, Value>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FieldResult {
    path: Vec<String>,
    object_parents: usize,
    before: FieldValue,
    after: FieldValue,
}

// Absent and JSON null are different gameplay values.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
enum FieldValue { Absent, Present(Value) }

impl FieldValue {
    fn from_ref(value: Option<&Value>) -> Self {
        value.cloned().map_or(Self::Absent, Self::Present)
    }
    fn matches(&self, value: Option<&Value>) -> bool {
        match self { Self::Absent => value.is_none(), Self::Present(expected) => Some(expected) == value }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparedSide {
    fields: Vec<FieldResult>,
    result: serde_json::Map<String, Value>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
    players: [String; 2],
    sides: [PreparedSide; 2],
}

impl PreparedSide {
    fn capture(current: &mut PlayerState, next: &mut PlayerState, result: serde_json::Map<String, Value>) -> anyhow::Result<Self> {
        fn diff(path: &mut Vec<String>, old: Option<&Value>, new: Option<&Value>, object_parents: usize, out: &mut Vec<FieldResult>) {
            if old == new { return; }
            // For a newly created object, preserve siblings written by unrelated requests.
            if let Some(Value::Object(b)) = new {
                let a = old.and_then(Value::as_object);
                if a.is_some() || (old.is_none() && !b.is_empty()) {
                    let parents = object_parents + usize::from(a.is_some());
                    for (key, child) in b {
                        path.push(key.clone()); diff(path, a.and_then(|a| a.get(key)), Some(child), parents, out); path.pop();
                    }
                    if let Some(a) = a {
                        for (key, child) in a.iter().filter(|(key, _)| !b.contains_key(*key)) {
                            path.push(key.clone()); diff(path, Some(child), None, parents, out); path.pop();
                        }
                    }
                    return;
                }
            }
            out.push(FieldResult { path: path.clone(), object_parents, before: FieldValue::from_ref(old), after: FieldValue::from_ref(new) });
        }
        let parts = next.changed_partitions(current, crate::partition_wal::PARTITION_DEPTH)?;
        let mut raw = Vec::new();
        parts.append_json(&mut raw, &mut Default::default())?;
        let actual: serde_json::Map<String, Value> = dtnext_json::from_slice(&raw)?;
        let mut fields = Vec::new();
        for (key, value) in actual {
            let old = current.get(&[&key]);
            diff(&mut vec![key], old.as_ref(), Some(&value), 0, &mut fields);
        }
        Ok(Self { fields, result })
    }

    fn compatible(&self, changes: &serde_json::Map<String, Value>, full: bool) -> bool {
        self.fields.iter().all(|field| {
            let mut node = changes.get(&field.path[0]);
            if node.is_none() && !full { return true; }
            for (depth, key) in field.path[1..].iter().enumerate() {
                node = match node {
                    Some(Value::Object(map)) => map.get(key),
                    Some(_) => return false,
                    None if depth < field.object_parents => return false,
                    None => None,
                };
            }
            field.before.matches(node)
        })
    }

    fn install(&self, player: &mut PlayerState) -> anyhow::Result<()> {
        let mut current = serde_json::Map::new();
        for field in &self.fields {
            let key = &field.path[0];
            if !current.contains_key(key) {
                if let Some(value) = player.get(&[key]) { current.insert(key.clone(), value); }
            }
        }
        anyhow::ensure!(self.compatible(&current, true), "committed ArkHub exchange fields no longer match player baseline");
        for field in &self.fields {
            let path: Vec<_> = field.path.iter().map(String::as_str).collect();
            match &field.after {
                FieldValue::Present(value) => { player.set_value(&path, value)?; }
                FieldValue::Absent => { player.remove_value_with_delta(&path)?; }
            }
        }
        Ok(())
    }

    fn validate(&self) -> anyhow::Result<()> {
        for field in &self.fields {
            anyhow::ensure!(!field.path.is_empty() && field.object_parents < field.path.len() && field.path.len() <= crate::partition_wal::PARTITION_DEPTH
                && field.path.iter().all(|key| !key.is_empty() && !key.chars().any(char::is_control))
                && field.before != field.after, "invalid ArkHub exchange result field");
        }
        Ok(())
    }
}

fn valid_exchange_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) struct ExchangeJournal {
    store: dtnext_store::AuxStore,
    state: Mutex<JournalState>,
    guarded: AtomicBool,
    pub(super) enabled: bool,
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
            let Decision { players, sides: [left, right] } = decision;
            anyhow::ensure!(players[0] != players[1] && players.iter().all(|p| !p.is_empty() && p.len() <= 64), "invalid ArkHub participants {key}");
            left.validate()?; right.validate()?;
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
            state: Mutex::new(JournalState { pending, replacing: BTreeSet::new() }),
            enabled,
        }))
    }

    // 对方分片也能预留本 UID。占位与 reserve 在同一锁内判定，磁盘写入期间释放锁。
    pub(crate) fn begin_save_replace<'a>(&'a self, uid: &'a str) -> Result<SaveReplacement<'a>, &'static str> {
        let mut state = self.lock();
        let now = Instant::now();
        if state.pending.values().any(|row| row.active(now) && row.involves(uid))
            || !state.replacing.insert(uid.to_owned())
        {
            return Err("奇象交换或存档替换尚未完成，请在恢复后重试");
        }
        Ok(SaveReplacement { journal: self, uid })
    }

    fn reserve(&self, id: &str, players: [String; 2]) -> bool {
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

    fn abort(&self, id: &str, uid: &str) {
        let mut state = self.lock();
        if state.pending.get(id).is_some_and(|row| !row.committed && !row.writing && row.involves(uid)) {
            state.pending.remove(id);
            self.refresh_guard(&state);
        }
    }

    pub(in crate::arkhub) fn preparing(&self, uid: &str) -> bool {
        let state = self.lock();
        let now = Instant::now();
        state.pending
            .values()
            .any(|row| !row.committed && row.active(now) && row.involves(uid))
    }

    fn prepare(&self, id: &str, uid: &str, prepared: PreparedSide) -> Result<(), ShardError> {
        let mut state = self.lock();
        let row = state.pending.get_mut(id).filter(|r| r.expires > Instant::now() && !r.committed && !r.writing)
            .ok_or_else(exchange_invalid)?;
        let side = row.players.iter().position(|p| p == uid).ok_or_else(exchange_invalid)?;
        if row.prepared[side].is_some() { return Err(exchange_invalid()); }
        row.prepared[side] = Some(prepared);
        self.guarded.store(true, Ordering::Release);
        Ok(())
    }

    pub(crate) fn guards_player(&self, uid: &str) -> bool {
        self.guarded.load(Ordering::Acquire) && self.lock().pending.values().any(|row| {
            row.active(Instant::now()) && !row.applied.contains(uid)
                && row.players.iter().position(|p| p == uid).is_some_and(|s| row.prepared[s].is_some())
        })
    }

    pub(crate) fn admit_player_write(&self, uid: &str, changes: &serde_json::Map<String, Value>, full: bool) -> anyhow::Result<()> {
        // This is a read-only admission check. A failed/rolled-back competing write
        // must never cancel someone else's still-valid reservation.
        let state = self.lock();
        let conflict = state.pending.values().any(|row| {
            if row.applied.contains(uid) || !row.active(Instant::now()) { return false; }
            row.players.iter().position(|p| p == uid).and_then(|i| row.prepared[i].as_ref())
                .is_some_and(|side| !side.compatible(changes, full))
        });
        anyhow::ensure!(!conflict, "overlapping ArkHub exchange is committing; retry after publication");
        Ok(())
    }

    fn refresh_guard(&self, state: &JournalState) {
        self.guarded.store(state.pending.values().any(|row| row.prepared.iter().any(Option::is_some)), Ordering::Release);
    }

    fn commit(&self, id: &str, args: &Value) -> Result<(), ShardError> {
        let players = exchange_players(args)?;
        let decision = {
            let mut state = self.lock();
            let row = state.pending.get_mut(id).filter(|row| row.players == players && row.expires > Instant::now()
                && !row.committed && !row.writing).ok_or_else(exchange_invalid)?;
            let [Some(left), Some(right)] = &row.prepared else { return Err(exchange_invalid()); };
            let decision = Decision { players, sides: [left.clone(), right.clone()] };
            row.writing = true;
            decision
        };
        let key = format!("{PREFIX}{id}");
        let bytes = (|| -> anyhow::Result<Vec<u8>> {
            let bytes = encode(&decision)?;
            // The recorded shape, including its nesting, must be loadable without any gameplay data.
            dtnext_json::from_slice::<Decision>(&bytes)?;
            Ok(bytes)
        })();
        let bytes = match bytes {
            Ok(bytes) => bytes,
            Err(error) => {
                self.lock().pending.get_mut(id).expect("reserved exchange").writing = false;
                return Err(anyhow_to_shard(error));
            }
        };
        if let Err(error) = self.store.aux_set_durable(&key, &bytes) {
            match self.store.aux_get(&key) {
                Ok(Some(observed)) if observed == bytes => {}
                Ok(None) => {
                    self.lock().pending.get_mut(id).expect("reserved exchange").writing = false;
                    return Err(anyhow_to_shard(error));
                }
                _ => return Err(anyhow_to_shard(error.context("ArkHub decision outcome unknown; reservation retained until recovery"))),
            }
        }
        let mut state = self.lock();
        let row = state.pending.get_mut(id).expect("exchange writer retains its reservation");
        row.writing = false;
        row.committed = true;
        Ok(())
    }

    fn decision(&self, uid: &str) -> Option<(String, PreparedSide)> {
        self.lock().pending.iter().find_map(|(id, row)| {
            let side = row.players.iter().position(|p| p == uid)?;
            if !row.committed { return None; }
            Some((id.clone(), row.prepared[side].as_ref()?.clone()))
        })
    }

    pub(crate) fn players(&self) -> Vec<String> {
        self.lock().pending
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

    fn applied(&self, id: &str, uid: &str) -> Result<(), ShardError> {
        {
            let pending = &mut self.lock().pending;
            let Some(row) = pending.get_mut(id) else { return Ok(()) };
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
            Ok(()) => { pending.remove(id); self.refresh_guard(&state); }
            Err(error) => {
                pending.get_mut(id).expect("exchange cleanup retains its decision").writing = false;
                return Err(anyhow_to_shard(error));
            }
        }
        Ok(())
    }
}

impl ShardWorker {
    pub(in crate::arkhub) fn arkhub_exchange(
        &mut self,
        uid: &str,
        _now: i64,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        let journal = self
            .resources
            .arkhub_exchanges
            .clone()
            .filter(|journal| journal.enabled && self.store.is_some())
            .ok_or_else(|| ShardError::unavailable("奇象交换需要持久化"))?;
        let id = || {
            args["id"]
                .as_str()
                .filter(|id| valid_exchange_id(id))
                .ok_or_else(exchange_invalid)
        };
        let result = match action {
            "inspect" | "validate" => {
                self.arkhub_recover_exchange(uid, &journal)?;
                let mut state = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
                let package = self.resources.package.as_deref();
                if action == "validate" {
                    let at = args["at"].as_i64().ok_or_else(exchange_invalid)?;
                    let Value::Object(result) = arkhub::apply_exchange(&mut state, package, at, args)? else { return Err(exchange_invalid()); };
                    let current = &mut self.players.get_mut(uid).expect("exchange player prepared").player;
                    let prepared = PreparedSide::capture(current, &mut state, result.clone()).map_err(anyhow_to_shard)?;
                    journal.prepare(id()?, uid, prepared)?;
                    Value::Object(result)
                } else {
                    arkhub::prepare_exchange(&mut state, package, args)?
                }
            }
            "reserve" => json!({"reserved": journal.reserve(id()?, exchange_players(args)?)}),
            "abort" => {
                journal.abort(id()?, uid);
                json!({})
            }
            "commit" => {
                journal.commit(id()?, args)?;
                json!({"committed": true})
            }
            "apply" => {
                let requested = id()?;
                let receipt = match self.arkhub_recover_exchange(uid, &journal)? {
                    Some(receipt) => receipt,
                    None => self.exchange_receipt(uid)?.ok_or_else(exchange_invalid)?,
                };
                if receipt.id != requested {
                    return Err(exchange_invalid());
                }
                Value::Object(receipt.result)
            }
            _ => return Err(exchange_invalid()),
        };
        ShardReply::json(&result)
    }

    fn exchange_receipt(&self, uid: &str) -> ShardResult<Option<ExchangeReceipt>> {
        let store = self.store.as_ref()
            .ok_or_else(|| ShardError::unavailable("奇象交换需要持久化"))?;
        let Some(bytes) = store.aux_get(&format!("arkhub:exchange:{uid}")).map_err(anyhow_to_shard)? else {
            return Ok(None);
        };
        let receipt: ExchangeReceipt = dtnext_json::from_slice(&bytes)
            .map_err(|error| ShardError::internal(format!("奇象交换回执损坏: {error}")))?;
        if !valid_exchange_id(&receipt.id) {
            return Err(ShardError::internal("奇象交换回执编号无效"));
        }
        Ok(Some(receipt))
    }

    pub(super) fn arkhub_recover_exchange(
        &mut self,
        uid: &str,
        journal: &ExchangeJournal,
    ) -> ShardResult<Option<ExchangeReceipt>> {
        let Some((id, decision)) = journal.decision(uid) else {
            return Ok(None);
        };
        if let Some(receipt) = self.exchange_receipt(uid)?.filter(|receipt| receipt.id == id) {
            journal.applied(&id, uid)?;
            return Ok(Some(receipt));
        }
        if !self.known_player(uid).map_err(anyhow_to_shard)? {
            return Err(ShardError::internal("committed ArkHub exchange has no player baseline"));
        }
        let mut state = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        decision.install(&mut state).map_err(anyhow_to_shard)?;
        let receipt = ExchangeReceipt { id, result: decision.result };
        self.store
            .as_mut()
            .expect("exchange requires a store")
            .commit_player_aux_for(
                uid, crate::persist::OP_ARKHUB_EXCHANGE_APPLY,
                &mut self.players.get_mut(uid).expect("prepared player").player,
                &mut state,
                &[(format!("arkhub:exchange:{uid}"), encode(&receipt)?)],
            )
            .map_err(anyhow_to_shard)?;
        self.players
            .get_mut(uid)
            .expect("prepared exchange player")
            .publish_state(state);
        journal.applied(&receipt.id, uid)?;
        Ok(Some(receipt))
    }
}

fn exchange_players(value: &Value) -> Result<[String; 2], ShardError> {
    let uid = |key: &str| {
        value[key]
            .as_str()
            .filter(|uid| !uid.is_empty() && uid.len() <= 64)
            .map(str::to_owned)
            .ok_or_else(exchange_invalid)
    };
    let from = uid("from")?;
    let to = uid("to")?;
    if from == to {
        return Err(exchange_invalid());
    }
    Ok([from, to])
}

fn exchange_invalid() -> ShardError {
    RuleError::bad_request("无效的奇象交换").into()
}
