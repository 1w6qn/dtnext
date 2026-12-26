use dtnext_contract::request;
use dtnext_rules::arkodc::{ArkOdcBattleFinish, ArkOdcSavePosition};

pub(crate) fn ark_odc_battle_finish(req: request::ArkOdcBattleFinishRequest) -> Option<ArkOdcBattleFinish> {
    req.battle_data.is_object().then(|| ArkOdcBattleFinish {
        data: req.data,
        battle_data: req.battle_data,
        operation_id: req.operation_id.unwrap_or_default(),
        actor_id: req.actor_id.unwrap_or_default(),
    })
}

pub(crate) fn ark_odc_save_position(req: request::ArkOdcTaskSavePositionRequest) -> Option<ArkOdcSavePosition> {
    Some(ArkOdcSavePosition {
        group_id: req.group_id,
        topic_id: req.topic_id,
        position: [req.x.as_f64()?, req.y.as_f64()?, req.z.as_f64()?],
    })
}
