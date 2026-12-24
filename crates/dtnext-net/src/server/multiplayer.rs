pub(super) mod autochess;
pub(super) mod autochess_verify1;
pub(super) mod enemy_duel;
pub(super) mod football;
pub(super) mod interlock;
pub(super) mod team_quest;
pub(super) mod invite;
pub(super) mod multiplay;
pub(super) mod multiplay_v3;
pub(super) mod multiplay_verify2;
mod lobby;

fn decode_reply<T: serde::de::DeserializeOwned + 'static>(
    result: Option<dtnext_shard::ShardResult>,
    decode_error: Option<&'static str>,
) -> Result<T, crate::bindings::PlayerResponse> {
    let Some(Ok(reply)) = result else {
        return Err(super::shard_reply(result, 200));
    };
    dtnext_json::from_slice(&reply.bytes).map_err(|error| {
        if let Some(message) = decode_error {
            tracing::error!(%error, "{message}");
        }
        super::service_unavailable()
    })
}
