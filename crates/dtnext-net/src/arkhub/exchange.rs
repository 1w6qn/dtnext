use std::collections::BTreeMap;
use std::io;

use dtnext_shard::{ArkhubCommand, ShardDispatchError, ShardRequest, ShardResult};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};

use super::messages::*;
use super::play::{creature_brief, creature_change};
use super::wire::{Frame, ProtoBuilder};
use super::{command, fields, packet, Context, Packet, Session, IO_TIMEOUT};

const CREATED: u64 = 200;
const SUCCESS: u64 = 201;
const INVALID: u64 = 301;
const SOURCE_LEFT: u64 = 302;
const TARGET_LEFT: u64 = 303;
const REJECTED: u64 = 401;

pub(super) struct Offer {
    id: String,
    from: String,
    to: String,
    from_creature: Value,
    to_creature: Value,
    from_avatar: Vec<u8>,
    to_avatar: Vec<u8>,
    created_at: i64,
    expires_at: i64,
}

impl Offer {
    fn body(&self) -> ProtoBuilder {
        let mut body = ProtoBuilder::new();
        body.string(1, &self.from)
            .string(2, &self.to)
            .varint(3, self.created_at.max(0) as u64 * 1000)
            .bytes(4, creature_brief(&self.from_creature).as_slice())
            .bytes(5, creature_brief(&self.to_creature).as_slice())
            .varint(6, self.expires_at.max(0) as u64 * 1000);
        body
    }

    fn status(&self, code: u64) -> Packet {
        status(code, Some(self))
    }
}

pub(super) async fn dispatch(
    session: &Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let input = fields(&frame.body)?;
    let gateway = context.state.arkhub();
    let uid = &session.uid;
    let now = context.clock.server_time_seconds();
    match frame.sub_id {
        GET_ALL_CREATURE_EXCHANGE_INFO_REQ => {
            let kind = input.num(1).unwrap_or_default();
            let mut body = ProtoBuilder::new();
            let mut offers = gateway.exchanges.lock().expect("ArkHub exchanges");
            offers.retain(|_, offer| offer.expires_at > now);
            let mut avatars = BTreeMap::new();
            for offer in offers.values().filter(|offer| match kind {
                0 => &offer.from == uid,
                1 => &offer.to == uid,
                _ => false,
            }) {
                body.bytes(1, offer.body().as_slice());
                avatars.insert(&offer.from, &offer.from_avatar);
                avatars.insert(&offer.to, &offer.to_avatar);
            }
            body.varint(2, kind);
            for (uid, avatar) in avatars {
                let mut entry = ProtoBuilder::new();
                entry.string(1, uid).bytes(2, avatar);
                body.bytes(3, entry.as_slice());
            }
            Ok(vec![packet(GET_ALL_CREATURE_EXCHANGE_INFO_RESP, body)])
        }
        PRESET_CREATURE_EXCHANGE_REQ => {
            let result = command(context, uid, "presetCreatureExchange", json!({
                "wanting": input.num(1).unwrap_or_default(), "giving": input.num(2).unwrap_or_default(),
            })).await;
            if let Some(result) = result.filter(|result| result["code"] == 100) {
                Ok(vec![packet(
                    CREATURE_ALTER_NOTIFY,
                    creature_change(&result),
                )])
            } else {
                Ok(vec![status(INVALID, None)])
            }
        }
        CREATE_CREATURE_EXCHANGE_REQ => {
            let Some(target) = input
                .string(1)
                .filter(|to| *to != uid && in_same_hall(context, uid, to))
                .and_then(|to| gateway.connected_hall_session(to))
            else {
                return Ok(vec![status(TARGET_LEFT, None)]);
            };
            let to = &target.uid;
            let outgoing = input.num(2).unwrap_or_default();
            let incoming = input.num(3).unwrap_or_default();
            let Some(from) = shard(context, uid, "inspect", json!({"outgoing": outgoing})).await
            else {
                return Ok(vec![status(INVALID, None)]);
            };
            let Some(to_info) = shard(
                context,
                to,
                "inspect",
                json!({"outgoing": incoming, "requirePreset": true, "incoming": from["creature"], "isFriend": friends(context, uid, to)}),
            )
            .await
            else {
                return Ok(vec![status(INVALID, None)]);
            };
            let offer = Offer {
                id: format!("{:016x}{:016x}", OsRng.next_u64(), OsRng.next_u64()),
                from: uid.clone(),
                to: to.to_owned(),
                from_creature: from["creature"].clone(),
                to_creature: to_info["creature"].clone(),
                from_avatar: session.scene.avatar.clone(),
                to_avatar: target.scene.avatar,
                created_at: now,
                expires_at: now.saturating_add(from["ttl"].as_i64().unwrap_or_default()),
            };
            let key = (uid.clone(), to.to_owned());
            let response = offer.status(CREATED);
            let notify = offer.status(CREATED);
            {
                let mut offers = gateway.exchanges.lock().expect("ArkHub exchanges");
                offers.retain(|_, offer| offer.expires_at > now);
                if !in_same_hall(context, uid, to)
                    || offers.len() >= 1024
                    || offers.contains_key(&key)
                {
                    return Ok(vec![status(INVALID, None)]);
                }
                offers.insert(key.clone(), offer);
            }
            if command(context, uid, "recordExchangeRequest", json!({}))
                .await
                .is_none()
            {
                gateway
                    .exchanges
                    .lock()
                    .expect("ArkHub exchanges")
                    .remove(&key);
                return Ok(vec![status(INVALID, None)]);
            }
            gateway.notify(to, notify);
            Ok(vec![response])
        }
        ANSWER_CREATURE_EXCHANGE_REQ => {
            let from = input.string(1).unwrap_or_default();
            let key = (from.to_owned(), uid.clone());
            let accept = input.num(2) == Some(1);
            let offer = {
                let mut offers = gateway.exchanges.lock().expect("ArkHub exchanges");
                if !offers.get(&key).is_some_and(|offer| {
                    offer.expires_at > now
                        && offer.from_creature["uniqueId"].as_u64() == input.num(3)
                        && (!accept || offer.to_creature["uniqueId"].as_u64() == input.num(4))
                }) {
                    return Ok(vec![status(INVALID, None)]);
                }
                offers.remove(&key).expect("offer was validated")
            };
            let code = if !accept {
                REJECTED
            } else if !in_same_hall(context, uid, from) {
                SOURCE_LEFT
            } else if settle(context, &offer).await? {
                let (source, target) = tokio::join!(
                    apply(context, from, &offer.id),
                    apply(context, uid, &offer.id),
                );
                if let Some(change) = source {
                    gateway.notify(from, change);
                }
                gateway.notify(from, offer.status(SUCCESS));
                let mut output: Vec<_> = target.into_iter().collect();
                output.push(offer.status(SUCCESS));
                return Ok(output);
            } else {
                INVALID
            };
            gateway.notify(from, offer.status(code));
            Ok(vec![offer.status(code)])
        }
        _ => unreachable!(),
    }
}

