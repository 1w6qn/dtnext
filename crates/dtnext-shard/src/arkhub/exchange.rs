use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use super::*;

const PREFIX: &str = "exchange:";

pub(crate) struct ExchangeJournal {
    store: dtnext_store::AuxStore,
    pending: Mutex<BTreeMap<String, Exchange>>,
}

struct Exchange {
    players: [String; 2],
    expires: Instant,
    committed: Option<Value>,
    writing: bool,
    applied: BTreeSet<String>,
}

impl ExchangeJournal {
    pub(crate) fn open(path: &Path) -> Result<Self> {
        let store = dtnext_store::AuxStore::open(path, 1024 * 1024)?;
        let mut pending = BTreeMap::new();
        for (key, bytes) in store.aux_scan(PREFIX)? {
            let value: Value = dtnext_json::from_slice(&bytes)?;
            let players = exchange_players(&value)
                .map_err(|_| anyhow::anyhow!("invalid ArkHub exchange {key}"))?;
            pending.insert(
                key[PREFIX.len()..].to_owned(),
                Exchange {
                    players,
                    expires: Instant::now(),
                    committed: Some(value),
                    writing: false,
                    applied: BTreeSet::new(),
                },
            );
        }
        Ok(Self {
            store,
            pending: Mutex::new(pending),
        })
    }

    fn reserve(&self, id: &str, players: [String; 2]) -> bool {
        let mut pending = self.pending.lock().expect("ArkHub exchange journal");
        let now = Instant::now();
        pending.retain(|_, row| row.committed.is_some() || row.writing || row.expires > now);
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
        let mut pending = self.pending.lock().expect("ArkHub exchange journal");
        if pending.get(id).is_some_and(|row| {
            row.committed.is_none() && !row.writing && row.players.iter().any(|player| player == uid)
        }) {
            pending.remove(id);
        }
    }

    pub(in crate::arkhub) fn preparing(&self, uid: &str) -> bool {
        self.pending
            .lock()
            .expect("ArkHub exchange journal")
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
            let mut pending = self.pending.lock().expect("ArkHub exchange journal");
            let row = pending.get_mut(id).filter(|row| {
                row.players == players && row.expires > Instant::now()
                    && row.committed.is_none() && !row.writing
            }).ok_or_else(exchange_invalid)?;
            row.writing = true;
        }
        let saved = self.store.aux_set_durable(&format!("{PREFIX}{id}"), &bytes);
        let mut pending = self.pending.lock().expect("ArkHub exchange journal");
        let row = pending.get_mut(id).expect("exchange writer retains its reservation");
        row.writing = false;
        saved.map_err(anyhow_to_shard)?;
        row.committed = Some(decision);
        Ok(())
    }

    fn decision(&self, uid: &str) -> Option<(String, Value, usize)> {
        self.pending
            .lock()
            .expect("ArkHub exchange journal")
            .iter()
            .find_map(|(id, row)| {
                let player = row.players.iter().position(|player| player == uid)?;
                Some((id.clone(), row.committed.as_ref()?.clone(), player))
            })
    }

    pub(crate) fn players(&self) -> Vec<String> {
        self.pending
            .lock()
            .expect("ArkHub exchange journal")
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
            let mut pending = self.pending.lock().expect("ArkHub exchange journal");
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
        let mut pending = self.pending.lock().expect("ArkHub exchange journal");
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
            .filter(|_| self.store.is_some())
            .ok_or_else(|| ShardError::unavailable("奇象交换需要持久化"))?;
        let id = || {
            args["id"]
                .as_str()
                .filter(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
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
                self.arkhub_recover_exchange(uid, &journal)?;
                let key = format!("arkhub:exchange:{uid}");
                self.store
                    .as_ref()
                    .ok_or_else(exchange_invalid)?
                    .aux_get(&key)
                    .map_err(anyhow_to_shard)?
                    .and_then(|bytes| dtnext_json::from_slice::<Value>(&bytes).ok())
                    .filter(|row| row["id"] == id().unwrap_or_default())
                    .map(|row| row["result"].clone())
                    .unwrap_or(json!({}))
            }
            _ => return Err(exchange_invalid()),
        };
        Self::tower_bytes(encode(&result)?)
    }

    pub(super) fn arkhub_recover_exchange(
        &mut self,
        uid: &str,
        journal: &ExchangeJournal,
    ) -> Result<Option<Value>, ShardError> {
        let Some((id, decision, side)) = journal.decision(uid) else {
            return Ok(None);
        };
        let key = format!("arkhub:exchange:{uid}");
        let marker = self
            .store
            .as_ref()
            .ok_or_else(|| ShardError::unavailable("奇象交换需要持久化"))?
            .aux_get(&key)
            .map_err(anyhow_to_shard)?;
        if marker
            .and_then(|bytes| dtnext_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|row| row["id"] == id)
        {
            journal.applied(&id, uid)?;
            return Ok(None);
        }
        let mut state = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        let result = arkhub::apply_exchange(
            &mut state,
            self.resources.package.as_deref(),
            decision["now"].as_i64().ok_or_else(exchange_invalid)?,
            &decision["sides"][side],
        )?;
        self.store
            .as_mut()
            .expect("exchange requires a store")
            .save_player_and_aux_durable(
                uid,
                &mut state,
                (key, encode(&json!({"id": id, "result": result}))?),
            )
            .map_err(anyhow_to_shard)?;
        self.players
            .get_mut(uid)
            .expect("prepared exchange player")
            .publish_state(state);
        journal.applied(&id, uid)?;
        Ok(Some(result))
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
