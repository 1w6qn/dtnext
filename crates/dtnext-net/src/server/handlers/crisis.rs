//! 危机合约 V1/V2 的 HTTP 契约适配。

use super::*;
use dtnext_contract::handler::Crisis as Handler;
use dtnext_shard::player_ops;
use super::battle_support::resolve_assist_snapshot;

pub(super) async fn dispatch(handler: Handler, ctx: PostContext<'_>) -> Result<Response<Full<Bytes>>, Infallible> {
    let PostContext { clock, state, uid, body, endpoint, .. } = ctx;
    match handler {
        Handler::CrisisGetInfo => {
            let Some(_req) = dtnext_contract::request::CrisisV1GetInfoRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisGetInfo {}).await;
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
            let used_assist = battle_assist_used(&body);
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisBattleStart {
                stage_id: req.stage_id,
                rune: req.rune,
                used_assist,
                stage_type,
                start_ts: req.start_ts,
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
            let out = send_to_shard(
                &state,
                &uid,
                now,
                player_ops::crisis::CrisisBattleFinish { data: req.data.unwrap_or_default() },
            )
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
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisChallengeReward {
                season_id: req.season_id.unwrap_or_default(),
                task_id: Some(req.task_id),
                point_id: None,
                claim_all: false,
                stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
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
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisChallengeReward {
                season_id: req.season_id.unwrap_or_default(),
                task_id: None,
                point_id: Some(point),
                claim_all: false,
                stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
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
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisChallengeReward {
                season_id: req.season_id.unwrap_or_default(),
                task_id: None,
                point_id: None,
                claim_all: true,
                stage_type: stage_type.unwrap_or(CRISIS_V1_PERMANENT_STAGE_TYPE),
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
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisGetGoodList {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisBuyGoods => {
            let Some(req) = dtnext_contract::request::CrisisV1BuyGoodsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisBuyGoods {
                good_id: req.good_id,
                count: req.count,
                perm: req.perm,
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
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisGetAllItems {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisUnlockMapRank => {
            let Some(req) =
                dtnext_contract::request::CrisisV1UnlockMapRankRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisUnlockMapRank {
                map_id: req.map_id,
                level: req.level,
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
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisUnlockRune {
                season_id: req.season_id,
                stage_id: req.stage_id,
                rune_ids,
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
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisV2GetInfo {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2BattleStart => {
            let Some(req) = dtnext_contract::request::CrisisV2BattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let assist = match resolve_assist_snapshot(&state, &uid, now, &req.assist_friend).await {
                Ok(assist) => assist,
                Err(response) => return Ok(response),
            };
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisV2BattleStart {
                map_id: req.map_id,
                rune_slots: req.rune_slots,
                squad: req.squad,
                assist,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2BattleFinish => {
            let Some(req) = dtnext_contract::request::CrisisV2BattleFinishRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisV2BattleFinish {
                encrypted: req.data.unwrap_or_default(),
                battle_data: req.battle_data,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2GetSnapshot => {
            let Some(_req) =
                dtnext_contract::request::CrisisV2GetSnapshotRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, clock.server_time_seconds(), player_ops::crisis::CrisisV2GetSnapshot {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2GetGoodList => {
            let Some(_req) =
                dtnext_contract::request::CrisisV2GetGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisV2GetGoodList {}).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CrisisV2ConfirmMissions => {
            let Some(req) =
                dtnext_contract::request::CrisisV2GetMissionRewardsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisV2ConfirmMissions {
                map_id: req.map_id,
                missions: req.missions,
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
            let out = send_to_shard(&state, &uid, now, player_ops::crisis::CrisisV2BuyGood {
                good_id: req.good_id,
                count: req.count,
                perm: req.perm,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
    }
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
