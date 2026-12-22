mod act24side {
    use super::Act24SideCommand;
    use dtnext_rules::act24side;

    use crate::{persist, response, ShardError, ShardWorker};

    impl ShardWorker {
        pub(crate) fn refresh_act24side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
            self.commit_activity_refresh(uid, now, persist::OP_ACT24SIDE, act24side::refresh)
        }
    }

    player_operation! {
        Act24Side { activity_id: String, command: Act24SideCommand } [Ordinary] |worker, uid, now| {
            let id = activity_id.as_str();
            let command = match command {
                Act24SideCommand::BattleStart {
                    stage_id,
                    use_practice_ticket,
                    squad,
                    assist_friend,
                    provider_uid,
                    provider_is_friend,
                    is_replay,
                } => {
                    return worker.quest_battle_start(
                        uid,
                        now,
                        Some(&stage_id),
                        None,
                        use_practice_ticket,
                        &squad,
                        assist_friend.as_deref(),
                        provider_uid.as_deref(),
                        provider_is_friend,
                        None,
                        is_replay,
                        false,
                        None,
                        Some(id),
                        None,
                    )
                }
                Act24SideCommand::BattleFinish { data, battle_data } => {
                    return worker.quest_battle_finish(
                        uid,
                        now,
                        data.as_deref(),
                        Some(id),
                        battle_data.as_ref(),
                        false,
                        false,
                    )
                }
                command => command,
            };
            worker.commit_package_request(uid, now, persist::OP_ACT24SIDE, "狩猎活动内容包不可用", |player, package| {
                let state = &mut player.player;
                let body = match command {
                    Act24SideCommand::Eat { meal } => {
                        let status = act24side::eat(state, package, id, now, &meal)?;
                        response::act24side_eat_body(status, player.take_delta_part().as_bytes())
                    }
                    Act24SideCommand::SetTool { tools } => {
                        act24side::set_tools(state, package, id, now, &tools)?;
                        response::act24side_set_tool_body(player.take_delta_part().as_bytes())
                    }
                    Act24SideCommand::Alchemy { gacha_box, items } => {
                        let seed = crate::training_battle_id(now, uid);
                        let items =
                            act24side::alchemy(state, package, id, now, &gacha_box, &items, &seed)?;
                        let rewards = serde_json::to_vec(&items)?;
                        response::act24side_alchemy_body(&rewards, player.take_delta_part().as_bytes())
                    }
                    Act24SideCommand::GetHuntCollectRewards => {
                        let items = act24side::collect_hunt_rewards(state, package, id, now)?;
                        let rewards = serde_json::to_vec(&items)?;
                        response::act24side_get_hunt_collect_rewards_body(
                            &rewards,
                            player.take_delta_part().as_bytes(),
                        )
                    }
                    Act24SideCommand::BattleStart { .. } | Act24SideCommand::BattleFinish { .. } => {
                        unreachable!()
                    }
                };
                Ok(body)
            })
        }
    }
}

mod act35side {
    use super::Act35SideCommand;
    use dtnext_contract::encode::{self, Part};
    use dtnext_rules::act35side::{self, Action, Outcome};
    use serde_json::json;

    use crate::response;

    activity_operation! {
        Act35Side { activity_id: String, command: Act35SideCommand }
        [OP_ACT35SIDE, "宝石铭刻内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let action = match &command {
                Act35SideCommand::Create { challenge_id } => Action::Create(challenge_id),
                Act35SideCommand::ToBuy => Action::ToBuy,
                Act35SideCommand::RefreshShop => Action::RefreshShop,
                Act35SideCommand::BuyCard { slot } => Action::BuyCard(*slot),
                Act35SideCommand::BuySlot => Action::BuySlot,
                Act35SideCommand::ToProcess => Action::ToProcess,
                Act35SideCommand::Process { cards } => Action::Process(cards),
                Act35SideCommand::NextRound => Action::NextRound,
                Act35SideCommand::Settle => Action::Settle,
            };
            let outcome =
                act35side::apply(&mut player.player, package, now, uid, activity_id, action)?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            let body = match outcome {
                Outcome::Updated => encode::body(&[("playerDataDelta", Part::Delta(delta))]),
                Outcome::Processed {
                    score,
                    task_finished,
                    frames,
                } => response::act35side_process_body(
                    score,
                    task_finished,
                    &serde_json::to_vec(&frames)?,
                    delta,
                ),
                Outcome::Settled(settlement) => {
                    let unlock = (!settlement.unlocked.is_empty()).then(|| json!({
                        "path": "act35sideUnlockChallenge",
                        "payload": {"actId": activity_id, "unlock": settlement.unlocked},
                    }));
                    let push = crate::activities::push::encode(unlock)?;
                    response::act35side_settle_body(
                        &serde_json::to_vec(&settlement.challenge_id)?,
                        settlement.score,
                        settlement.old_round,
                        settlement.new_round,
                        settlement.point_stage,
                        settlement.point_round,
                        settlement.point_before,
                        settlement.point_after,
                        push.as_deref(),
                        delta,
                    )
                }
            };
            Ok(body)
        }
    }
}

mod act46side {
    use super::Act46SideCommand;
    use serde_json::json;

    use crate::response;
    use dtnext_rules::act46side::{self, Action, Outcome};

    activity_operation! {
        impl Act46SideCommand
        [OP_ACT46SIDE, "研发部活动内容包不可用"] |player, package, uid, now, command| {
            let (activity_id, action) = match &command {
                Act46SideCommand::StartGame {
                    activity_id,
                    stage_id,
                } => (activity_id, Action::Start(stage_id)),
                Act46SideCommand::Move { activity_id, index } => (activity_id, Action::Move(*index)),
                Act46SideCommand::Mining { activity_id, index } => (activity_id, Action::Mine(*index)),
                Act46SideCommand::EndRound { activity_id } => (activity_id, Action::EndRound),
                Act46SideCommand::SettleGame { activity_id } => (activity_id, Action::Settle),
            };
            let outcome =
                act46side::apply(&mut player.player, package, now, uid, activity_id, action)?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            let bytes = match outcome {
                Outcome::Started => response::act46side_start_game_body(delta),
                Outcome::Settled(settlement) => {
                    let unlock = settlement.newly_unlocked.map(|stage_id| json!({
                        "path": "act46sideMonoStageUnlock",
                        "payload": {"actId": activity_id, "stageId": stage_id},
                    }));
                    let push = crate::activities::push::encode(unlock)?;
                    response::act46side_settle_game_body(
                        &serde_json::to_vec(&settlement.stage_id)?,
                        &serde_json::to_vec(&settlement.resources)?,
                        settlement.score,
                        settlement.target,
                        settlement.is_high_score,
                        &serde_json::to_vec(&settlement.rewards)?,
                        push.as_deref(),
                        delta,
                    )
                }
                Outcome::Turn(event) => {
                    let encode_event = match action {
                        Action::Move(_) => response::act46side_move_body,
                        Action::Mine(_) => response::act46side_mining_body,
                        Action::EndRound => response::act46side_end_round_body,
                        _ => unreachable!(),
                    };
                    encode_event(
                        event.task_progressed,
                        event.combo,
                        &serde_json::to_vec(&event.before_task_ids)?,
                        delta,
                    )
                }
            };
            Ok(bytes)
        }
    }
}
