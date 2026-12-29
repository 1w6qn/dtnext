use super::lobby::{Lobby::Verify2, Request};
use dtnext_rules::multiplay_verify2::Action;
use dtnext_shard::player_ops::multiplay::MultiplayVerify2;

use crate::server::bindings::PlayerResponse;
use crate::server::PostContext;

super::lobby::lobby_commands! {
    multiplay_verify2 => Verify2(MultiplayVerify2);
    handle battle_finish(ctx, req) => {
        let player = ctx.player();
        let args = Verify2.finish_args(&ctx, &req.activity_id);
        player.execute(MultiplayVerify2 { action: Action::BattleFinish, args }).await
    };
}
