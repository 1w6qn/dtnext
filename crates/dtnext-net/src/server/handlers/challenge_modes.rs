use super::*;
use dtnext_rules::vec_break::Version as VecBreakVersion;
use super::battle_support::resolve_assist_snapshot;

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
        Handler::VecBreakV2GetSeasonRecord => {
            let Some(_req) =
                dtnext_contract::request::VecBreakV2SeasonRecordRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakSeasonRecord {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RuneBattleStart => {
            let Ok(request) = dtnext_contract::request::RuneStartBattleRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RuneArchiveBattleStart {
                uid: uid_for_shard,
                now,
                request,
                reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RuneBattleFinish => {
            let Ok(request) = dtnext_contract::request::RuneFinishBattleRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RuneArchiveBattleFinish {
                uid: uid_for_shard,
                now,
                data: request.data,
                reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakOriginalSetDefend => {
            let Ok(req) = dtnext_contract::request::VecBreakSetDefendRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakSetDefend {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                version: VecBreakVersion::Original,
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad_slots: req.squad_slots,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakOriginalBattleStart => {
            let Ok(req) = dtnext_contract::request::VecBreakStartBattleRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let assist_char = match resolve_assist_snapshot(&state, &uid, &req.assist_friend).await {
                Ok(assist_char) => assist_char,
                Err(response) => return Ok(response),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakOriginalStart {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                stage_id: req.stage_id,
                squad: req.squad,
                assist_char,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VecBreakOriginalBattleFinish => {
            let Ok(req) = dtnext_contract::request::VecBreakFinishBattleRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakOriginalFinish {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                data: req.data,
                battle_data: req.battle_data,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakChangeBuff {
                uid: uid_for_shard,
                now,
                activity_id: req.activity_id,
                buff_list: req.buff_list,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakSetDefend {
                uid: uid_for_shard,
                now,
                version: VecBreakVersion::V2,
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad_slots: req.squad_slots,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakDefendStart {
                uid: uid_for_shard,
                now,
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad: req.squad,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakDefendFinish {
                uid: uid_for_shard,
                now,
                data: req.data,
                battle_data: req.battle_data,
                reply,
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
            let assist_char = match resolve_assist_snapshot(&state, &uid, &req.assist_friend).await {
                Ok(assist_char) => assist_char,
                Err(response) => return Ok(response),
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakOffenseStart {
                uid: uid_for_shard,
                now,
                activity_id: req.activity_id,
                stage_id: req.stage_id,
                squad: req.squad,
                assist_char,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakOffenseFinish {
                uid: uid_for_shard,
                now,
                data: req.data,
                battle_data: req.battle_data,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecalRuneBattleStart {
                uid: uid_for_shard,
                now,
                season_id: req.season_id,
                stage_id: req.stage_id,
                runes: req.runes,
                reply,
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecalRuneBattleFinish {
                uid: uid_for_shard,
                now,
                data: req.data,
                reply,
            })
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
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecalRuneSeasonReward {
                uid: uid_for_shard,
                now,
                season_id: req.season_id,
                reward_type: req.reward_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        _ => unreachable!("handler dispatched to the wrong domain"),
    }
}
