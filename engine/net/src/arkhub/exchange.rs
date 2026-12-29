mod transaction;

use std::collections::BTreeMap;
use std::io;

use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};

use super::messages::*;
use super::play::{creature_brief, creature_change};
use super::wire::{Frame, ProtoBuilder};
use super::{command, fields, packet, Context, Fields, Packet, Session};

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
    let uid = &session.uid;
    let now = context.clock.server_time_seconds();
    match frame.sub_id {
        GET_ALL_CREATURE_EXCHANGE_INFO_REQ => Ok(vec![list(
            context,
            uid,
            now,
            input.num(1).unwrap_or_default(),
        )]),
        PRESET_CREATURE_EXCHANGE_REQ => Ok(vec![preset(context, uid, &input).await]),
        CREATE_CREATURE_EXCHANGE_REQ => Ok(vec![create(context, session, &input, now).await]),
        ANSWER_CREATURE_EXCHANGE_REQ => answer(context, uid, &input, now).await,
        _ => unreachable!(),
    }
}

fn list(context: &Context, uid: &str, now: i64, kind: u64) -> Packet {
    let gateway = &context.state.arkhub;
    let mut body = ProtoBuilder::new();
    let mut offers = gateway.exchanges.lock().expect("ArkHub exchanges");
    offers.retain(|_, offer| offer.expires_at > now);
    let mut avatars = BTreeMap::new();
    for offer in offers.values().filter(|offer| match kind {
        0 => offer.from == uid,
        1 => offer.to == uid,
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

    packet(GET_ALL_CREATURE_EXCHANGE_INFO_RESP, body)
}

async fn preset(context: &Context, uid: &str, input: &Fields<'_>) -> Packet {
    let result = command(
        context,
        uid,
        "presetCreatureExchange",
        json!({
            "wanting": input.num(1).unwrap_or_default(), "giving": input.num(2).unwrap_or_default(),
        }),
    )
    .await;
    if let Some(result) = result.filter(|result| result["code"] == 100) {
        packet(CREATURE_ALTER_NOTIFY, creature_change(&result))
    } else {
        status(INVALID, None)
    }
}

async fn create(context: &Context, session: &Session, input: &Fields<'_>, now: i64) -> Packet {
    let gateway = &context.state.arkhub;
    let uid = &session.uid;
    let Some(target) = input
        .string(1)
        .filter(|to| *to != uid && in_same_hall(context, uid, to))
        .and_then(|to| gateway.connected_hall_session(to))
    else {
        return status(TARGET_LEFT, None);
    };
    let to = &target.uid;
    let Some((from, to_info)) = transaction::inspect_pair(
        context,
        uid,
        to,
        input.num(2).unwrap_or_default(),
        input.num(3).unwrap_or_default(),
    )
    .await
    else {
        return status(INVALID, None);
    };
    let Some(ttl) = from["ttl"].as_i64() else {
        return status(INVALID, None);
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
        expires_at: now.saturating_add(ttl),
    };
    let response = offer.status(CREATED);
    let notify = offer.status(CREATED);

    let Some(key) = insert_offer(context, offer, now) else {
        return status(INVALID, None);
    };
    if command(context, uid, "recordExchangeRequest", json!({}))
        .await
        .is_none()
    {
        gateway
            .exchanges
            .lock()
            .expect("ArkHub exchanges")
            .remove(&key);
        return status(INVALID, None);
    }
    gateway.notify(to, notify);

    response
}

fn insert_offer(context: &Context, offer: Offer, now: i64) -> Option<(String, String)> {
    let key = (offer.from.clone(), offer.to.clone());
    let gateway = &context.state.arkhub;
    let mut offers = gateway.exchanges.lock().expect("ArkHub exchanges");
    offers.retain(|_, offer| offer.expires_at > now);
    if !in_same_hall(context, &offer.from, &offer.to)
        || offers.len() >= 1024
        || offers.contains_key(&key)
    {
        return None;
    }
    offers.insert(key.clone(), offer);
    Some(key)
}

async fn answer(
    context: &Context,
    uid: &str,
    input: &Fields<'_>,
    now: i64,
) -> io::Result<Vec<Packet>> {
    let gateway = &context.state.arkhub;
    let from = input.string(1).unwrap_or_default();
    let key = (from.to_owned(), uid.to_owned());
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
    let mut output = Vec::new();
    let code = if !accept {
        REJECTED
    } else if !in_same_hall(context, uid, from) {
        SOURCE_LEFT
    } else if transaction::settle(context, &offer).await? {
        let (source, target) = tokio::join!(
            transaction::apply(context, from, &offer.id),
            transaction::apply(context, uid, &offer.id),
        );
        if let Some(change) = source {
            gateway.notify(from, change);
        }
        output.extend(target);
        SUCCESS
    } else {
        INVALID
    };
    gateway.notify(from, offer.status(code));
    output.push(offer.status(code));
    Ok(output)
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
    let gateway = &context.state.arkhub;
    gateway
        .hall_room(from)
        .zip(gateway.hall_room(to))
        .is_some_and(|(a, b)| a.id == b.id)
}
