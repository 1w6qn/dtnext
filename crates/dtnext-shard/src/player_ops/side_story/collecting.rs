mod act12side {
    use super::Act12SideCommand;
    use dtnext_rules::act12side::{self, Outcome};
    use dtnext_rules::item::GrantedItem;
    use serde_json::to_vec;

    use crate::{response, ShardError};

    activity_operation! {
        impl Act12SideCommand
        [OP_ACT12SIDE, "多索雷斯假日内容包不可用"] |player, package, uid, now, command| {
            let claim_all = matches!(
                &command,
                Act12SideCommand::ClaimMilestone {
                    milestone_id: None,
                    ..
                }
            );
            let outcome = act12side::apply(&mut player.player, package, now, command)?;
            let bytes = match outcome {
                Outcome::FirstReward { settles, coin_got } => {
                    response::activity_try_get_charm_first_reward_body(
                        &to_vec(&settles)?,
                        &encode_items(&coin_got)?,
                        player.take_delta_part().as_bytes(),
                    )
                }
                Outcome::Recycle {
                    settles,
                    coin_got,
                    items,
                } => response::activity_recycle_charms_body(
                    &to_vec(&settles)?,
                    &encode_items(&coin_got)?,
                    &encode_items(&items)?,
                    player.take_delta_part().as_bytes(),
                ),
                Outcome::Squad => response::charm_set_squad_body(player.take_delta_part().as_bytes()),
                Outcome::Fog => response::quest_unlock_stage_fog_body(player.take_delta_part().as_bytes()),
                Outcome::Milestone { items, claimed } => {
                    player.milestone_body(claim_all, &claimed, &items, &[])?
                }
            };
            Ok(bytes)
        }
    }

    fn encode_items(items: &[GrantedItem]) -> Result<Vec<u8>, ShardError> {
        let items: Vec<_> = items.iter().map(GrantedItem::to_json).collect();
        to_vec(&items).map_err(ShardError::from)
    }
}

mod act13side {
    use crate::activities::response_field;
    use dtnext_rules::act13side::{self, Action};

    use crate::response;

    enum ResponseShape {
        Delta(fn(&[u8]) -> Vec<u8>),
        Daily,
        Long,
        Group,
    }

    activity_operation! {
        Act13Side { activity_id: String, action: Action }
        [OP_ACT13SIDE, "长夜临光内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let shape = match &action {
                Action::Search { .. } => {
                    ResponseShape::Delta(response::act13side_daily_mission_random_body)
                }
                Action::Accept { .. } => {
                    ResponseShape::Delta(response::act13side_daily_mission_accept_body)
                }
                Action::Cancel { .. } => {
                    ResponseShape::Delta(response::act13side_daily_mission_cancel_body)
                }
                Action::Replace { .. } => {
                    ResponseShape::Delta(response::act13side_daily_mission_replace_body)
                }
                Action::ClearFlag { .. } => ResponseShape::Delta(response::act13side_clear_flag_body),
                Action::CommitDaily { .. } => ResponseShape::Daily,
                Action::CommitLong { .. } => ResponseShape::Long,
                Action::CommitGroup { .. } => ResponseShape::Group,
            };
            let outcome = act13side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = player.take_delta_part();
            let delta = delta.as_bytes();
            let field = |key: &str| response_field(&outcome, "长夜临光", key);
            let bytes = match shape {
                ResponseShape::Delta(encode) => encode(delta),
                ResponseShape::Daily => response::act13side_daily_mission_commit_body(
                    &field("items")?,
                    &field("prestige")?,
                    &field("random")?,
                    delta,
                ),
                ResponseShape::Long => response::act13side_long_mission_commit_body(
                    &field("items")?,
                    &field("prestige")?,
                    delta,
                ),
                ResponseShape::Group => response::act13side_long_mission_commit_batch_body(
                    &field("items")?,
                    &field("prestige")?,
                    &field("each")?,
                    delta,
                ),
            };
            Ok(bytes)
        }
    }
}

mod act17side {
    use super::Act17SideCommand;
    use dtnext_contract::encode::{body, Part};
    use dtnext_rules::act17side;
    use serde_json::json;

    use crate::response;

    activity_operation! {
        Act17Side { group_id: String, command: Act17SideCommand }
        [OP_ACT17SIDE, "愚人号内容包不可用"] |player, package, uid, now| {
            let group_id = group_id.as_str();
            let outcome = act17side::apply(&mut player.player, package, now, group_id, command)?;
            let delta = player.take_delta_part();
            let response = if let Some(items) = outcome.items {
                let items = serde_json::to_vec(&items)?;
                response::deep_sea_treasure_body(&items, delta.as_bytes())
            } else {
                let push = outcome.landmark.map(|landmark| {
                    json!([{"path": "deepSeaLandmark", "payload": {"landmarkId": landmark}}])
                        .to_string()
                });
                body(&[
                    (
                        "pushMessage",
                        Part::OptionalJson(push.as_deref().map(str::as_bytes)),
                    ),
                    ("playerDataDelta", Part::Delta(delta.as_bytes())),
                ])
            };
            Ok(response)
        }
    }
}

