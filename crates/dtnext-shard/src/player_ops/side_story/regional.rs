mod act25side {
    use dtnext_rules::act25side::{self, Command};

    use crate::{response, ShardError};

    activity_operation! {
        Act25Side { edition: String, command: Command }
        [OP_ACT25SIDE, "孤星内容包不可用"] |player, package, uid, now| {
            let edition = edition.as_str();
            let encode: fn(act25side::Response, &[u8]) -> Result<Vec<u8>, ShardError> =
                match &command {
                    Command::DailyRefresh => |out, delta| {
                        Ok(response::act25side_daily_refresh_body(
                            out.token_delta,
                            out.reach_recv_max,
                            delta,
                        ))
                    },
                    Command::Harvest => |out, delta| {
                        Ok(response::act25side_harvest_body(
                            &serde_json::to_vec(&out.items)?,
                            &serde_json::to_vec(&out.additional_items)?,
                            delta,
                        ))
                    },
                    Command::Investigate(_) => {
                        |_, delta| Ok(response::act25side_investigate_body(delta))
                    }
                    Command::FinishInvestigation(_) => |out, delta| {
                        Ok(response::act25side_finish_investigation_body(
                            &serde_json::to_vec(&out.items)?,
                            delta,
                        ))
                    },
                };
            let result = act25side::execute(&mut player.player, package, now, edition, command)?;
            encode(result, player.take_delta_part().as_bytes())
        }
    }
}

mod act27side {
    use dtnext_rules::act27side::{self, Action};

    use crate::response;

    activity_operation! {
        Act27Side { activity_id: String, command: Action }
        [OP_ACT27SIDE, "火山旅梦内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let encode: Option<fn(&[u8]) -> Vec<u8>> = match command {
                Action::NextDay => Some(response::act27side_next_day_body),
                Action::Start => Some(response::act27side_sale_start_body),
                Action::InquirePurchase { .. } => Some(response::act27side_inquire_purchase_body),
                Action::Purchase { .. } => Some(response::act27side_purchase_body),
                Action::InquireSell => Some(response::act27side_inquire_sell_body),
                Action::Sell { .. } => Some(response::act27side_sell_body),
                Action::Settle => None,
            };
            let settlement =
                act27side::apply(&mut player.player, package, now, activity_id, command)?;
            let delta = player.take_delta_part();
            let body = if let Some(settlement) = settlement {
                let rewards = serde_json::to_vec(&settlement.rewards)?;
                response::act27side_sale_settle_body(
                    settlement.point_prev,
                    &rewards,
                    delta.as_bytes(),
                )
            } else {
                encode.expect("营业结算必须返回奖励回执")(delta.as_bytes())
            };
            Ok(body)
        }
    }
}

mod act29side {
    use super::Act29SideCommand;
    use dtnext_rules::act29side;

    use crate::response;

    activity_operation! {
        Act29Side { act_id: String, command: Act29SideCommand }
        [OP_ACT29SIDE, "循心觅迹内容包不可用"] |player, package, uid, now| {
            let act_id = act_id.as_str();
            let state = &mut player.player;
            let bytes = match command {
                Act29SideCommand::StartMajorInvest => {
                    act29side::start_major(state, package, now, act_id)?;
                    let delta = player.take_delta_part();
                    response::act29side_start_major_invest_body(delta.as_bytes())
                }
                Act29SideCommand::Synthesise {
                    fragments,
                    orche_id,
                } => {
                    let melody_id = act29side::synthesise(
                        state,
                        package,
                        now,
                        act_id,
                        &fragments,
                        orche_id.as_deref().unwrap_or_default(),
                    )?;
                    let melody_id = serde_json::to_vec(&melody_id)?;
                    let delta = player.take_delta_part();
                    response::act29side_syncthesize_body(&melody_id, delta.as_bytes())
                }
                Act29SideCommand::CommitMelody { melody_id, npc } => {
                    let outcome =
                        act29side::commit_melody(state, package, now, act_id, &melody_id, &npc)?;
                    let items = serde_json::to_vec(&outcome.items)?;
                    let last_major_npc =
                        serde_json::to_vec(&outcome.last_major_npc)?;
                    let daily_answer = outcome
                        .daily_answer
                        .as_ref()
                        .map(serde_json::to_vec)
                        .transpose()?;
                    let answer = outcome
                        .answer
                        .as_ref()
                        .map(serde_json::to_vec)
                        .transpose()?;
                    let delta = player.take_delta_part();
                    response::act29side_commit_melody_body(
                        outcome.is_correct,
                        &items,
                        &last_major_npc,
                        outcome.try_times,
                        outcome.open_rare,
                        daily_answer.as_deref(),
                        answer.as_deref(),
                        delta.as_bytes(),
                    )
                }
            };
            Ok(bytes)
        }
    }
}

mod act45side {
    use dtnext_rules::act45side::{self, Action};

    use crate::{persist, response, ShardError, ShardWorker};

    impl ShardWorker {
        pub(crate) fn refresh_act45side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
            self.refresh_open_activity(
                uid,
                now,
                persist::OP_ACT45SIDE,
                |package, now| act45side::active(package, now, true),
                |state, package, now| {
                    act45side::refresh_for_sync(state, package, now)?;
                    dtnext_rules::mission::refresh_act45side_missions(state, package, now)
                },
            )
        }
    }

    activity_operation! {
        Act45Side { activity_id: String, action: Action }
        [OP_ACT45SIDE, "无忧梦呓活动内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let rewards = act45side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = player.take_delta_part();
            let body = match action {
                Action::ConfirmChar => response::act45side_confirm_char_body(delta.as_bytes()),
                Action::ConfirmMail => response::act45side_confirm_mail_body(
                    &serde_json::to_vec(&rewards)?,
                    delta.as_bytes(),
                ),
            };
            Ok(body)
        }
    }
}