fn status(code: u64, offer: Option<&Offer>) -> Packet {
    let mut body = ProtoBuilder::new();
    body.varint(1, code);
    if let Some(offer) = offer {
        body.bytes(2, offer.body().as_slice());
    }
    packet(CREATURE_EXCHANGE_STATE_NOTIFY, body)
}

fn in_same_hall(context: &Context, from: &str, to: &str) -> bool {
    let gateway = context.state.arkhub();
    gateway
        .hall_room(from)
        .zip(gateway.hall_room(to))
        .is_some_and(|(a, b)| a.id == b.id)
}

fn friends(context: &Context, from: &str, to: &str) -> bool {
    context
        .state
        .social()
        .read(|social| social.has_friend(from, to))
}

async fn settle(context: &Context, offer: &Offer) -> io::Result<bool> {
    let uid = &offer.from;
    let id = &offer.id;
    let mut identity = json!({"id": id, "from": uid, "to": offer.to});
    if !shard(context, uid, "reserve", identity.clone())
        .await
        .is_some_and(|reply| reply["reserved"] == true)
    {
        return Ok(false);
    }
    if let Some(sides) = validate(context, offer).await {
        identity["sides"] = sides;
        if commit(context, uid, identity).await? {
            return Ok(true);
        }
    }
    let _ = shard(context, uid, "abort", json!({"id": id})).await;
    Ok(false)
}

async fn validate(context: &Context, offer: &Offer) -> Option<Value> {
    let uid = &offer.from;
    let other = &offer.to;
    let outgoing = &offer.from_creature["uniqueId"];
    let incoming = &offer.to_creature["uniqueId"];
    let from = shard(context, uid, "inspect", json!({"outgoing": outgoing})).await?;
    let to = shard(
        context,
        other,
        "inspect",
        json!({"outgoing": incoming, "requirePreset": true, "incoming": from["creature"], "isFriend": friends(context, uid, other)}),
    )
    .await?;
    let left = json!({"incoming": to, "outgoing": outgoing, "sourceUid": other});
    let right = json!({"incoming": from, "outgoing": incoming, "sourceUid": uid});
    let (left_valid, right_valid) = tokio::join!(
        shard(context, uid, "validate", left.clone()),
        shard(context, other, "validate", right.clone())
    );
    left_valid?;
    right_valid?;
    Some(json!([left, right]))
}

async fn commit(context: &Context, uid: &str, args: Value) -> io::Result<bool> {
    match exchange_request(context, uid, "commit", args).await {
        Ok(result) => Ok(result.is_ok()),
        Err(ShardDispatchError::Full | ShardDispatchError::Closed) => Ok(false),
        // The commit may already be durable. Leave recovery to the shard.
        Err(error @ ShardDispatchError::ReplyLost) => Err(io::Error::new(io::ErrorKind::BrokenPipe, error)),
    }
}

async fn apply(context: &Context, uid: &str, id: &str) -> Option<Packet> {
    if let Some(result) = shard(context, uid, "apply", json!({"id": id})).await {
        let body = creature_change(&result);
        if !body.as_slice().is_empty() {
            return Some(packet(CREATURE_ALTER_NOTIFY, body));
        }
    }
    tracing::warn!(
        uid,
        exchange_id = id,
        "ArkHub committed exchange change unavailable"
    );
    None
}

async fn shard(context: &Context, uid: &str, action: &'static str, args: Value) -> Option<Value> {
    let request = exchange_request(context, uid, action, args);
    let result = tokio::time::timeout(IO_TIMEOUT, request).await.ok()?.ok()?.ok()?;
    dtnext_json::from_slice(&result.bytes).ok()
}

async fn exchange_request(
    context: &Context, uid: &str, action: &'static str, args: Value,
) -> Result<ShardResult, ShardDispatchError> {
    context.state.handle_for(uid).try_request(|reply| ShardRequest::Arkhub {
        uid: uid.to_owned(),
        now: context.clock.server_time_seconds(),
        command: ArkhubCommand::Exchange { action, args },
        reply,
    }).await
}