mod act42side {
    use super::Act42SideCommand;
    use dtnext_rules::act42side::{self, Action};

    use crate::{response, ShardError};

    activity_operation! {
        Act42Side { activity_id: String, command: Act42SideCommand }
        [OP_ACT42SIDE, "制铳师之夜内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let action = match &command {
                Act42SideCommand::GetDailyRewards => Action::GetDailyRewards,
                Act42SideCommand::GetDailyTrustedItem => Action::GetDailyTrustedItem,
                Act42SideCommand::AcceptTask { task_id } => Action::AcceptTask(task_id),
                Act42SideCommand::ConfirmTask { task_id } => Action::ConfirmTask(task_id),
            };
            let out = act42side::apply(&mut player.player, package, now, activity_id, action)?;
            let delta = if matches!(command, Act42SideCommand::GetDailyTrustedItem) {
                player.take_delta_part_with_forced(&[&[
                    "activity",
                    "TYPE_ACT42SIDE",
                    activity_id,
                    "trustedItem",
                ]])
            } else {
                player.take_delta_part()
            };
            let rewards = serde_json::to_vec(&out.rewards)
                .map_err(|err| ShardError::internal(err.to_string()))?;
            let bytes = match command {
                Act42SideCommand::GetDailyRewards => {
                    response::act42side_get_daily_rewards_body(&rewards, delta.as_bytes())
                }
                Act42SideCommand::GetDailyTrustedItem => {
                    response::act42side_get_daily_trusted_item_body(delta.as_bytes())
                }
                Act42SideCommand::AcceptTask { .. } => {
                    response::act42side_accept_task_body(delta.as_bytes())
                }
                Act42SideCommand::ConfirmTask { .. } => {
                    let push = crate::activities::push::encode(out.push)?;
                    response::act42side_confirm_task_body(
                        &rewards,
                        push.as_deref(),
                        delta.as_bytes(),
                    )
                }
            };
            Ok(bytes)
        }
    }
}

mod act54side {
    use super::Act54SideCommand;
    use dtnext_rules::act54side::{self, Action};

    use crate::{persist, response, ShardError, ShardWorker};

    impl ShardWorker {
        pub(crate) fn refresh_act54side(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
            let resources = self.resources.clone();
            let Some(config) = resources
                .act54side
                .as_ref()
                .filter(|config| config.rewarding(now))
            else {
                return Ok(());
            };
            self.commit_activity_refresh(uid, now, persist::OP_ACT54SIDE, |state, package, now| {
                act54side::refresh_compiled(state, package, now, None, config)
            })
        }
    }

    activity_operation! {
        Act54Side { activity_id: String, command: Act54SideCommand }
        [OP_ACT54SIDE, "今日答案内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let action = match &command {
                Act54SideCommand::Reading { spread_id } => Action::Reading(spread_id),
                Act54SideCommand::GetFinalReward => Action::GetFinalReward,
            };
            let outcome = act54side::apply(
                &mut player.player,
                package,
                now,
                activity_id,
                action,
                rand::random(),
            )?;
            let rewards = serde_json::to_vec(&outcome.rewards)?;
            let push = crate::activities::push::encode(outcome.push)?;
            let delta = player.take_delta_part();
            let response = match command {
                Act54SideCommand::Reading { .. } => {
                    response::act54side_reading_body(&rewards, push.as_deref(), delta.as_bytes())
                }
                Act54SideCommand::GetFinalReward => response::act54side_get_final_reward_body(
                    &rewards,
                    push.as_deref(),
                    delta.as_bytes(),
                ),
            };
            Ok(response)
        }
    }
}

pub(crate) mod act55side {
    use dtnext_rules::act55side::{self, Unlocks};
    use serde_json::{json, Value};

    use crate::response;

    activity_operation! {
        Act55SideSettleGame { activity_id: String, newspaper_id: String, cards: Vec<String> }
        [OP_ACT55SIDE, "战时新闻委员会内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let newspaper_id = newspaper_id.as_str();
            let cards = cards.as_slice();
            let settlement = act55side::settle(
                &mut player.player,
                package,
                now,
                activity_id,
                newspaper_id,
                cards,
            )?;
            let rewards = serde_json::to_vec(&settlement.rewards)?;
            let push = crate::activities::push::encode(unlock_messages(&settlement.unlocks))?;
            let delta = player.take_delta_part();
            Ok(response::act55side_settle_game_body(
                &rewards,
                settlement.score,
                settlement.prev_state,
                settlement.prev_score,
                push.as_deref(),
                delta.as_bytes(),
            ))
        }
    }

    pub(crate) fn unlock_messages(unlocks: &Unlocks) -> impl Iterator<Item = Value> + '_ {
        let id = &unlocks.activity_id;
        let open = unlocks
            .outer
            .then(|| json!({"path": "act55sideOuterOpen", "payload": {"actId": id}}));
        open.into_iter()
            .chain(unlocks.papers.iter().map(move |paper| {
                json!({
                    "path": "act55sideUnlockNewspaper",
                    "payload": {"actId": id, "newspaperId": paper},
                })
            }))
    }
}
