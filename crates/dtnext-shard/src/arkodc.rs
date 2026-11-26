use dtnext_contract::encode::{self, Part};
use dtnext_rules::arkodc;

use super::{persist, response, ArkOdcCommand, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_arkodc(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, persist::OP_ARKODC, |player, package| {
            if let Some(package) = package {
                arkodc::refresh(&mut player.player, package, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn arkodc_command(
        &mut self,
        uid: &str,
        now: i64,
        command: ArkOdcCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_ARKODC, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("旅行小记内容包不可用"))?;
            let state = &mut player.player;
            let bytes = match command {
                ArkOdcCommand::BattleStart {
                    group_id,
                    topic_id,
                    stage_id,
                } => {
                    let id = arkodc::start_battle(
                        state, package, now, uid, &group_id, &topic_id, &stage_id,
                    )?;
                    let id = serde_json::to_vec(&id).map_err(json_error)?;
                    let delta = player.take_delta_part();
                    response::ark_odc_battle_start_body(
                        0,
                        &id,
                        false,
                        0,
                        false,
                        false,
                        delta.as_bytes(),
                    )
                }
                ArkOdcCommand::BattleFinish {
                    data,
                    battle_data,
                    operation_id,
                    actor_id,
                } => {
                    arkodc::finish_battle(
                        state,
                        package,
                        now,
                        &data,
                        &battle_data,
                        &operation_id,
                        &actor_id,
                    )?;
                    let delta = player.take_delta_part();
                    response::ark_odc_battle_finish_body(
                        0,
                        0,
                        b"1.2",
                        b"1.2",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        b"[]",
                        false,
                        delta.as_bytes(),
                    )
                }
                ArkOdcCommand::SavePosition {
                    group_id,
                    topic_id,
                    x,
                    y,
                    z,
                } => {
                    arkodc::save_position(state, package, now, &group_id, &topic_id, [x, y, z])?;
                    let delta = player.take_delta_part();
                    encode::body(&[("playerDataDelta", Part::Delta(delta.as_bytes()))])
                }
                ArkOdcCommand::TriggerInteraction {
                    group_id,
                    topic_id,
                    operation_id,
                    actor_id,
                    avg_id,
                    award_id,
                } => {
                    let items = arkodc::interact(
                        state,
                        package,
                        now,
                        &group_id,
                        &topic_id,
                        &operation_id,
                        &actor_id,
                        avg_id.as_deref(),
                        award_id.as_deref(),
                    )?;
                    let items = serde_json::to_vec(&items).map_err(json_error)?;
                    let delta = player.take_delta_part();
                    response::ark_odc_trigger_interaction_body(&items, delta.as_bytes())
                }
                ArkOdcCommand::Restart { group_id, topic_id } => {
                    arkodc::restart(state, package, now, &group_id, &topic_id)?;
                    let delta = player.take_delta_part();
                    encode::body(&[("playerDataDelta", Part::Delta(delta.as_bytes()))])
                }
            };
            Self::tower_bytes(bytes)
        })
    }
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
