pub(super) mod autochess;
pub(super) mod enemy_duel;
pub(super) mod football;
pub(super) mod interlock;
pub(super) mod team_quest;
pub(super) mod invite;
pub(super) mod multiplay;

fn decode_reply<T: serde::de::DeserializeOwned + 'static>(
    result: Option<dtnext_shard::ShardResult>,
    decode_error: Option<&'static str>,
) -> Result<T, crate::server::bindings::PlayerResponse> {
    let reply = super::shard_output(result)?;
    dtnext_json::from_slice(&reply.bytes).map_err(|error| {
        if let Some(message) = decode_error {
            tracing::error!(%error, "{message}");
        }
        super::service_unavailable()
    })
}
