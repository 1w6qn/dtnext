use dtnext_rules::social::Friend;
use dtnext_shard::player_ops::autochess::AutoChessVerify1;
use serde_json::Value;

use super::AssistMode;
use crate::server::bindings::PlayerResponse;
use crate::server::{assist::set_relationship, service_unavailable, PostContext};

crate::server::bindings::json_commands! {
    autochess_verify1 => operation AutoChessVerify1(path);
    handle get_friend_char_assist_list(ctx, req) =>
        AssistMode::Verify1.list(&ctx, &req.act_id, &req.char_id).await;
    handle set_chess_pool_assist(ctx, req) =>
        AssistMode::Verify1.set(&ctx, &req.act_id, &req.assist_chess_id, req.assist_uid).await;
}

pub(super) async fn assist_list(
    ctx: &PostContext<'_>,
    friends: Vec<Friend>,
    query: &Value,
) -> Result<Vec<Value>, PlayerResponse> {
    let mut entries = Vec::new();
    for friend in friends {
        if !ctx.state.autochess_uid_is_valid(&friend.uid) {
            continue;
        }
        let mut candidate = AssistMode::Verify1.candidate(ctx, Some(&friend.uid), query).await?;
        if candidate.is_null() {
            continue;
        }
        let Some(rank) = candidate["rank"].as_i64() else {
            return Err(service_unavailable());
        };
        let Some(entry) = candidate.get_mut("entry").filter(|entry| entry.is_object()) else {
            return Err(service_unavailable());
        };
        set_relationship(entry, friend.alias, true, false);
        entries.push((rank, friend.uid, entry.take()));
    }
    entries.sort_unstable_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    Ok(entries
        .into_iter()
        .take(10)
        .map(|(_, _, entry)| entry)
        .collect())
}
