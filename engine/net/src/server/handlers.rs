//! 契约路由的静态分发；各业务模块负责请求与响应。

use super::*;

mod account;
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

mod bindings {
    pub(super) use super::{
        account, challenge_modes, checkin, combat, crisis, event_routes, operators, payments,
        profile, progression, sdk, tower,
    };
    pub(super) use crate::bindings::*;
    pub(super) use crate::server::activities::{
        arcade, battle as activity_battle, exhibition, halfidle, missions as activity_missions,
    };
    pub(super) use crate::server::modes::{boss_rush, rlv2};
    pub(super) use crate::server::modes::sandbox::{v2 as sandbox_v2, v3 as sandbox_v3};
    pub(super) use crate::server::multiplayer::{
        autochess, enemy_duel, football, interlock, invite, multiplay, team_quest,
    };
    pub(super) use crate::server::multiplayer::autochess::verify1 as autochess_verify1;
    pub(super) use crate::server::multiplayer::multiplay::{
        v3 as multiplay_v3, verify2 as multiplay_verify2,
    };
    pub(super) use crate::server::{building, social};
    pub(super) use crate::{arkhub::http as arkhub, gallery};
}

dtnext_contract::define_get_dispatch!(bindings, GetContext, PlayerResponse, bad_request);
dtnext_contract::define_post_dispatch!(bindings, PostContext, Bytes, PlayerResponse, bad_request);
