use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::arkodc::ArkOdcCommand;

pub(crate) async fn ark_odc_battle_start(
    ctx: PostContext<'_>,
    req: request::ArkOdcBattleStartRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(ArkOdcCommand::BattleStart {
            group_id: req.group_id,
            topic_id: req.topic_id,
            stage_id: req.stage_id,
        })
        .await
}

pub(crate) async fn ark_odc_battle_finish(
    ctx: PostContext<'_>,
    req: request::ArkOdcBattleFinishRequest,
) -> PlayerResponse {
    if !req.battle_data.is_object() {
        return bad_request();
    }
    ctx.player()
        .execute(ArkOdcCommand::BattleFinish {
            data: req.data,
            battle_data: req.battle_data,
            operation_id: req.operation_id.unwrap_or_default(),
            actor_id: req.actor_id.unwrap_or_default(),
        })
        .await
}

pub(crate) async fn ark_odc_save_position(
    ctx: PostContext<'_>,
    req: request::ArkOdcTaskSavePositionRequest,
) -> PlayerResponse {
    let (Some(x), Some(y), Some(z)) = (req.x.as_f64(), req.y.as_f64(), req.z.as_f64()) else {
        return bad_request();
    };
    ctx.player()
        .execute(ArkOdcCommand::SavePosition { group_id: req.group_id, topic_id: req.topic_id, x, y, z })
        .await
}

pub(crate) async fn ark_odc_trigger_interaction(
    ctx: PostContext<'_>,
    req: request::ArkOdcTriggerActionRequest,
) -> PlayerResponse {
    ctx.player()
        .execute(ArkOdcCommand::TriggerInteraction {
            group_id: req.group_id,
            topic_id: req.topic_id,
            operation_id: req.operation_id.unwrap_or_default(),
            actor_id: req.actor_id.unwrap_or_default(),
            avg_id: req.avg_id.filter(|id| !id.is_empty()),
            award_id: req.award_id.filter(|id| !id.is_empty()),
        })
        .await
}

pub(crate) async fn ark_odc_restart(
    ctx: PostContext<'_>,
    req: request::ArkOdcTaskRestartRequest,
) -> PlayerResponse {
    ctx.player().execute(ArkOdcCommand::Restart { group_id: req.group_id, topic_id: req.topic_id }).await
}
