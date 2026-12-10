use super::*;
use dtnext_contract::handler::ChallengeModes as Handler;
use dtnext_shard::player_ops;
use dtnext_rules::vec_break::Version as VecBreakVersion;
use super::battle_support::resolve_assist_snapshot;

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
        Handler::VecBreakV2GetSeasonRecord => {
            let Some(_req) =
                dtnext_contract::request::VecBreakV2SeasonRecordRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::vec_break::VecBreakSeasonRecord {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RuneBattleStart => {
            let Ok(request) = dtnext_contract::request::RuneStartBattleRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::rune::RuneArchiveBattleStart { request },
            ).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RuneBattleFinish => {
            let Ok(request) = dtnext_contract::request::RuneFinishBattleRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::rune::RuneArchiveBattleFinish { data: request.data },
            ).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakOriginalSetDefend => {
            let Ok(req) = dtnext_contract::request::VecBreakSetDefendRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::vec_break::VecBreakSetDefend {
                    version: VecBreakVersion::Original,
                    activity_id: req.activity_id,
                    stage_id: req.stage_id,
                    squad_slots: req.squad_slots,
                },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakOriginalBattleStart => {
            let Ok(req) = dtnext_contract::request::VecBreakStartBattleRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let assist_char = match resolve_assist_snapshot(&state, &uid, clock.server_time_seconds(), &req.assist_friend).await {
                Ok(assist_char) => assist_char,
                Err(response) => return Ok(response),
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::vec_break::VecBreakOriginalStart {
                    stage_id: req.stage_id,
                    squad: req.squad,
                    assist_char,
                },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakOriginalBattleFinish => {
            let Ok(req) = dtnext_contract::request::VecBreakFinishBattleRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(
                &state,
                &uid,
                clock.server_time_seconds(),
                player_ops::vec_break::VecBreakOriginalFinish {
                    data: req.data,
                    battle_data: req.battle_data,
                },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakV2ChangeBuffList => {
            let Some(req) =
                dtnext_contract::request::VecBreakV2ChangeBuffRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::vec_break::VecBreakChangeBuff {
                activity_id: req.activity_id,
                buff_list: req.buff_list,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakV2SetDefend => {
            let Some(req) = dtnext_contract::request::VecBreakV2SetDefendRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::vec_break::VecBreakSetDefend {
                version: VecBreakVersion::V2,
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad_slots: req.squad_slots,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakV2DefendStart => {
            let Some(req) =
                dtnext_contract::request::VecBreakV2DefendStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::vec_break::VecBreakDefendStart {
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad: req.squad,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakV2DefendFinish => {
            let Ok(req) = dtnext_contract::request::VecBreakV2DefendFinishBattleRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::vec_break::VecBreakDefendFinish {
                data: req.data,
                battle_data: req.battle_data,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakV2BattleStart => {
            let Some(req) =
                dtnext_contract::request::VecBreakV2OffenseStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let assist_char = match resolve_assist_snapshot(&state, &uid, clock.server_time_seconds(), &req.assist_friend).await {
                Ok(assist_char) => assist_char,
                Err(response) => return Ok(response),
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::vec_break::VecBreakOffenseStart {
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad: req.squad,
                assist_char,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakV2BattleFinish => {
            let Some(req) =
                dtnext_contract::request::VecBreakV2OffenseFinishBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::vec_break::VecBreakOffenseFinish {
                data: req.data,
                battle_data: req.battle_data,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RecalRuneBattleStart => {
            let Some(req) =
                dtnext_contract::request::RecalRuneBattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::rune::RecalRuneBattleStart {
                season_id: req.season_id,
                stage_id: req.stage_id,
                runes: req.runes,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RecalRuneBattleFinish => {
            let Some(req) =
                dtnext_contract::request::RecalRuneBattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::rune::RecalRuneBattleFinish { data: req.data },
            )
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RecalRuneGainSeasonReward => {
            let Some(req) =
                dtnext_contract::request::RecalRuneSeasonRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::rune::RecalRuneSeasonReward {
                season_id: req.season_id,
                reward_type: req.reward_type,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
    }
}
