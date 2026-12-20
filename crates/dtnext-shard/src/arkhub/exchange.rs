use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use super::*;

const PREFIX: &str = "exchange:";

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ExchangeReceipt {
    id: String,
    result: serde_json::Map<String, Value>,
}

fn valid_exchange_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) struct ExchangeJournal {
    store: dtnext_store::AuxStore,
    state: Mutex<JournalState>,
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
    committed: Option<Value>,
    writing: bool,
    applied: BTreeSet<String>,
}

impl Exchange {
    fn active(&self, now: Instant) -> bool {
        self.committed.is_some() || self.writing || self.expires > now
    }
}

impl ExchangeJournal {
    fn lock(&self) -> std::sync::MutexGuard<'_, JournalState> {
        self.state.lock().expect("ArkHub exchange journal")
    }

    pub(crate) fn open(path: &Path, enabled: bool) -> Result<Option<Self>> {
        // 换包后仍须保护旧交换所需的存档，直到可用的内容包恢复。
        if !enabled && !path.try_exists()? {
            return Ok(None);
        }
        let store = dtnext_store::AuxStore::open(path, 1024 * 1024)?;
        let mut pending = BTreeMap::new();
        for (key, bytes) in store.aux_scan(PREFIX)? {
            let id = &key[PREFIX.len()..];
            anyhow::ensure!(valid_exchange_id(id), "invalid ArkHub exchange key {key}");
            let value: Value = dtnext_json::from_slice(&bytes)?;
            let players = exchange_players(&value)
                .map_err(|_| anyhow::anyhow!("invalid ArkHub exchange {key}"))?;
            pending.insert(
                id.to_owned(),
                Exchange {
                    players,
                    expires: Instant::now(),
                    committed: Some(value),
                    writing: false,
                    applied: BTreeSet::new(),
                },
            );
        }
        Ok(Some(Self {
            store,
            state: Mutex::new(JournalState { pending, replacing: BTreeSet::new() }),
            enabled,
        }))
    }

    // 对方分片也能预留本 UID。占位与 reserve 在同一锁内判定，磁盘写入期间释放锁。
    pub(crate) fn begin_save_replace<'a>(&'a self, uid: &'a str) -> Result<SaveReplacement<'a>, &'static str> {
        let mut state = self.lock();
        let now = Instant::now();
        if state.pending.values().any(|row| {
            row.active(now) && row.players.iter().any(|player| player == uid)
        }) || !state.replacing.insert(uid.to_owned()) {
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
                committed: None,
                writing: false,
                applied: BTreeSet::new(),
            },
        );
        true
    }

    fn abort(&self, id: &str, uid: &str) {
        let pending = &mut self.lock().pending;
        if pending.get(id).is_some_and(|row| {
            row.committed.is_none() && !row.writing && row.players.iter().any(|player| player == uid)
        }) {
            pending.remove(id);
        }
    }

    pub(in crate::arkhub) fn preparing(&self, uid: &str) -> bool {
        self.lock().pending
            .values()
            .any(|row| {
                row.committed.is_none()
                    && (row.writing || row.expires > Instant::now())
                    && row.players.iter().any(|player| player == uid)
            })
    }

    fn commit(&self, id: &str, now: i64, args: &Value) -> Result<(), ShardError> {
        let players = exchange_players(args)?;
        let mut decision = args.clone();
        decision["now"] = json!(now);
        let bytes = encode(&decision)?;
        {
            let pending = &mut self.lock().pending;
            let row = pending.get_mut(id).filter(|row| {
                row.players == players && row.expires > Instant::now()
                    && row.committed.is_none() && !row.writing
            }).ok_or_else(exchange_invalid)?;
            row.writing = true;
        }
        let saved = self.store.aux_set_durable(&format!("{PREFIX}{id}"), &bytes);
        let pending = &mut self.lock().pending;
        let row = pending.get_mut(id).expect("exchange writer retains its reservation");
        row.writing = false;
        saved.map_err(anyhow_to_shard)?;
        row.committed = Some(decision);
        Ok(())
    }

    fn decision(&self, uid: &str) -> Option<(String, Value, usize)> {
        self.lock().pending
            .iter()
            .find_map(|(id, row)| {
                let player = row.players.iter().position(|player| player == uid)?;
                Some((id.clone(), row.committed.as_ref()?.clone(), player))
            })
    }

    pub(crate) fn players(&self) -> Vec<String> {
        self.lock().pending
            .values()
            .filter(|row| row.committed.is_some())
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
        let pending = &mut self.lock().pending;
        match removed {
            Ok(()) => { pending.remove(id); }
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
        now: i64,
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
                    arkhub::apply_exchange(&mut state, package, now, args)?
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
                journal.commit(id()?, now, args)?;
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
        let Some((id, decision, side)) = journal.decision(uid) else {
            return Ok(None);
        };
        if let Some(receipt) = self.exchange_receipt(uid)?.filter(|receipt| receipt.id == id) {
            journal.applied(&id, uid)?;
            return Ok(Some(receipt));
        }
        let mut state = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let Value::Object(result) = arkhub::apply_exchange(
            &mut state,
            self.resources.package.as_deref(),
            decision["now"].as_i64().ok_or_else(exchange_invalid)?,
            &decision["sides"][side],
        )? else {
            return Err(ShardError::internal("奇象交换结果不是对象"));
        };
        let receipt = ExchangeReceipt { id, result };
        self.store
            .as_mut()
            .expect("exchange requires a store")
            .save_player_and_aux_durable(
                uid,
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
