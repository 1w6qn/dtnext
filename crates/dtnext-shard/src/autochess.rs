use rand::RngCore;
use serde_json::Value;

use super::*;
use dtnext_rules::autochess;

#[path = "autochess/rooms.rs"]
pub(super) mod rooms;

fn encode(value: &Value) -> Result<Vec<u8>, ShardError> {
    serde_json::to_vec(value).map_err(|error| ShardError::internal(error.to_string()))
}

fn assist_season<'a>(
    data: &'a autochess::AutoChessData,
    now: i64,
    args: &Value,
) -> Result<(&'a str, &'a str), RuleError> {
    let (activity, version) = autochess::season::active_version(data, now)?;
    if args["actId"].as_str() != Some(activity) {
        return Err(RuleError::bad_request("卫戍协议序列不可用"));
    }
    Ok((activity, version))
}

impl ShardWorker {
    pub(super) fn refresh_autochess(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        let Some(data) = self.resources.autochess.clone() else {
            return Ok(());
        };
        let Ok((activity, _)) = autochess::season::active_version(&data, now) else {
            return Ok(());
        };
        let rooms = self.resources.autochess_rooms.clone();
        self.commit_user_request_checked(uid, now, persist::OP_AUTOCHESS, |player, package| {
            let package = package.ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
            autochess::season::refresh(&mut player.player, package, &data, now)?;
            if let Some(rooms) = rooms.as_ref() {
                rooms.sync_team(&mut player.player, uid, activity, now)?;
            }
            Self::tower_bytes(Vec::new())
        })?;
        Ok(())
    }

