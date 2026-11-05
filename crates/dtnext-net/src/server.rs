use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

use dtnext_contract::Handler;
use dtnext_core::{respond, Clock};
use dtnext_shard::{ClueOp, ShardRequest, ShardResult};

use crate::state::ServerState;

/// 启动 HTTP 服务：接受连接并为每个连接起一个 task。
pub async fn serve(
    listener: TcpListener,
    clock: Clock,
    state: Arc<ServerState>,
) -> std::io::Result<()> {
    loop {
        let (stream, peer) = listener.accept().await?;
        let io = TokioIo::new(stream);
        let clock = clock;
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            let service = service_fn(move |req| {
                let state = Arc::clone(&state);
                async move { handle(req, clock, state).await }
            });
            if let Err(err) = hyper::server::conn::http1::Builder::new()
                .keep_alive(true)
                .serve_connection(io, service)
                .await
            {
                tracing::debug!(%peer, error = %err, "connection closed");
            }
        });
    }
}

async fn handle(
    req: Request<Incoming>,
    clock: Clock,
    state: Arc<ServerState>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let method = req.method().clone();
    let path = req.uri().path().to_owned();

    // 路由唯一来源是契约表：path + method 查 endpoint，再按生成的 handler 分发。
    // 未实现（planned）端点与未知路径一样返回 404（与旧行为一致）。
    let Some(endpoint) = contract_endpoint(&method, &path) else {
        return Ok(not_found(&method, &path));
    };
    let Some(handler) = endpoint.handler else {
        return Ok(not_found(&method, &path));
    };

    if method == Method::GET {
        let ts = clock.server_time_seconds();
        return Ok(match handler {
            Handler::ServerTime => json_ok(respond::server_time_body(ts)),
            Handler::ServerTimeAuth => json_ok(respond::server_time_body_auth(ts)),
            _ => not_found(&method, &path),
        });
    }

    if method != Method::POST {
        return Ok(not_found(&method, &path));
    }

    // HTTP/1.1 keep-alive 要求请求体被读完；hyper 1.x 在 body 未消费时会关闭连接，
    // 复用连接的客户端（包括真实游戏客户端）会看到 connection closed 抖动。
    // 因此所有 POST 分支统一先取凭据/压缩偏好，再一次性读完 body，最后鉴权 + 分发。
    let uid = if endpoint.auth {
        authenticate(&req, &state)
    } else {
        None
    };
    let accept_gzip = req
        .headers()
        .get(hyper::header::ACCEPT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .map(|v| v.to_ascii_lowercase().contains("gzip"))
        .unwrap_or(false);
    let body = read_body(req).await;

    let uid = if endpoint.auth {
        match uid {
            Some(uid) => uid,
            None => return Ok(unauthorized()),
        }
    } else {
        String::new()
    };

    match handler {
        Handler::Login => {
            // body 描述与字段提取来自契约（contracts/endpoints.json 的 body 段）。
            let token = dtnext_contract::request::LoginRequest::parse(&body)
                .ok()
                .and_then(|req| req.token)
                .unwrap_or_default();
            Ok(json_ok(state.login_body(&token)))
        }
        Handler::SyncData => {
            let ts = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncData {
                uid: uid_for_shard,
                ts,
                accept_gzip,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SyncStatus => {
            let ts = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncStatus {
                uid: uid_for_shard,
                ts,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SyncPushMessage => {
            let ts = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SyncPushMessage {
                uid: uid_for_shard,
                ts,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuildingSync => {
            let ts = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BuildingSync {
                uid: uid_for_shard,
                ts,
                accept_gzip,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SettleManufacture => {
            let Some(req) = dtnext_contract::request::BuildingSettleManufactRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SettleManufacture {
                uid: uid_for_shard,
                now,
                room_slot_ids: req.room_slot_ids.unwrap_or_default(),
                supplement: req.supplement.unwrap_or(0),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuildRoom => {
            let Some(req) = dtnext_contract::request::BuildingBuildRoomRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BuildRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                room_id: req.room_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeRoom => {
            let Some(req) = dtnext_contract::request::BuildingUpgradeRoomRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                target_level: req.target_level,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CompleteUpgradeRoom => {
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CompleteUpgradeRoom {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            // 参考实现 res.status(202).send(player.delta)：202 + delta（无 ts、不 gzip）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DegradeRoom => {
            let Some(req) = dtnext_contract::request::BuildingDegradeRoomRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DegradeRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeBgm => {
            let Some(req) = dtnext_contract::request::BuildingChangeBGMRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeBgm {
                uid: uid_for_shard,
                now,
                music_id: req.music_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetBuildingAssist => {
            let Some(req) = dtnext_contract::request::BuildingSetAssistRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetBuildingAssist {
                uid: uid_for_shard,
                now,
                slot_type: req.slot_type,
                char_inst_id: req.char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuyLabor => {
            let Some(req) = dtnext_contract::request::BuildingBuyLaborRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BuyLabor {
                uid: uid_for_shard,
                now,
                buy_count: req.buy_count,
                cost_ap: req.cost_ap,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetPrivateDormOwner => {
            let Some(req) =
                dtnext_contract::request::BuildingPayloadSetPrivateDormOwnerRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 参考实现 charInstId ?? charInsId（兼容两种拼写），两者都缺时规则层拒绝 → 200 空 delta。
            let char_inst_id = req.char_inst_id.or(req.char_ins_id);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetPrivateDormOwner {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CleanRoomSlot => {
            let Some(req) = dtnext_contract::request::BuildingCleanRoomRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CleanRoomSlot {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SettleSale => {
            let Some(req) = dtnext_contract::request::BuildingSettleSaleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SettleSale {
                uid: uid_for_shard,
                now,
                room_slot_ids: req.room_slot_id_list.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeliveryOrder => {
            let Some(req) = dtnext_contract::request::BuildingTradingDeliveryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DeliveryOrder {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                order_id: req.order_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeliveryBatchOrder => {
            let Some(req) =
                dtnext_contract::request::BuildingDeliveryBatchOrderRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DeliveryBatchOrder {
                uid: uid_for_shard,
                now,
                slot_list: req.slot_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AccelerateOrder => {
            let Some(req) =
                dtnext_contract::request::BuildingTradingLaborAccelRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AccelerateOrder {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                order_id: req.order_id,
                cost: req.cost,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetDailyClue => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueGetDailyClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::Daily,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SendClue => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueAutoSendClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let op = ClueOp::Send {
                clue_id: req.clue_id.or(req.id).unwrap_or_default(),
                friend_id: req.friend_id.unwrap_or_default(),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SendClueAuto => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueSendClueAutoRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::SendAuto,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReceiveClueToStock => {
            let Some(req) = dtnext_contract::request::BuildingMeetingClueReceiveClueToStockRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 参考实现收 clues 列表；兼容单数 id 拼写的旧客户端。
            let mut clue_ids = req.clues.unwrap_or_default();
            if clue_ids.is_empty() {
                if let Some(id) = req.id {
                    clue_ids.push(id);
                }
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::Receive { clue_ids },
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PutClueToTheBoard => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingCluePutClueToTheBoardRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let op = ClueOp::PutBoard {
                clue_id: req.clue_id.or(req.id).unwrap_or_default(),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PutClueToTheBoardAuto => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueAutoEquipCluesRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::PutBoardAuto,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TakeClueFromBoard => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueTakeClueFromBoardRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::TakeBoard { ty: req.ty },
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeleteOwnClue => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueDeleteOwnClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let op = ClueOp::DeleteOwn {
                clue_id: req.clue_id.or(req.id).unwrap_or_default(),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeleteReceiveClue => {
            let Some(req) = dtnext_contract::request::BuildingMeetingClueDeleteReceiveClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let op = ClueOp::DeleteReceive {
                clue_id: req.clue_id.or(req.id).unwrap_or_default(),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetClueBox => {
            let Some(_req) = dtnext_contract::request::BuildingGetClueBoxRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::Box,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetMeetingroomReward => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetMeetingroomRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::MeetingReward,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GainIntimacy => {
            let Some(req) = dtnext_contract::request::BuildingGainIntimacyRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GainIntimacy {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GainAllIntimacy => {
            let Some(_req) =
                dtnext_contract::request::BuildingGainAllIntimacyRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GainAllIntimacy {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GainAssistIntimacy => {
            let Some(_req) =
                dtnext_contract::request::BuildingGainAssistIntimacyRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GainAssistIntimacy {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmPrivateDormIntimacy => {
            let Some(req) =
                dtnext_contract::request::BuildingPayloadConfirmPrivateDormIntimacyRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out =
                send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmPrivateDormIntimacy {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: req.char_inst_id,
                    reply,
                })
                .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetAssistReport => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetAssistReportRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetAssistReport {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetThumbnailUrl => {
            let Some(_req) = dtnext_contract::request::BuildingGetThumbnailUrlRequest::parse(&body)
                .ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetThumbnailUrl {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeDiyLevel => {
            let Some(_req) =
                dtnext_contract::request::BuildingUpgradeDiyLevelRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeDiyLevel {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeStrategy => {
            let Some(req) =
                dtnext_contract::request::BuildingTradingChangeStrategyRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeStrategy {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                strategy: req.strategy,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeSaleSolution => {
            let Some(req) = dtnext_contract::request::BuildingChangeShopRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeSaleSolution {
                uid: uid_for_shard,
                now,
                slot_id: req.room_slot_id,
                strategy: req.target_formula_id,
                stock_limit: req.solution_count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeleteOrder => {
            let Some(req) =
                dtnext_contract::request::BuildingTradingDeleteOrderRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DeleteOrder {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                order_id: req.order_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::WorkshopDecomposition => {
            let Some(req) =
                dtnext_contract::request::BuildingWorkshopDecompositionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::WorkshopDecomposition {
                uid: uid_for_shard,
                now,
                furni_id: req.furni_id,
                times: req.times,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangePresetName => {
            let Some(req) =
                dtnext_contract::request::BuildingDIYRenamePresetSolutionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let slot_id = req.slot_id.or_else(|| req.solution_id.map(|value| value.to_string()));
            let name = req.name.or(req.preset_name);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangePresetName {
                uid: uid_for_shard,
                now,
                slot_id,
                name,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SaveDiyPresetSolution => {
            let Some(req) =
                dtnext_contract::request::BuildingDIYSavePresetSolutionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SaveDiyPresetSolution {
                uid: uid_for_shard,
                now,
                name: req.name,
                solution_id: req.solution_id,
                solution: req.solution,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeDiySolution => {
            let Some(req) =
                dtnext_contract::request::BuildingDIYChangeDIYSolutionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeDiySolution {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                solution: req.solution,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EditLockQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingSaveDormLockRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let lock_pos = if req.lock_pos.is_null() {
                None
            } else {
                Some(req.lock_pos)
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EditLockQueue {
                uid: uid_for_shard,
                now,
                lock_pos,
                slot_id: req.slot_id,
                locked: req.locked,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AccelerateSolution => {
            let Some(req) =
                dtnext_contract::request::BuildingManufactLaborAccelRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AccelerateSolution {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                cost: req.cost,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeSpecialization => {
            let Some(req) =
                dtnext_contract::request::UpgradeSpecializationRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeSpecialization {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                skill_index: req.skill_index,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CompleteUpgradeSpecialization => {
            let Some(_req) =
                dtnext_contract::request::CompleteUpgradeSpecializationRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CompleteUpgradeSpecialization {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: None,
                    target_skill: None,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::WorkshopSynthesis => {
            let Some(req) =
                dtnext_contract::request::BuildingWorkshopSynthesisRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::WorkshopSynthesis {
                uid: uid_for_shard,
                now,
                formula_id: req.formula_id,
                times: req.times,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AssignChar => {
            let Some(req) = dtnext_contract::request::BuildingAssignCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AssignChar {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                char_inst_ids: req.char_inst_ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BatchChangeWorkChar => {
            let Some(req) =
                dtnext_contract::request::BuildingBatchChangeWorkCharRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BatchChangeWorkChar {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                char_inst_ids: req.char_inst_ids,
                reply,
            })
            .await;
            // 参考实现用 202 Accepted（客户端只读 body）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BatchRestChar => {
            let Some(req) =
                dtnext_contract::request::BuildingBatchChangeRestCharRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BatchRestChar {
                uid: uid_for_shard,
                now,
                char_inst_ids: req.char_inst_ids,
                reply,
            })
            .await;
            // 参考实现返回 200（/building/batchChangeWorkChar 才是 202）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseOnePresetQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingUsePresetQueueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UseOnePresetQueue {
                uid: uid_for_shard,
                now,
                room_slot_id: req.slot_id.unwrap_or_default(),
                reply,
            })
            .await;
            // 参考实现用 202 Accepted（客户端只读 body）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AddPresetQueue => {
            let Some(req) = dtnext_contract::request::BuildingAddPresetQueueRequest::parse(&body)
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AddPresetQueue {
                uid: uid_for_shard,
                now,
                room_slot_id: req.slot_id.unwrap_or_default(),
                char_inst_ids: req.char_inst_ids,
                reply,
            })
            .await;
            // 参考实现 200 + delta（routes.ts:553）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DeletePresetQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingDeletePresetQueueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DeletePresetQueue {
                uid: uid_for_shard,
                now,
                room_slot_id: req.slot_id.unwrap_or_default(),
                index: req.index,
                reply,
            })
            .await;
            // 参考实现 200 + delta（routes.ts:561）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EditPresetQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingEditPresetQueueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EditPresetQueue {
                uid: uid_for_shard,
                now,
                room_slot_id: req.slot_id.unwrap_or_default(),
                index: req.index,
                queue: req.queue,
                reply,
            })
            .await;
            // 参考实现 200 + delta（routes.ts:569）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeManufactureSolution => {
            let Some(req) =
                dtnext_contract::request::BuildingChangeManufactRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeManufactureSolution {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                target_formula_id: req.target_formula_id,
                solution_count: req.solution_count,
                reply,
            })
            .await;
            // 参考实现用 200 + {change, ...delta}。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseItem => {
            let Some(req) = dtnext_contract::request::UseItemRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let (tx, rx) = tokio::sync::oneshot::channel();
            let msg = ShardRequest::UseItem {
                uid: uid.clone(),
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                count: req.count.unwrap_or(0),
                reply: tx,
            };
            if state.handle_for(&uid).send(msg).is_err() {
                return Ok(service_unavailable());
            }
            let out = match rx.await {
                Ok(result) => Some(result),
                Err(_) => None,
            };
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ServerTime | Handler::ServerTimeAuth => Ok(not_found(&method, &path)),
    }
}

/// 从契约表解析 (method, path) → endpoint；只返回已实现端点。
fn contract_endpoint(
    method: &Method,
    path: &str,
) -> Option<&'static dtnext_contract::Endpoint> {
    let contract_method = match *method {
        Method::GET => dtnext_contract::Method::Get,
        Method::POST => dtnext_contract::Method::Post,
        _ => return None,
    };
    dtnext_contract::find_endpoint(contract_method, path).filter(|endpoint| endpoint.implemented)
}

/// 统一的 400 响应体（与旧行为逐字节一致）。
fn bad_request() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::BAD_REQUEST)
}
/// 校验请求凭据并返回玩家 uid。
fn authenticate(req: &Request<Incoming>, state: &ServerState) -> Option<String> {
    state.authenticate(auth_uid(req).as_deref(), auth_secret(req).as_deref())
}

fn auth_uid(req: &Request<Incoming>) -> Option<String> {
    req.headers()
        .get("uid")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

fn auth_secret(req: &Request<Incoming>) -> Option<String> {
    req.headers()
        .get("secret")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
}

/// 投递到 uid 所属分片并等待响应（分片内同步执行；reactor 不阻塞其它连接）。
async fn send_to_shard<F>(state: &ServerState, uid: &str, make: F) -> Option<ShardResult>
where
    F: FnOnce(tokio::sync::oneshot::Sender<ShardResult>) -> ShardRequest,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    if state.handle_for(uid).send(make(tx)).is_err() {
        return None;
    }
    rx.await.ok()
}

/// 统一错误响应：状态码与 body 都来自契约表（contracts/errors.json）。
fn error_response(def: dtnext_contract::errors::ErrorDef) -> Response<Full<Bytes>> {
    json_status(
        StatusCode::from_u16(def.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        def.body.as_bytes().to_vec(),
    )
}

fn service_unavailable() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::SHARD_UNAVAILABLE)
}

fn unauthorized() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::MISSING_SECRET)
}

/// 把分片结果写成 HTTP 响应（成功状态码取自契约表：200 普通 / 202 building 批量端点）。
fn shard_reply(result: Option<ShardResult>, status: u16) -> Response<Full<Bytes>> {
    let success = if status == 202 {
        StatusCode::ACCEPTED
    } else {
        StatusCode::OK
    };
    match result {
        Some(Ok(reply)) => json_encoded_status(success, reply.bytes, reply.gzip),
        Some(Err(err)) => json_status(
            StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            err.body.to_vec(),
        ),
        None => service_unavailable(),
    }
}

/// 指定状态码的按需 gzip JSON 响应。
fn json_encoded_status(status: StatusCode, body: Bytes, gzip: bool) -> Response<Full<Bytes>> {
    let mut builder = Response::builder()
        .status(status)
        .header(hyper::header::CONTENT_TYPE, "application/json; charset=utf-8");
    if gzip {
        builder = builder.header(hyper::header::CONTENT_ENCODING, "gzip");
    }
    builder.body(Full::new(body)).expect("valid response")
}

async fn read_body(req: Request<Incoming>) -> Bytes {
    match req.into_body().collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => Bytes::new(),
    }
}

fn json_ok(body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header(hyper::header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Full::new(Bytes::from(body)))
        .expect("valid response")
}

fn json_status(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(hyper::header::CONTENT_TYPE, "application/json; charset=utf-8")
        .body(Full::new(Bytes::from(body)))
        .expect("valid response")
}

/// 复刻 Express 默认 404（旧实现行为：未匹配方法与路径返回 HTML）。
fn not_found(method: &Method, path: &str) -> Response<Full<Bytes>> {
    let text = format!("Cannot {} {}", method, path);
    let body = format!(
        "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>Error</title>\n</head>\n<body>\n<pre>{}</pre>\n</body>\n</html>\n",
        text
    );
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header(hyper::header::CONTENT_TYPE, "text/html; charset=utf-8")
        .body(Full::new(Bytes::from(body.into_bytes())))
        .expect("valid response")
}
