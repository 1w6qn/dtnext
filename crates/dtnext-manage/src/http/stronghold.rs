use super::access::{require_read, require_write};
use super::protocol::{json_ok, only_get, only_post, parse_input, query_param, ApiError};
use super::State;
use crate::backend::Backend;
use bytes::Bytes;
use http_body_util::Full;
use hyper::header::HeaderMap;
use hyper::{Method, Response, StatusCode};

#[allow(clippy::too_many_arguments)]
pub(super) async fn stronghold<B: Backend>(
    state: &State<B>,
    headers: &HeaderMap,
    method: &Method,
    path: &[String],
    query: &str,
    body: &Bytes,
    rid: &str,
) -> Result<Response<Full<Bytes>>, ApiError> {
    use dtnext_ops::stronghold::{valid_key, Close, Command, Error, MAX_ROOMS};
    let command = match path {
        [rooms] if rooms == "rooms" => {
            only_get(method)?;
            require_read(state, headers)?;
            let limit = query_param(query, "limit")
                .map(|s| s.parse::<usize>())
                .transpose()
                .map_err(|_| ApiError::invalid_param("invalid room limit"))?
                .unwrap_or(20);
            let after = query_param(query, "after");
            if !(1..=MAX_ROOMS).contains(&limit)
                || after.as_deref().is_some_and(|key| !valid_key(key))
            {
                return Err(ApiError::invalid_param("invalid room cursor or limit"));
            }
            Command::List { after, limit }
        }
        [category, id] if category == "rooms" || category == "players" => {
            only_get(method)?;
            require_read(state, headers)?;
            if !valid_key(id) {
                return Err(ApiError::invalid_param("invalid room ID or UID"));
            }
            if category == "rooms" {
                Command::Room(id.clone())
            } else {
                Command::Player(id.clone())
            }
        }
        [rooms, id, close] if rooms == "rooms" && close == "close" => {
            only_post(method)?;
            require_write(state, headers)?;
            let edit: Close = parse_input(body, "invalid close request")?;
            if !valid_key(id) || !edit.valid() {
                return Err(ApiError::invalid_param("invalid room ID or close reason"));
            }
            Command::Close {
                id: id.clone(),
                edit,
                request_id: rid.to_owned(),
            }
        }
        _ => return Err(ApiError::not_found("unknown Stronghold admin endpoint")),
    };
    let phase_now = state.ctx.clock.phase_time_seconds();
    let value = state
        .ctx
        .backend
        .stronghold_admin(phase_now, command)
        .await
        .map_err(ApiError::delivery)?
        .map_err(|error| match error {
            Error::Missing => ApiError::not_found("Stronghold room not found"),
            Error::StaleRevision => ApiError::new(
                StatusCode::CONFLICT,
                "ADMIN_STRONGHOLD_STALE_REVISION",
                "room changed; inspect it again",
            ),
            Error::Active => ApiError::new(
                StatusCode::CONFLICT,
                "ADMIN_STRONGHOLD_ACTIVE",
                "room is beyond matchmaking; explicit active-room confirmation is required",
            ),
            Error::Invalid => ApiError::invalid_param("invalid Stronghold admin request"),
            Error::Unavailable => ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ADMIN_STRONGHOLD_UNAVAILABLE",
                "room store unavailable or result uncertain; inspect before retry",
            ),
        })?;
    Ok(json_ok(rid, value))
}
