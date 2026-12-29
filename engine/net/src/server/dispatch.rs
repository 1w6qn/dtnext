//! 契约路由的静态分发；各业务模块负责请求与响应。

use super::*;

mod bindings {
    pub(super) use crate::gateway::arkhub::http as arkhub;
    pub(super) use crate::server::bindings::*;
    pub(super) use crate::server::{account, building, combat, mail, progression, social};
    pub(super) use crate::server::account::{operators, profile, sdk};
    pub(super) use crate::server::activities::{
        april_fool, arcade, battle as activity_battle, checkin, events as event_routes,
        exhibition, halfidle, missions as activity_missions,
    };
    pub(super) use crate::server::economy::{gacha, inventory, payments, recruit, shop};
    pub(super) use crate::server::economy::shop::template as template_shop;
    pub(super) use crate::server::modes::{boss_rush, challenge as challenge_modes, crisis, rlv2, tower};
    pub(super) use crate::server::modes::sandbox::{v2 as sandbox_v2, v3 as sandbox_v3};
    pub(super) use crate::server::multiplayer::{
        autochess, enemy_duel, football, interlock, invite, multiplay, team_quest,
    };
    pub(super) use crate::server::multiplayer::autochess::verify1 as autochess_verify1;
    pub(super) use crate::server::multiplayer::multiplay::{
        v3 as multiplay_v3, verify2 as multiplay_verify2,
    };
    pub(super) use crate::server::progression::gallery;
}

dtnext_contract::define_get_dispatch!(bindings, GetContext, PlayerResponse, bad_request);
dtnext_contract::define_post_dispatch!(bindings, PostContext, Bytes, PlayerResponse, bad_request);
