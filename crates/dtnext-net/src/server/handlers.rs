//! 契约路由的静态分发；各业务模块负责请求与响应。

use super::*;
use crate::bindings::{self, PlayerContext};
use dtnext_contract::BoundHandler;

pub(super) mod account;
mod base_routes;
mod combat;
mod challenge_modes;
mod crisis;
mod economy;
mod event_routes;
mod expeditions;
mod mail;
mod multiplayer_routes;
mod operators;
mod payments;
mod profile;
mod progression;
mod tower;
pub(super) mod read_routes;
pub(super) mod battle_support;

pub(super) struct PostContext<'a> {
    pub(super) endpoint: &'static dtnext_contract::Endpoint,
    pub(super) path: &'static str,
    pub(super) clock: Clock,
    pub(super) state: Arc<ServerState>,
    pub(super) uid: String,
    pub(super) body: Bytes,
    pub(super) accept_gzip: bool,
    pub(super) content_type: String,
    pub(super) origin: String,
    pub(super) host: &'a str,
    pub(super) external_headers: Option<hyper::HeaderMap>,
    pub(super) pixel_reviewer: bool,
    pub(super) loginout_secret: Option<hyper::header::HeaderValue>,
}

pub(super) async fn dispatch(
    post: PostRoute,
    ctx: PostContext<'_>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    dtnext_contract::dispatch_post!(post, self, ctx)
}

async fn bound(
    binding: BoundHandler,
    ctx: PostContext<'_>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let player = PlayerContext {
        shard: ctx.state.handle_for(&ctx.uid),
        uid: &ctx.uid,
        now: ctx.clock.server_time_seconds(),
        status: ctx.endpoint.status,
    };
    Ok(dtnext_contract::dispatch_bound!(binding, bindings, player, &ctx.body, bad_request))
}
