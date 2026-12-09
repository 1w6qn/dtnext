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
        Handler::CrisisGetInfo => {
            let Some(_req) = dtnext_contract::request::CrisisV1GetInfoRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisGetInfo {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisBattleStart => {
            let Some(req) = dtnext_contract::request::CrisisV1BattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return Ok(bad_request());
            };
            // 带 seed 的原生开战先在客户端验签。没有签名服务时不可创建无法结算的凭证。
            if req.seed.is_some() {
                return Ok(service_unavailable());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let used_assist = battle_assist_used(&body);
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisBattleStart {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                rune: req.rune,
                used_assist,
                stage_type,
                start_ts: req.start_ts,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisBattleFinish => {
            let Some(req) =
                dtnext_contract::request::CrisisV1BattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisBattleFinish {
                uid: uid_for_shard,
                now,
                data: req.data.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisChallengeRewardTask => {
            let Some(req) =
                dtnext_contract::request::CrisisV1ChallengeRewardTaskRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisChallengeReward {
                uid: uid_for_shard,
                now,
                season_id: req.season_id.unwrap_or_default(),
                task_id: Some(req.task_id),
                point_id: None,
                claim_all: false,
                stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisChallengeRewardPoint => {
            let Some(req) =
                dtnext_contract::request::CrisisV1ChallengeRewardPointRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Ok(legacy_point) = req.point_id.as_deref().map(str::parse::<i64>).transpose() else {
                return Ok(bad_request());
            };
            let point = match (req.point, legacy_point) {
                (Some(point), Some(legacy)) if point != legacy => return Ok(bad_request()),
                (Some(point), _) | (None, Some(point)) => point,
                (None, None) => return Ok(bad_request()),
            };
            let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisChallengeReward {
                uid: uid_for_shard,
                now,
                season_id: req.season_id.unwrap_or_default(),
                task_id: None,
                point_id: Some(point),
                claim_all: false,
                stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisChallengeRewardAll => {
            let Some(req) =
                dtnext_contract::request::CrisisV1ChallengeRewardAllRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Ok(stage_type) = crisis_v1_stage_type(&req.stage_type) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisChallengeReward {
                uid: uid_for_shard,
                now,
                season_id: req.season_id.unwrap_or_default(),
                task_id: None,
                point_id: None,
                claim_all: true,
                stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisGetGoodList => {
            let Some(_req) =
                dtnext_contract::request::CrisisV1GetGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisGetGoodList {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisBuyGoods => {
            let Some(req) = dtnext_contract::request::CrisisV1BuyGoodsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisBuyGoods {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                count: req.count,
                perm: req.perm,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisGetAllItems => {
            let Some(_req) =
                dtnext_contract::request::CrisisV1GetAllItemsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisGetAllItems {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisUnlockMapRank => {
            let Some(req) =
                dtnext_contract::request::CrisisV1UnlockMapRankRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisUnlockMapRank {
                uid: uid_for_shard,
                now,
                map_id: req.map_id,
                level: req.level,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisUnlockRune => {
            let Some(req) = dtnext_contract::request::CrisisV1UnlockRuneRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let rune_ids = match req.rune_id {
                serde_json::Value::String(id) => vec![id],
                value => {
                    let Ok(ids) = serde_json::from_value::<Vec<String>>(value) else {
                        return Ok(bad_request());
                    };
                    ids
                }
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisUnlockRune {
                uid: uid_for_shard,
                now,
                season_id: req.season_id,
                stage_id: req.stage_id,
                rune_ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2GetInfo => {
            let Some(_req) = dtnext_contract::request::CrisisV2GetInfoRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisV2GetInfo {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2BattleStart => {
            let Some(req) = dtnext_contract::request::CrisisV2BattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let assist = match resolve_assist_snapshot(&state, &uid, &req.assist_friend).await {
                Ok(assist) => assist,
                Err(response) => return Ok(response),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisV2BattleStart {
                uid: uid_for_shard,
                now,
                map_id: req.map_id,
                rune_slots: req.rune_slots,
                squad: req.squad,
                assist,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2BattleFinish => {
            let Some(req) = dtnext_contract::request::CrisisV2BattleFinishRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisV2BattleFinish {
                uid: uid_for_shard, now,
                encrypted: req.data.unwrap_or_default(),
                battle_data: req.battle_data,
                reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2GetSnapshot => {
            let Some(_req) =
                dtnext_contract::request::CrisisV2GetSnapshotRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisV2GetSnapshot {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2GetGoodList => {
            let Some(_req) =
                dtnext_contract::request::CrisisV2GetGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisV2GetGoodList {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2ConfirmMissions => {
            let Some(req) =
                dtnext_contract::request::CrisisV2GetMissionRewardsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CrisisV2ConfirmMissions {
                    uid: uid_for_shard,
                    now,
                    map_id: req.map_id,
                    missions: req.missions,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2BuyGood => {
            let Some(req) = dtnext_contract::request::CrisisV2BuyGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisV2BuyGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                count: req.count,
                perm: req.perm,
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

const CRISIS_V1_PERMANENT_STAGE_TYPE: i64 = 1;

fn crisis_v1_stage_type(value: &serde_json::Value) -> Result<Option<i64>, ()> {
    let kind = match value.as_str() {
        Some("TEMPORARY" | "0") => Some(0),
        Some("PERMANENT" | "1") => Some(1),
        Some("TRAINING" | "2") => Some(2),
        _ if value.is_null() => return Ok(None),
        _ => value.as_i64().filter(|kind| (0..=2).contains(kind)),
    };
    kind.map(Some).ok_or(())
}

/// 从原始请求读取客户端开战 DTO 的继承字段，兼容旧客户端的非空字符串形态。
fn battle_assist_used(body: &[u8]) -> bool {
    let Ok(raw) = dtnext_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    match raw.get("assistFriend") {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}
