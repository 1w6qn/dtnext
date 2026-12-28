use dtnext_contract::request;
use dtnext_shard::player_ops::interlock::{Interlock, InterlockCommand};
use serde_json::Value;

use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};

crate::bindings::forward_commands! {
    interlock;
    [Interlock { activity_id, command: InterlockCommand }] {
        milestone as Claim, refresh_squad, set_squad, set_defend,
    }
    [Interlock { activity_id, command: InterlockCommand, milestone_id = None }] {
        milestone_batch as Claim,
    }
    [Interlock { activity_id, command: InterlockCommand, practice = false, replay = false, final_trial = false }] {
        battle_start as Start,
    }
    [Interlock { activity_id, command: InterlockCommand, final_trial = true }] {
        final_battle_start as Start,
    }
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::Act1LockInterlockBattleFinishRequest,
) -> PlayerResponse {
    finish(ctx, req.activity_id, req.data, req.battle_data, false).await
}

pub(crate) async fn final_battle_finish(
    ctx: PostContext<'_>,
    req: request::Act1LockFinalBattleFinishRequest,
) -> PlayerResponse {
    finish(ctx, req.activity_id, req.data, req.battle_data, true).await
}

async fn finish(
    ctx: PostContext<'_>,
    activity_id: String,
    data: Option<String>,
    battle_data: Value,
    final_trial: bool,
) -> PlayerResponse {
    let battle_data = match battle_data {
        Value::Null => None,
        data @ Value::Object(_) => Some(data),
        _ => return bad_request(),
    };
    let command = InterlockCommand::Finish {
        data: data.unwrap_or_default(),
        battle_data,
        final_trial,
    };
    ctx.player()
        .execute(Interlock {
            activity_id,
            command,
        })
        .await
}
