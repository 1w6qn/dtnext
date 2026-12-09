use super::*;
use super::battle_support::resolve_tower_assists;

pub(super) async fn dispatch(ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
        handler,
        clock,
        state,
        uid,
        body,
        endpoint,
        ..
    } = ctx;
    match handler {
        Handler::TowerCreateGame => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerCreateGameRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerCreateGame {
                uid: uid_for_shard,
                now,
                tower: req.tower,
                is_hard: req.is_hard.unwrap_or(false),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerInitGodCard => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerInitGodCardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerInitGodCard {
                uid: uid_for_shard,
                now,
                god_card_id: req.god_card_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerInitGame => {
            let Some(req) = dtnext_contract::request::ClimbTowerInitGameRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerInitGame {
                uid: uid_for_shard,
                now,
                strategy: req.strategy,
                tactical: req.tactical,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerInitCard => {
            let Some(req) = dtnext_contract::request::ClimbTowerInitSquadRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let resolved_assists = match resolve_tower_assists(&state, &uid, &req.assist).await {
                Ok(assists) => assists,
                Err(response) => return Ok(response),
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerInitCard {
                uid: uid_for_shard,
                now,
                slots: req.slots,
                assist: req.assist,
                resolved_assists,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerBattleStart => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerBattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerBattleStart {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerBattleFinish => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerBattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerBattleFinish {
                uid: uid_for_shard,
                now,
                data: req.data,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerHalftimeRecruit => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerHalftimeRecruitRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerRecruit {
                uid: uid_for_shard,
                now,
                group_id: req.group_id.unwrap_or_default(),
                char_id: req.char_id.unwrap_or_default(),
                give_up: req.give_up.unwrap_or(false),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerRecruteSubGodCard => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerRecruitSubGodCardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerChooseSubGodCard {
                uid: uid_for_shard,
                now,
                sub_god_card_id: req.sub_god_card_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerSettleGame => {
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerSettleGame {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerLayerReward => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerLayerFirstPassRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerLayerReward {
                uid: uid_for_shard,
                now,
                tower: req.tower,
                layers: req.layers,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerSeasonMissonsAward => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerSeasonMissionAwardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let mission_ids: Vec<String> = req
                .mission_ids
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::TowerSeasonMissionAward {
                    uid: uid_for_shard,
                    now,
                    mission_ids,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerSweepGame => {
            let Some(req) = dtnext_contract::request::ClimbTowerSweepRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let inst_ids = req
                .inst_ids
                .as_array()
                .map(|ids| ids.iter().filter_map(serde_json::Value::as_i64).collect())
                .unwrap_or_default();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerSweepGame {
                uid: uid_for_shard,
                now,
                tower: req.tower,
                is_hard: req.is_hard,
                item_id: req.item_id,
                inst_ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
