use super::*;

mod journal;
mod side;

pub(crate) use journal::{ExchangeJournal, SaveReplacement};
use side::PreparedSide;

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ExchangeReceipt {
    id: String,
    result: serde_json::Map<String, Value>,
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
                    let Value::Object(result) =
                        arkhub::apply_exchange(&mut state, package, at, args)?
                    else {
                        return Err(exchange_invalid());
                    };
                    let current = &mut self
                        .players
                        .get_mut(uid)
                        .expect("exchange player prepared")
                        .player;
                    let prepared = PreparedSide::capture(current, &mut state, result.clone())
                        .map_err(anyhow_to_shard)?;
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
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| ShardError::unavailable("奇象交换需要持久化"))?;
        let Some(bytes) = store
            .aux_get(&format!("arkhub:exchange:{uid}"))
            .map_err(anyhow_to_shard)?
        else {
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
        if let Some(receipt) = self
            .exchange_receipt(uid)?
            .filter(|receipt| receipt.id == id)
        {
            journal.applied(&id, uid)?;
            return Ok(Some(receipt));
        }
        if !self.known_player(uid).map_err(anyhow_to_shard)? {
            return Err(ShardError::internal(
                "committed ArkHub exchange has no player baseline",
            ));
        }
        let mut state = self.player_mut(uid).map_err(anyhow_to_shard)?.player.fork();
        decision.install(&mut state).map_err(anyhow_to_shard)?;
        let receipt = ExchangeReceipt {
            id,
            result: decision.result,
        };
        self.store
            .as_mut()
            .expect("exchange requires a store")
            .commit_player_aux_for(
                uid,
                crate::commit::PlayerWrite::joint(0, crate::persist::OP_ARKHUB_EXCHANGE_APPLY),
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

fn valid_exchange_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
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
