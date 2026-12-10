use crate::bindings::PlayerResponse;
use crate::server::{bad_request, resolve_assist_snapshot, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::boss_rush::{BossRush, BossRushCommand};

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::BossRushStartBattleRequest,
) -> PlayerResponse {
    if !req.own_slots.is_array() {
        return bad_request();
    }
    let assist_friend = match resolve_assist_snapshot(
        &ctx.state,
        &ctx.uid,
        ctx.clock.server_time_seconds(),
        &req.assist_friend,
    )
    .await
    {
        Ok(assist_friend) => assist_friend,
        Err(response) => return response,
    };
    ctx.player()
        .execute(BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::Start {
                stage_id: req.stage_id,
                team_id: req.team_id.unwrap_or_default(),
                own_slots: req.own_slots,
                assist_friend,
            },
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    req: request::BossRushFinishBattleRequest,
) -> PlayerResponse {
    if !req.battle_data.is_object() {
        return bad_request();
    }
    ctx.player()
        .execute(BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::Finish { data: req.data, battle_data: req.battle_data },
        })
        .await
}

pub(crate) async fn relic_select(
    ctx: PostContext<'_>,
    req: request::BossRushRelicSelectRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::SelectRelic { relic_id: req.relic_id },
        })
        .await
}

pub(crate) async fn relic_upgrade(
    ctx: PostContext<'_>,
    req: request::BossRushRelicUpgradeRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(BossRush {
            activity_id: req.activity_id,
            command: BossRushCommand::UpgradeRelic { relic_id: req.relic_id },
        })
        .await
}
