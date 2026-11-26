use dtnext_rules::{interlock, StandardBattleFinishOutcome};
use serde_json::{json, to_vec};

use super::{anyhow_to_shard, persist, random_battle_id, response};
use super::{InterlockCommand, PlayerWorker, ShardError, ShardResult, ShardWorker};

impl ShardWorker {
    pub(super) fn refresh_interlock(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if interlock::needs_refresh(state, &package, now) {
            self.commit_user_request_checked(uid, now, persist::OP_INTERLOCK, |player, _| {
                interlock::refresh(&mut player.player, &package, now)?;
                Self::tower_bytes(Vec::new())
            })?;
        }
        Ok(())
    }

    pub(super) fn interlock_command(
        &mut self,
        uid: &str,
        now: i64,
        activity_id: &str,
        command: InterlockCommand,
    ) -> ShardResult {
        self.commit_user_request_checked(uid, now, persist::OP_INTERLOCK, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("联锁竞赛内容包不可用"))?;
            let state = &mut player.player;
            let bytes = match command {
                InterlockCommand::Claim { milestone_id } => {
                    let result = interlock::claim(
                        state,
                        package,
                        now,
                        activity_id,
                        milestone_id.as_deref(),
                    )?;
                    let items = to_vec(&result.reward_items).map_err(json_error)?;
                    let encode = if milestone_id.is_some() {
                        response::interlock_milestone_body
                    } else {
                        response::interlock_milestone_batch_body
                    };
                    encode(&items, None, player.take_delta_part().as_bytes())
                }
                InterlockCommand::RefreshSquad { stage_id } => {
                    let trimmed =
                        interlock::refresh_squad(state, package, now, activity_id, &stage_id)?;
                    response::interlock_refresh_squad_body(
                        trimmed,
                        None,
                        player.take_delta_part().as_bytes(),
                    )
                }
                InterlockCommand::SetSquad { stage_id, squad } => {
                    interlock::set_squad(state, package, now, activity_id, &stage_id, &squad)?;
                    response::interlock_set_squad_body(None, player.take_delta_part().as_bytes())
                }
                InterlockCommand::SetDefend {
                    stage_id,
                    is_defend,
                } => {
                    interlock::set_defend(state, package, now, activity_id, &stage_id, is_defend)?;
                    response::interlock_set_defend_body(None, player.take_delta_part().as_bytes())
                }
                InterlockCommand::Start {
                    stage_id,
                    use_special,
                    practice,
                    replay,
                    final_trial,
                } => {
                    let outcome = interlock::start(
                        state,
                        package,
                        now,
                        activity_id,
                        interlock::Start {
                            stage_id: &stage_id,
                            battle_id: &random_battle_id(),
                            use_special,
                            practice,
                            replay,
                            final_trial,
                        },
                    )?;
                    let battle_id = to_vec(&outcome.battle_id).map_err(json_error)?;
                    let encode = if final_trial {
                        response::interlock_final_battle_start_body
                    } else {
                        response::interlock_battle_start_body
                    };
                    encode(
                        outcome.result,
                        &battle_id,
                        outcome.is_ap_protect != 0,
                        outcome.ap_fail_return,
                        outcome.notify_power_score_not_enough_if_failed,
                        outcome.in_ap_protect_period,
                        None,
                        player.take_delta_part().as_bytes(),
                    )
                }
                InterlockCommand::Finish {
                    data,
                    battle_data,
                    final_trial,
                } => {
                    let result = interlock::finish(
                        state,
                        package,
                        now,
                        activity_id,
                        &data,
                        battle_data.as_ref(),
                        final_trial,
                    )?;
                    finish_reply(player, result, final_trial)?
                }
            };
            Self::tower_bytes(bytes)
        })
    }
}

fn finish_reply(
    player: &mut PlayerWorker,
    outcome: StandardBattleFinishOutcome,
    final_trial: bool,
) -> Result<Vec<u8>, ShardError> {
    let rewards = ShardWorker::granted_items_json(&outcome.rewards)?;
    let first = ShardWorker::granted_items_json(&outcome.first_rewards)?;
    let unusual = ShardWorker::granted_items_json(&outcome.unusual_rewards)?;
    let additional = ShardWorker::granted_items_json(&outcome.additional_rewards)?;
    let furniture = ShardWorker::granted_items_json(&outcome.furniture_rewards)?;
    let unlocks = to_vec(&outcome.unlock_stages).map_err(json_error)?;
    let gold_scale = to_vec(&outcome.gold_scale).map_err(json_error)?;
    let exp_scale = to_vec(&outcome.exp_scale).map_err(json_error)?;
    let mut push = ShardWorker::equipment_mission_push(&outcome.equip_missions);
    if !outcome.medals.is_empty() {
        let mut messages: Vec<serde_json::Value> = push
            .as_deref()
            .map(serde_json::from_slice)
            .transpose()
            .map_err(json_error)?
            .unwrap_or_default();
        messages.push(json!({"path": "medalFinish", "payload": {"idList": outcome.medals}}));
        push = Some(to_vec(&messages).map_err(json_error)?);
    }
    let delta = player.take_delta_part();
    if final_trial {
        let drops = to_vec(&outcome.interlock.stages).map_err(json_error)?;
        return Ok(response::interlock_final_battle_finish_body(
            outcome.result,
            outcome.ap_fail_return,
            None,
            &rewards,
            &unusual,
            b"[]",
            &additional,
            b"[]",
            &furniture,
            &gold_scale,
            &exp_scale,
            &first,
            &unlocks,
            b"[]",
            b"[]",
            false,
            None,
            outcome.interlock.basic,
            &drops,
            push.as_deref(),
            delta.as_bytes(),
        ));
    }
    Ok(response::interlock_battle_finish_body(
        outcome.result,
        outcome.ap_fail_return,
        None,
        &rewards,
        &unusual,
        b"[]",
        &additional,
        b"[]",
        &furniture,
        &gold_scale,
        &exp_scale,
        &first,
        &unlocks,
        b"[]",
        b"[]",
        false,
        None,
        push.as_deref(),
        delta.as_bytes(),
    ))
}

fn json_error(error: serde_json::Error) -> ShardError {
    ShardError::internal(error.to_string())
}
