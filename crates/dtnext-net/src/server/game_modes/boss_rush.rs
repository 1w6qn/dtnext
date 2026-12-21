use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::boss_rush::{BossRush, BossRushCommand};

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    req: request::BossRushStartBattleRequest,
) -> PlayerResponse {
    ctx.execute_with_assist(&req.assist_friend, |assist_friend| BossRush {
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

crate::bindings::player_commands! {
    relic_select(req: request::BossRushRelicSelectRequest) => BossRush {
        activity_id: req.activity_id,
        command: BossRushCommand::SelectRelic { relic_id: req.relic_id },
    };
    relic_upgrade(req: request::BossRushRelicUpgradeRequest) => BossRush {
        activity_id: req.activity_id,
        command: BossRushCommand::UpgradeRelic { relic_id: req.relic_id },
    };
}
