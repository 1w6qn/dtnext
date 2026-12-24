//! 契约路由的静态分发；各业务模块负责请求与响应。

use super::*;
use crate::bindings::{PlayerContext, PlayerResponse};

pub(super) mod account;
mod checkin;
mod profile;
pub(super) mod battle_support;
mod challenge_modes;
mod crisis;
mod tower;
mod combat;
mod event_routes;
mod operators;
mod progression;
mod payments;
mod sdk;

pub(crate) struct GetContext<'a> {
    pub(crate) endpoint: &'static dtnext_contract::Endpoint,
    pub(crate) state: &'a ServerState,
    pub(crate) now: i64,
}

pub(crate) struct PostContext<'a> {
    pub(crate) endpoint: &'static dtnext_contract::Endpoint,
    pub(crate) clock: Clock,
    pub(crate) state: Arc<ServerState>,
    pub(crate) uid: String,
    pub(crate) accept_gzip: bool,
    pub(crate) content_type: String,
    pub(crate) origin: String,
    pub(crate) host: &'a str,
    pub(crate) external_headers: Option<hyper::HeaderMap>,
    pub(crate) pixel_reviewer: bool,
    pub(crate) loginout_secret: Option<hyper::header::HeaderValue>,
}

impl PostContext<'_> {
    pub(crate) fn player(&self) -> PlayerContext<'_> {
        PlayerContext {
            shard: self.state.router.handle_for(&self.uid),
            uid: &self.uid,
            now: self.clock.server_time_seconds(),
            status: self.endpoint.status,
        }
    }
}

mod bindings {
    pub(super) use super::{
        account, challenge_modes, checkin, combat, crisis, event_routes, operators, payments,
        profile, progression, sdk, tower,
    };
    pub(super) use crate::bindings::{
        act25side, act27side, act29side, act35side, act38side, act42side, act44side, act45side,
        act54side, gacha, inventory, mail, recruit, shop, template_shop,
    };
    pub(super) use crate::server::activities::{
        act12d6, act12side, act13side, act17side, act20side, act21side, act24side, act3d0, act42d0,
        act46side, act_dp, arcade, arkodc, fifth_anniv, firework_workshop, halfidle, mainline_bp,
        missions as activity_missions, story_collection_legacy,
    };
    pub(super) use crate::server::game_modes::{boss_rush, rlv2, sandbox_v2, sandbox_v3};
    pub(super) use crate::server::multiplayer::{
        autochess, autochess_verify1, enemy_duel, football, interlock, invite, multiplay,
        multiplay_v3, multiplay_verify2, team_quest,
    };
    pub(super) use crate::server::{building, social};
    pub(super) use crate::{arkhub::http as arkhub, gallery};
}

dtnext_contract::define_get_dispatch!(bindings, GetContext, PlayerResponse, bad_request);
dtnext_contract::define_post_dispatch!(bindings, PostContext, Bytes, PlayerResponse, bad_request);
