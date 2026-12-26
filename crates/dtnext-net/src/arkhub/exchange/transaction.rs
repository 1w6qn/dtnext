use super::{creature_change, packet, Context, Offer, Packet, CREATURE_ALTER_NOTIFY};
use crate::arkhub::IO_TIMEOUT;
use dtnext_shard::player_ops::arkhub::ArkhubCommand;
use dtnext_shard::{ShardDispatchError, ShardResult};
use serde_json::{json, Value};
use std::io;

pub(super) async fn inspect_pair(
    context: &Context,
    from: &str,
    to: &str,
    outgoing: u64,
    incoming: u64,
) -> Option<(Value, Value)> {
    let source = shard(context, from, "inspect", json!({"outgoing": outgoing})).await?;
    let is_friend = context
        .state
        .social
        .read(|social| social.has_friend(from, to));
    let target = shard(
        context,
        to,
        "inspect",
        json!({
            "outgoing": incoming, "requirePreset": true,
            "incoming": source["creature"], "isFriend": is_friend,
        }),
    )
    .await?;
    Some((source, target))
}

pub(super) async fn settle(context: &Context, offer: &Offer) -> io::Result<bool> {
    let uid = &offer.from;
    let id = &offer.id;
    let identity = json!({"id": id, "from": uid, "to": offer.to});
    if !shard(context, uid, "reserve", identity.clone())
        .await
        .is_some_and(|reply| reply["reserved"] == true)
    {
        return Ok(false);
    }
    if validate(context, offer).await.is_some() && commit(context, uid, identity).await? {
        return Ok(true);
    }
    let _ = shard(context, uid, "abort", json!({"id": id})).await;
    Ok(false)
}

async fn validate(context: &Context, offer: &Offer) -> Option<()> {
    let uid = &offer.from;
    let other = &offer.to;
    let outgoing = offer.from_creature["uniqueId"].as_u64()?;
    let incoming = offer.to_creature["uniqueId"].as_u64()?;
    let (from, to) = inspect_pair(context, uid, other, outgoing, incoming).await?;
    let at = context.clock.server_time_seconds();
    let left =
        json!({"id": offer.id, "at": at, "incoming": to, "outgoing": outgoing, "sourceUid": other});
    let right =
        json!({"id": offer.id, "at": at, "incoming": from, "outgoing": incoming, "sourceUid": uid});
    let (left_valid, right_valid) = tokio::join!(
        shard(context, uid, "validate", left),
        shard(context, other, "validate", right)
    );
    left_valid?;
    right_valid?;
    Some(())
}

async fn commit(context: &Context, uid: &str, args: Value) -> io::Result<bool> {
    match exchange_request(context, uid, "commit", args).await {
        Ok(result) => Ok(result.is_ok()),
        Err(ShardDispatchError::Full | ShardDispatchError::Closed) => Ok(false),
        // 提交可能已经持久化，交由分片恢复。
        Err(error @ ShardDispatchError::ReplyLost) => {
            Err(io::Error::new(io::ErrorKind::BrokenPipe, error))
        }
    }
}

pub(super) async fn apply(context: &Context, uid: &str, id: &str) -> Option<Packet> {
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
    let result = tokio::time::timeout(IO_TIMEOUT, request)
        .await
        .ok()?
        .ok()?
        .ok()?;
    dtnext_json::from_slice(&result.bytes).ok()
}

async fn exchange_request(
    context: &Context,
    uid: &str,
    action: &'static str,
    args: Value,
) -> Result<ShardResult, ShardDispatchError> {
    let command = ArkhubCommand::Exchange { action, args };
    context
        .state
        .router
        .handle_for(uid)
        .try_execute(uid, context.clock.server_time_seconds(), command)
        .await
}
