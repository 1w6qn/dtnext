use super::*;
use dtnext_contract::handler::Tower as Handler;
use dtnext_shard::player_ops;
use super::battle_support::resolve_tower_assists;

pub(super) async fn dispatch(handler: Handler, ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext {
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
            let out = send_to_shard(&state, &uid, now, player_ops::tower::TowerCreateGame {
                tower: req.tower,
                is_hard: req.is_hard.unwrap_or(false),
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
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::tower::TowerInitGodCard { god_card_id: req.god_card_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerInitGame => {
            let Some(req) = dtnext_contract::request::ClimbTowerInitGameRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::tower::TowerInitGame {
                strategy: req.strategy,
                tactical: req.tactical,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerInitCard => {
            let Some(req) = dtnext_contract::request::ClimbTowerInitSquadRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let resolved_assists = match resolve_tower_assists(&state, &uid, clock.server_time_seconds(), &req.assist).await {
                Ok(assists) => assists,
                Err(response) => return Ok(response),
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::tower::TowerInitCard {
                slots: req.slots,
                assist: req.assist,
                resolved_assists,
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
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::tower::TowerBattleStart { stage_id: req.stage_id },
            )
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
            let out = send_to_shard(&state, &uid, now, player_ops::tower::TowerBattleFinish { data: req.data })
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
            let out = send_to_shard(&state, &uid, now, player_ops::tower::TowerRecruit {
                group_id: req.group_id.unwrap_or_default(),
                char_id: req.char_id.unwrap_or_default(),
                give_up: req.give_up.unwrap_or(false),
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
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::tower::TowerChooseSubGodCard { sub_god_card_id: req.sub_god_card_id },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerSettleGame => {
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::tower::TowerSettleGame {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerLayerReward => {
            let Some(req) =
                dtnext_contract::request::ClimbTowerLayerFirstPassRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::tower::TowerLayerReward {
                tower: req.tower,
                layers: req.layers,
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
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::tower::TowerSeasonMissionAward { mission_ids },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TowerSweepGame => {
            let Some(req) = dtnext_contract::request::ClimbTowerSweepRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let inst_ids = req
                .inst_ids
                .as_array()
                .map(|ids| ids.iter().filter_map(serde_json::Value::as_i64).collect())
                .unwrap_or_default();
            let out = send_to_shard(&state, &uid, now, player_ops::tower::TowerSweepGame {
                tower: req.tower,
                is_hard: req.is_hard,
                item_id: req.item_id,
                inst_ids,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
    }
}
