use crate::bindings::PlayerResponse;
use crate::server::{bad_request, PostContext};
use dtnext_contract::request;
use dtnext_shard::player_ops::arkodc::ArkOdcCommand;

crate::bindings::player_commands! {
    ark_odc_battle_start(request::ArkOdcBattleStartRequest =>
        ArkOdcCommand::BattleStart { group_id, topic_id, stage_id });
    ark_odc_battle_finish(req: request::ArkOdcBattleFinishRequest) prepare {
        if !req.battle_data.is_object() {
            return bad_request();
        }
    } => ArkOdcCommand::BattleFinish {
        data: req.data,
        battle_data: req.battle_data,
        operation_id: req.operation_id.unwrap_or_default(),
        actor_id: req.actor_id.unwrap_or_default(),
    };
    ark_odc_save_position(req: request::ArkOdcTaskSavePositionRequest) prepare {
        let (Some(x), Some(y), Some(z)) = (req.x.as_f64(), req.y.as_f64(), req.z.as_f64()) else {
            return bad_request();
        };
    } => ArkOdcCommand::SavePosition { group_id: req.group_id, topic_id: req.topic_id, x, y, z };
    ark_odc_trigger_interaction(req: request::ArkOdcTriggerActionRequest) =>
        ArkOdcCommand::TriggerInteraction {
            group_id: req.group_id,
            topic_id: req.topic_id,
            operation_id: req.operation_id.unwrap_or_default(),
            actor_id: req.actor_id.unwrap_or_default(),
            avg_id: req.avg_id.filter(|id| !id.is_empty()),
            award_id: req.award_id.filter(|id| !id.is_empty()),
        };
    ark_odc_restart(request::ArkOdcTaskRestartRequest => ArkOdcCommand::Restart { group_id, topic_id });
}