    pub(super) fn autochess_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        let data = self
            .resources
            .autochess
            .clone()
            .ok_or_else(|| ShardError::unavailable("卫戍协议内容目录不可用"))?;
        if action == "assistCandidate" {
            let (activity, version) = assist_season(&data, now, args)?;
            let package = self
                .resources
                .package
                .clone()
                .ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
            if !self.players.contains_key(uid) {
                let known = match self.store.as_ref() {
                    Some(store) => store.has_player(uid).map_err(anyhow_to_shard)?,
                    None => false,
                };
                if !known {
                    return Self::tower_bytes(b"null".to_vec());
                }
            }
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let value = autochess::chess_pool::assist_candidate(
                &mut player.player,
                &package,
                &data,
                activity,
                version,
                uid,
                args,
            )?;
            return Self::tower_bytes(encode(&value)?);
        }
        if action == "getFriendCharAssistList" {
            assist_season(&data, now, args)?;
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            autochess::season::check_entry(&mut player.player)?;
            return Self::tower_bytes(response::auto_chess_get_friend_char_assist_list_body(
                &encode(&args["assistList"])?,
                b"[]",
                dtnext_contract::encode::EMPTY_DELTA,
            ));
        }
        let template_shop = self.resources.template_shop.clone();
        let rooms = self
            .resources
            .autochess_rooms
            .clone()
            .filter(|_| self.store.is_some());
        let battle_id = if action == "startGuideBattle" {
            format!("ac-{uid}-{now}-{:016x}", rand::rngs::OsRng.next_u64())
        } else {
            String::new()
        };
        let mut settled = None;
        let result =
            self.commit_user_request_checked(uid, now, persist::OP_AUTOCHESS, |player, package| {
                let package =
                    package.ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
                let shared = if let Some(rooms) = rooms.as_ref() {
                    rooms.command(&mut player.player, package, &data, uid, now, action, args)?
                } else {
                    if matches!(
                        action,
                        "joinTeam" | "startMatch" | "queryMatch" | "settleLike"
                    ) || (action == "createTeam"
                        && autochess::simulation::cooperative::multi_mode(
                            &data,
                            package,
                            args["activityId"].as_str().unwrap_or_default(),
                            args["modeId"].as_str().unwrap_or_default(),
                            now,
                        ))
                    {
                        return Err(ShardError::unavailable("联合模拟需要可用的卫戍协议状态库"));
                    }
                    None
                };
                let mut value = if let Some(reply) = shared {
                    settled = reply.settled;
                    if action == "socket" {
                        return Self::tower_bytes(encode(&reply.value)?);
                    }
                    reply.value
                } else {
                    match action {
                        "socket" => {
                            let command = args["command"].as_str().ok_or_else(|| {
                                RuleError::bad_request("缺少卫戍协议 Socket 命令")
                            })?;
                            let snapshot = autochess::simulation::socket_command(
                                &mut player.player,
                                package,
                                &data,
                                now,
                                command,
                                args,
                            )?;
                            return Self::tower_bytes(encode(&snapshot)?);
                        }
                        "createTeam" => {
                            let mut random = rand::rngs::OsRng;
                            let identity = autochess::simulation::RunIdentity {
                                seed: random.next_u64(),
                                team_id: format!("ac-team-{:016x}", random.next_u64()),
                                team_token: format!(
                                    "{:016x}{:016x}",
                                    random.next_u64(),
                                    random.next_u64()
                                ),
                                scene_id: format!("ac-scene-{:016x}", random.next_u64()),
                                scene_token: format!(
                                    "{:016x}{:016x}",
                                    random.next_u64(),
                                    random.next_u64()
                                ),
                                battle_id: format!("ac-battle-{:016x}", random.next_u64()),
                            };
                            autochess::simulation::create_team(
                                &mut player.player,
                                package,
                                &data,
                                uid,
                                now,
                                args,
                                identity,
                            )?
                        }
                        "getSceneInfo" | "quitGame" | "multiBattleStart" | "multiBattleFinish"
                        | "settleGame" => autochess::simulation::http_command(
                            &mut player.player,
                            package,
                            &data,
                            now,
                            action,
                            args,
                        )?,
                        "setChessPoolAssist" => {
                            let (activity, version) = assist_season(&data, now, args)?;
                            autochess::season::check_entry(&mut player.player)?;
                            autochess::season::refresh(&mut player.player, package, &data, now)?;
                            autochess::chess_pool::execute(
                                &mut player.player,
                                package,
                                &data,
                                activity,
                                version,
                                action,
                                args,
                            )?
                        }
                        _ => autochess::execute(
                            &mut player.player,
                            package,
                            &data,
                            template_shop.as_deref(),
                            now,
                            action,
                            args,
                            &battle_id,
                        )?,
                    }
                };
                if action == "getGoodList" {
                    return Self::tower_bytes(response::auto_chess_get_good_list_body(
                        &encode(&value["data"])?,
                        value["nextSyncTime"].as_i64().unwrap_or(0),
                    ));
                }
                if action == "syncInfo" {
                    if let (Some(rooms), Some(activity)) = (rooms.as_ref(), args["actId"].as_str())
                    {
                        if let Some(summary) =
                            rooms.sync_team(&mut player.player, uid, activity, now)?
                        {
                            value["battleInfo"] = summary;
                        }
                    }
                } else if matches!(action, "createTeam" | "joinTeam") && value["result"] == 0 {
                    if let Some(activity) = args["activityId"].as_str() {
                        player
                            .player
                            .set_value(
                                &["autochessPerm", "seasons", activity, "team"],
                                value["team"].clone(),
                            )
                            .map_err(anyhow_to_shard)?;
                    }
                }
                let delta = if action == "syncInfo" {
                    player.take_delta_part_with_forced(&[&["autochessPerm"]])
                } else {
                    player.take_delta_part()
                };
                let delta = delta.as_bytes();
                let bytes = match action {
                    "syncInfo" => response::auto_chess_sync_info_body(
                        &encode(&value["changed"])?,
                        &encode(&value["diyChanged"])?,
                        &encode(&value["battleInfo"])?,
                        b"[]",
                        delta,
                    ),
                    "createTeam" => response::auto_chess_create_team_body(
                        value["result"].as_i64().unwrap_or(3),
                        &encode(&value["team"])?,
                        b"[]",
                        delta,
                    ),
                    "joinTeam" => response::auto_chess_join_team_body(
                        value["result"].as_i64().unwrap_or(4),
                        &encode(&value["team"])?,
                        b"[]",
                        delta,
                    ),
                    "startMatch" => response::auto_chess_start_match_body(
                        value["result"].as_i64().unwrap_or(3),
                        b"[]",
                        delta,
                    ),
                    "queryMatch" => response::auto_chess_query_match_body(
                        value["result"].as_i64().unwrap_or(2),
                        &encode(&value["team"])?,
                        b"[]",
                        delta,
                    ),
                    "getSceneInfo" => response::auto_chess_get_scene_info_body(
                        value["result"].as_i64().unwrap_or(6),
                        &encode(&value["sceneId"])?,
                        &encode(&value["address"])?,
                        &encode(&value["token"])?,
                        b"[]",
                        delta,
                    ),
                    "quitGame" => response::auto_chess_quit_game_body(
                        value["result"].as_i64().unwrap_or(6),
                        &encode(&value["battleInfo"])?,
                        b"[]",
                        delta,
                    ),
                    "multiBattleStart" => response::auto_chess_multi_battle_start_body(
                        value["result"].as_i64().unwrap_or(1),
                        &encode(&value["battleId"])?,
                        b"[]",
                        delta,
                    ),
                    "multiBattleFinish" => response::auto_chess_multi_battle_finish_body(
                        value["result"].as_i64().unwrap_or(1),
                        value["apFailReturn"].as_i64().unwrap_or(0),
                        &encode(&value["itemReturn"])?,
                        &encode(&value["rewards"])?,
                        &encode(&value["unusualRewards"])?,
                        &encode(&value["overrideRewards"])?,
                        &encode(&value["additionalRewards"])?,
                        &encode(&value["diamondMaterialRewards"])?,
                        &encode(&value["furnitureRewards"])?,
                        b"[]",
                        delta,
                    ),
                    "settleGame" => response::auto_chess_settle_game_body(
                        value["result"].as_i64().unwrap_or(6),
                        &encode(&value["gameSettleData"])?,
                        b"[]",
                        delta,
                    ),
                    "settleLike" => response::auto_chess_settle_like_body(b"[]", delta),
                    "setChessPoolDeploy" => {
                        response::auto_chess_set_chess_pool_deploy_body(b"[]", delta)
                    }
                    "setChessPoolDiyChar" => {
                        response::auto_chess_set_chess_pool_diy_char_body(b"[]", delta)
                    }
                    "setChessPoolAssist" => {
                        response::auto_chess_set_chess_pool_assist_body(b"[]", delta)
                    }
                    "removeChessPoolChar" => {
                        response::auto_chess_remove_chess_pool_char_body(b"[]", delta)
                    }
                    "chooseSkin" => response::auto_chess_choose_skin_body(b"[]", delta),
                    "chooseSkinVoice" => response::auto_chess_choose_skin_voice_body(b"[]", delta),
                    "buyGood" => response::auto_chess_buy_good_body(
                        &encode(&value["itemList"])?,
                        b"[]",
                        delta,
                    ),
                    "recvAccumulativePrize" => response::auto_chess_recv_accumulative_prize_body(
                        &encode(&value["itemList"])?,
                        b"[]",
                        delta,
                    ),
                    "startGuideBattle" => response::auto_chess_start_guide_battle_body(
                        value["result"].as_i64().unwrap_or(1),
                        &encode(&value["battleId"])?,
                        b"[]",
                        delta,
                    ),
                    "finishGuideBattle" => response::auto_chess_finish_guide_battle_body(
                        value["result"].as_i64().unwrap_or(1),
                        value["apFailReturn"].as_i64().unwrap_or(0),
                        &encode(&value["itemReturn"])?,
                        &encode(&value["rewards"])?,
                        &encode(&value["unusualRewards"])?,
                        &encode(&value["overrideRewards"])?,
                        &encode(&value["additionalRewards"])?,
                        &encode(&value["diamondMaterialRewards"])?,
                        &encode(&value["furnitureRewards"])?,
                        b"[]",
                        delta,
                    ),
                    _ => return Err(RuleError::bad_request("无效的卫戍协议命令").into()),
                };
                Self::tower_bytes(bytes)
            });
        if result.is_ok() {
            if let (Some(rooms), Some(id)) = (rooms.as_ref(), settled.as_deref()) {
                if let Err(error) = rooms.acknowledge(uid, id, now) {
                    tracing::warn!(
                        uid,
                        room = id,
                        status = error.status,
                        "AutoChess settlement acknowledgement deferred"
                    );
                }
            }
        }
        result
    }
}
