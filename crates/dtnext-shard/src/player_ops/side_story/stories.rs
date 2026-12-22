mod act20side {
    mod social {
        use dtnext_rules::act20side;

        use crate::{anyhow_to_shard, ShardReply, ShardResult, ShardWorker};

        impl ShardWorker {
            pub(crate) fn act20side_exhibition_profile(
                &mut self,
                uid: &str,
                id: &str,
                now: i64,
            ) -> ShardResult {
                let Some(store) = self.store.as_ref() else {
                    return Ok(ShardReply::plain(b"null".to_vec()));
                };
                let Some(package) = self.resources.package.clone() else {
                    return Ok(ShardReply::plain(b"null".to_vec()));
                };
                if !self.players.contains_key(uid)
                    && !store.has_player(uid).map_err(anyhow_to_shard)?
                {
                    return Ok(ShardReply::plain(b"null".to_vec()));
                }
                let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
                let profile =
                    act20side::exhibition_profile(&mut player.player, &package, uid, id, now);
                let bytes = serde_json::to_vec(&profile)?;
                Ok(ShardReply::plain(bytes))
            }
        }
    }

    use super::{Act20SideCommand, Act20SideScope};
    use crate::activities::response_field;
    use crate::reply::required_i64;
    use crate::{persist, response, ShardError};
    use dtnext_rules::act20side;
    use serde_json::Value;

    enum Reply {
        Delta(fn(&[u8]) -> Vec<u8>),
        Field(&'static str, fn(&[u8], &[u8]) -> Vec<u8>),
        Start { retro: bool },
        Finish { retro: bool },
    }

    player_operation! {
        impl Act20SideCommand [Ordinary]
        |worker, uid, now, mut_command| {
            let mut command = mut_command;
            if worker.store.is_none() {
                if let Act20SideCommand::Judge { candidates, .. } = &mut command {
                    candidates.clear();
                }
            }
            worker.commit_package_request(uid, now, persist::OP_ACT20SIDE, "理想城内容包不可用", |player, package| {
                let reply = match &command {
                    Act20SideCommand::BattleCar { .. } => Reply::Delta(response::act20side_battle_car_body),
                    Act20SideCommand::ExhibitionCar { .. } => Reply::Delta(response::act20side_exhibition_car_body),
                    Act20SideCommand::Judge { .. } => Reply::Field("versus", response::act20side_judge_body),
                    Act20SideCommand::Pick { .. } => Reply::Field("items", response::act20side_pick_body),
                    Act20SideCommand::ClaimPacks { .. } => Reply::Field("items", response::act20side_claim_packs_body),
                    Act20SideCommand::Recycle { .. } => Reply::Field("items", response::act20side_recycle_body),
                    Act20SideCommand::CompetitionStart { scope, .. } => Reply::Start {
                        retro: matches!(scope, Act20SideScope::Retro(_)),
                    },
                    Act20SideCommand::CompetitionFinish { scope, .. } => Reply::Finish {
                        retro: matches!(scope, Act20SideScope::Retro(_)),
                    },
                };
                let out = act20side::execute(
                    &mut player.player,
                    package,
                    now,
                    command,
                    rand::random(),
                    uid,
                )?;
                let delta = player.take_delta_part();
                let delta = delta.as_bytes();
                Ok(match reply {
                    Reply::Delta(encode) => encode(delta),
                    Reply::Field(field, encode) => encode(&response_field(&out, "理想城", field)?, delta),
                    Reply::Start { retro } => {
                        let encode = if retro {
                            response::act20side_retro_competition_start_body
                        } else {
                            response::act20side_competition_start_body
                        };
                        let battle_id = response_field(&out, "理想城", "battleId")?;
                        encode(0, &battle_id, 0, false, false, false, delta)
                    }
                    Reply::Finish { retro } => finish_body(&out, delta, retro)?,
                })
            })
        }
    }

    fn finish_body(out: &Value, delta: &[u8], retro: bool) -> Result<Vec<u8>, ShardError> {
        let encode = if retro {
            response::act20side_retro_competition_finish_body
        } else {
            response::act20side_competition_finish_body
        };
        let score = |key: &str| required_i64(out, "理想城", key);
        let is_new = out["isNew"]
            .as_bool()
            .ok_or_else(|| ShardError::internal("理想城响应缺少布尔值 isNew"))?;
        Ok(encode(
            0,
            0,
            b"0",
            b"0",
            b"null",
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
            None,
            score("performance")?,
            score("expression")?,
            score("operation")?,
            score("total")?,
            &response_field(out, "理想城", "level")?,
            is_new,
            delta,
        ))
    }
}

mod act21side {
    use dtnext_rules::act21side::{self, Command};

    use crate::response;

    activity_operation! {
        Act21Side { group_id: String, command: Command }
        [OP_ACT21SIDE, "叙拉古人内容包不可用"] |player, package, uid, now| {
            let group_id = group_id.as_str();
            let delta_body: Option<fn(&[u8]) -> Vec<u8>> = match &command {
                Command::AvgItemCardGain { .. } => {
                    Some(response::siracusa_map_avg_item_card_gain_body)
                }
                Command::AvgOptionSelect { .. } => {
                    Some(response::siracusa_map_avg_option_select_body)
                }
                Command::AvgTaskFinish { .. } => Some(response::siracusa_map_avg_task_finish_body),
                Command::CardSelect { .. } => Some(response::siracusa_map_card_select_body),
                Command::OperaCommentLike { .. } => {
                    Some(response::siracusa_map_opera_comment_like_body)
                }
                Command::TaskRingGainReward { .. } => None,
            };
            let items = act21side::execute(&mut player.player, package, now, group_id, command)?;
            let delta = player.take_delta_part();
            let bytes = if let Some(encode) = delta_body {
                encode(delta.as_bytes())
            } else {
                let items = serde_json::to_vec(&items)?;
                response::siracusa_map_task_ring_gain_reward_body(&items, delta.as_bytes())
            };
            Ok(bytes)
        }
    }
}

mod act36side {
    use dtnext_rules::act36side;

    use crate::response;

    activity_operation! {
        Act36SideClaim { activity_id: String }
        [OP_ACT36SIDE, "泰拉饭内容包不可用"] |player, package, uid, now| {
            let activity_id = activity_id.as_str();
            let reward = act36side::claim(&mut player.player, package, now, activity_id)?;
            let reward = serde_json::to_vec(&reward)?;
            let delta = player.take_delta_part();
            Ok(response::act36side_confirm_dex_nav_reward_body(
                &reward,
                delta.as_bytes(),
            ))
        }
    }
}
