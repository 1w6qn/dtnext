use super::{AdminRequest, Reply};
use crate::backend::Backend;
use crate::http::protocol::{parse_input, ApiError};
use dtnext_ops::stronghold::{valid_key, Close, Command, MAX_ROOMS};
use std::borrow::Cow;

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) async fn stronghold(&self, path: &[Cow<'_, str>], body: &[u8]) -> Reply {
        let command = match path {
            [rooms] if rooms == "rooms" => {
                self.authorize_read()?;
                let limit = self
                    .query
                    .parse("limit", "invalid room limit")?
                    .unwrap_or(20);
                let after = self.query.get("after");
                if !(1..=MAX_ROOMS).contains(&limit) || after.is_some_and(|key| !valid_key(key)) {
                    return Err(ApiError::invalid_param("invalid room cursor or limit"));
                }
                Command::List {
                    after: after.map(str::to_owned),
                    limit,
                }
            }
            [category, id] if category == "rooms" || category == "players" => {
                self.authorize_read()?;
                if !valid_key(id) {
                    return Err(ApiError::invalid_param("invalid room ID or UID"));
                }
                if category == "rooms" {
                    Command::Room(id.to_string())
                } else {
                    Command::Player(id.to_string())
                }
            }
            [rooms, id, close] if rooms == "rooms" && close == "close" => {
                self.authorize_write()?;
                let edit: Close = parse_input(body, "invalid close request")?;
                if !valid_key(id) || !edit.valid() {
                    return Err(ApiError::invalid_param("invalid room ID or close reason"));
                }
                Command::Close {
                    id: id.to_string(),
                    edit,
                    request_id: self.rid.to_owned(),
                }
            }
            _ => return Err(ApiError::not_found("unknown Stronghold admin endpoint")),
        };
        let ctx = &self.state.ctx;
        self.receipt(
            ctx.backend
                .stronghold_admin(ctx.clock.phase_time_seconds(), command)
                .await,
        )
    }
}
