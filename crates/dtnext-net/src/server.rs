use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::{Body as HttpBody, Incoming};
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

/// 请求入口：先记抓包草稿，路由完成后回填状态码/耗时/响应体。
async fn handle(
    req: Request<Incoming>,
    clock: Clock,
    state: Arc<ServerState>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let started = std::time::Instant::now();
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or("").to_owned();
    let header_uid = req
        .headers()
        .get("uid")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let user_agent = req
        .headers()
        .get(hyper::header::USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.to_string());
    let mut draft = state
        .capture()
        .begin(method.as_str(), &path, &query, header_uid, user_agent);
    let resp = handle_inner(req, clock, Arc::clone(&state), &mut draft)
        .await
        .unwrap_or_else(|never| match never {});
    let status = resp.status().as_u16();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    let (resp_bytes, captured_small) = match HttpBody::size_hint(resp.body()).exact() {
        Some(size) => (size as usize, size <= state.capture().body_limit() as u64),
        None => (0usize, false),
    };
    if !captured_small {
        // 大包/未知长度只记大小，避免把 syncData 级别的响应每次复制一份。
        state
            .capture()
            .finish(draft, status, resp_bytes, None, elapsed_ms);
        return Ok(resp);
    }
    let (parts, body) = resp.into_parts();
    let bytes = match body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => Bytes::new(),
    };
    state
        .capture()
        .finish(draft, status, bytes.len(), Some(&bytes), elapsed_ms);
    Ok(Response::from_parts(parts, Full::new(bytes)))
}

async fn handle_inner(
    req: Request<Incoming>,
    clock: Clock,
    state: Arc<ServerState>,
    draft: &mut crate::capture::CaptureDraft,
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
            Handler::GalleryThumbnail => {
                let Some((uid, leaf_id, version)) = crate::gallery::query(req.uri().query().unwrap_or_default()) else { return Ok(bad_request()); };
                let lookup_uid = uid.clone();
                let out = send_to_shard(&state, &uid, |reply| ShardRequest::GalleryThumbnail { uid: lookup_uid, leaf_id, version, reply }).await;
                match out {
                    Some(Ok(reply)) => match crate::gallery::decode_image(&reply.bytes) {
                        Some(bytes) => Response::builder().status(StatusCode::OK)
                            .header(hyper::header::CONTENT_TYPE, "image/jpeg")
                            .header(hyper::header::CACHE_CONTROL, "public, max-age=31536000, immutable")
                            .header("X-Content-Type-Options", "nosniff")
                            .body(Full::new(Bytes::from(bytes))).expect("valid gallery image"),
                        None => not_found(&method, &path),
                    },
                    out => shard_reply(out, 200),
                }
            }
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
    let content_type = req.headers().get(hyper::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let origin = req.headers().get(hyper::header::HOST).and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<http::uri::Authority>().ok()).filter(|v| !v.as_str().contains('@'))
        .map(|authority| format!("{}://{authority}", req.uri().scheme_str().unwrap_or("http"))).unwrap_or_default();
    let body = if path.starts_with("/gallery/") {
        match http_body_util::Limited::new(req.into_body(), crate::gallery::BODY_LIMIT).collect().await {
            Ok(body) => body.to_bytes(), Err(_) => return Ok(bad_request()),
        }
    } else { read_body(req).await };
    // SDK 请求可能携带手机号、姓名、身份证和验证码；本地服务不处理这些资料，
    // 也不将它们复制进抓包环。游戏业务请求仍沿用现有脱敏与体积上限。
    if is_user_sdk_handler(handler) {
        draft.omit_request_body(body.len());
    } else {
        draft.set_request_body(&body);
    }

    let uid = if endpoint.auth {
        match uid {
            Some(uid) => uid,
            None => return Ok(unauthorized()),
        }
    } else {
        String::new()
    };
    draft.set_uid(&uid);

    // 无字段的 buyAp/checkIn 也必须收到 JSON 对象；不能把 null 或损坏正文当成功请求。
    if path.starts_with("/user/")
        && serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&body).is_err()
    {
        return Ok(bad_request());
    }

    match handler {
        Handler::Login => {
            // body 描述与字段提取来自契约（contracts/endpoints.json 的 body 段）。
            let token = dtnext_contract::request::LoginRequest::parse(&body)
                .ok()
                .and_then(|req| req.token)
                .unwrap_or_default();
            Ok(json_ok(state.login_body(&token)))
        }
        // SDK 兼容端点只提供本地开发会话，不接管官方账号、短信、实名或协议状态。
        Handler::CaptchaRegister => Ok(json_ok(br#"{"status":0,"msg":"OK"}"#.to_vec())),
        Handler::UserAuth
        | Handler::UserLogin
        | Handler::UserAuthenticateIdentity
        | Handler::UserCheckIdCard
        | Handler::UserUpdateAgreement
        | Handler::UserSendSmsCode
        | Handler::UserLoginBySmsCode
        | Handler::UserChangePassword
        | Handler::UserChangePhone
        | Handler::UserChangePhoneCheck
        | Handler::UserRegister
        | Handler::UserGuestLogin => Ok(user_sdk_response(
            handler,
            &body,
            &state,
            clock.server_time_seconds(),
        )),
        Handler::SyncData => {
            let ts = clock.server_time_seconds();
            social_reconcile(&state,&uid,ts).await;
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
            social_reconcile(&state,&uid,ts).await;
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
            social_reconcile(&state,&uid,ts).await;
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
            let Some(req) =
                dtnext_contract::request::BuildingSettleManufactRequest::parse(&body).ok()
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
            let Some(req) = dtnext_contract::request::BuildingUpgradeCompleteRoomRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CompleteUpgradeRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                target_level: req.target_level,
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
                dtnext_contract::request::BuildingPayloadSetPrivateDormOwnerRequest::parse(&body)
                    .ok()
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
            let Some(req) =
                dtnext_contract::request::BuildingTradingDeliveryRequest::parse(&body).ok()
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
            let target=req.friend_id.unwrap_or_default();
            if target==uid || !state.social().read(|s|s.has_friend(&uid,&target)){return Ok(social_bad_request("只能赠送给真实好友"));}
            if let Err(r)=social_profiles(&state,std::slice::from_ref(&target)).await{return Ok(r)}
            let value=match social_command(&state,&uid,now,"gift",serde_json::json!({"target":target,"clueId":req.clue_id.or(req.id).unwrap_or_default(),"manual":true}),true).await{Ok(v)=>v,Err(r)=>return Ok(r)};
            if social_drain(&state,&uid,now).await.is_err(){tracing::warn!(uid,"clue committed to durable outbox; delivery deferred");}
            Ok(json_status(StatusCode::from_u16(endpoint.status).unwrap_or(StatusCode::OK),dtnext_contract::response::send_clue_body(&social_command_delta(&value))))
        }
        Handler::SendClueAuto => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueSendClueAutoRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let Some(target)=social_friend_ids(&state,&uid).into_iter().filter(|s|s!=&uid).min() else{return Ok(social_bad_request("没有可接收线索的好友"))};
            if let Err(r)=social_profiles(&state,std::slice::from_ref(&target)).await{return Ok(r)}
            let value=match social_command(&state,&uid,now,"gift",serde_json::json!({"target":target,"manual":false}),true).await{Ok(v)=>v,Err(r)=>return Ok(r)};
            if social_drain(&state,&uid,now).await.is_err(){tracing::warn!(uid,"automatic clue delivery deferred");}
            Ok(json_status(StatusCode::from_u16(endpoint.status).unwrap_or(StatusCode::OK),dtnext_contract::response::send_clue_auto_body(&social_command_delta(&value))))
        }
        Handler::ReceiveClueToStock => {
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueReceiveClueToStockRequest::parse(
                    &body,
                )
                .ok()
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
                dtnext_contract::request::BuildingMeetingClueDeleteOwnClueRequest::parse(&body)
                    .ok()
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
            let Some(req) =
                dtnext_contract::request::BuildingMeetingClueDeleteReceiveClueRequest::parse(&body)
                    .ok()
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
            let Some(req) =
                dtnext_contract::request::CharBuildIncIntimacyRequest::parse(&body).ok()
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
            let Some(req) =
                dtnext_contract::request::CharBuildIncAssistIntimacyRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GainAssistIntimacy {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmPrivateDormIntimacy => {
            let Some(req) =
                dtnext_contract::request::BuildingPayloadConfirmPrivateDormIntimacyRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ConfirmPrivateDormIntimacy {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: req.char_inst_id,
                    reply,
                }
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
            let Some(_req) =
                dtnext_contract::request::BuildingGetThumbnailUrlRequest::parse(&body).ok()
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
            let slot_id = req
                .slot_id
                .or_else(|| req.solution_id.map(|value| value.to_string()));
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
        Handler::ConfirmMessageBoardReward => {
            let Some(_req) =
                dtnext_contract::request::BuildingPayloadConfirmMessageBoardRewardRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::ConfirmBoardReward,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetMessageBoardContent => {
            let Some(_req) =
                dtnext_contract::request::BuildingPayloadGetMessageBoardContentRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Clue {
                uid: uid_for_shard,
                now,
                op: ClueOp::BoardContent,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetOthersMessageBoardContent => {
            let Some(req) =
                dtnext_contract::request::BuildingPayloadGetOthersMessageBoardContentRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let target = req.uid.or(req.friend_id).unwrap_or_default();
            // 空 uid / 自己 → 空板（lastShowTs = now，参考实现同语义）。
            let empty = |now: i64| {
                json_ok(
                    dtnext_contract::response::get_others_message_board_content_body(
                        b"[]",
                        b"[]",
                        0,
                        0,
                        0,
                        0,
                        now,
                        dtnext_contract::encode::EMPTY_DELTA,
                    ),
                )
            };
            if target.is_empty() || target == uid {
                return Ok(empty(now));
            }
            let target_for_shard = target.clone();
            let out = send_to_shard(&state, &target, |reply| {
                ShardRequest::MessageBoardSnapshot {
                    uid: target_for_shard,
                    reply,
                }
            })
            .await;
            let Some(Ok(reply)) = out else {
                return Ok(service_unavailable());
            };
            let Ok(board) = serde_json::from_slice::<serde_json::Value>(&reply.bytes) else {
                return Ok(service_unavailable());
            };
            let field = |name: &str| {
                board
                    .get(name)
                    .and_then(serde_json::Value::as_i64)
                    .unwrap_or(0)
            };
            Ok(json_ok(
                dtnext_contract::response::get_others_message_board_content_body(
                    b"[]",
                    b"[]",
                    0,
                    field("weeklyVisit"),
                    field("lastWeekVisit"),
                    field("lastWeekSpReward"),
                    field("lastShowTs"),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::SendEmoji => {
            let Some(_req) = dtnext_contract::request::BuildingSendEmojiRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 纯透传（参考实现 sendEmoji 不落任何状态 → 空 delta）。
            Ok(json_status(
                StatusCode::ACCEPTED,
                dtnext_contract::response::send_emoji_body(dtnext_contract::encode::EMPTY_DELTA),
            ))
        }
        Handler::StartInfoShare => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueStartInfoShareRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let value = match social_command(&state, &uid, now, "startShare", serde_json::Value::Null, true).await {
                Ok(value) => value,
                Err(response) => return Ok(response),
            };
            Ok(json_status(
                StatusCode::from_u16(endpoint.status).unwrap_or(StatusCode::OK),
                dtnext_contract::response::start_info_share_body(&social_command_delta(&value)),
            ))
        }
        Handler::GetClueFriendList => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetClueFriendListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let profiles = social_friend_profiles(&state, &uid).await;
            let result: Vec<serde_json::Value> = profiles.iter().map(clue_friend_entry).collect();
            Ok(json_ok(
                dtnext_contract::response::get_clue_friend_list_body(
                    &json_serialize(&result),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::GetInfoShareReward => {
            let Some(_req) =
                dtnext_contract::request::BuildingMeetingClueGetInfoShareRewardRequest::parse(
                    &body,
                )
                .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let snapshot = match building_visitor_snapshot(&state, &uid, now).await {
                Ok(snapshot) => snapshot,
                Err(response) => return Ok(response),
            };
            let visitors = building_visitor_records(&snapshot, "sharing");
            // 名片读取在提交奖励前完成，读取故障不会吞掉一次性领奖的访客展示。
            let profiles = match building_visitor_profiles(&state, &visitors).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            let share = snapshot.get("share").and_then(serde_json::Value::as_i64).unwrap_or(0);
            let value = match social_command(&state, &uid, now, "shareReward", serde_json::json!({"share":share}), true).await {
                Ok(value) => value,
                Err(response) => return Ok(response),
            };
            let claimed = value.get("data").and_then(|data| data.get("claimed"))
                .and_then(serde_json::Value::as_bool).unwrap_or(false);
            let list: Vec<serde_json::Value> = if claimed {
                profiles.iter().map(|(profile, ts)| info_share_visitor_entry(profile, *ts)).collect()
            } else { Vec::new() };
            Ok(json_ok(dtnext_contract::response::get_info_share_reward_body(
                &json_serialize(&list), &social_command_delta(&value),
            )))
        }
        Handler::GetInfoShareVisitorsNum => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetInfoShareVisitorsNumRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let snapshot = match building_visitor_snapshot(&state, &uid, now).await {
                Ok(snapshot) => snapshot,
                Err(response) => return Ok(response),
            };
            let num = building_visitor_records(&snapshot, "sharing").len() as i64;
            Ok(json_ok(
                dtnext_contract::response::get_info_share_visitors_num_body(
                    num,
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::GetRecentVisitors => {
            let Some(_req) =
                dtnext_contract::request::BuildingGetRecentVisitorsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let snapshot = match building_visitor_snapshot(&state, &uid, now).await {
                Ok(snapshot) => snapshot,
                Err(response) => return Ok(response),
            };
            let records = building_visitor_records(&snapshot, "recent");
            let profiles = match building_visitor_profiles(&state, &records).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            let visitors: Vec<serde_json::Value> = profiles.iter()
                .map(|(profile, ts)| recent_visitor_entry(profile, *ts)).collect();
            Ok(json_ok(
                dtnext_contract::response::get_recent_visitors_body(
                    &json_serialize(&visitors),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::VisitBuilding => {
            let Some(req) =
                dtnext_contract::request::BuildingVisitBuildingRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 只对真实好友计次（参考实现 fail-closed：任意字符串不算访问）；自己/空 → 空 delta。
            let credited_friend = !req.friend_id.is_empty()
                && req.friend_id != uid
                && state
                    .social()
                    .read(|social| social.has_friend(&uid, &req.friend_id));
            if !credited_friend {
                return Ok(json_status(
                    StatusCode::ACCEPTED,
                    dtnext_contract::response::visit_building_body(
                        dtnext_contract::encode::EMPTY_DELTA,
                    ),
                ));
            }
            let now = clock.server_time_seconds();
            let profiles=match social_profiles(&state,std::slice::from_ref(&req.friend_id)).await{Ok(v)=>v,Err(r)=>return Ok(r)};
            let share=profiles.first().and_then(|b|serde_json::from_slice::<serde_json::Value>(b).ok()).and_then(|v|v.get("infoShare").and_then(serde_json::Value::as_i64)).unwrap_or(0);
            let value=match social_command(&state,&uid,now,"visit",serde_json::json!({"target":req.friend_id,"share":share}),true).await{Ok(v)=>v,Err(r)=>return Ok(r)};
            if social_drain(&state,&uid,now).await.is_err(){tracing::warn!(uid,"visit receipt delivery deferred");}
            Ok(json_status(StatusCode::from_u16(endpoint.status).unwrap_or(StatusCode::OK),dtnext_contract::response::visit_building_body(&social_command_delta(&value))))
        }
        Handler::GetFriendList => {
            let Some(req) = dtnext_contract::request::GetFriendListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let id_list = req.id_list.unwrap_or_default();
            // friendAlias 必须与 friends 同序同子集：客户端按 friends 下标取 alias
            // （CommonInviteDialog.cs:850），分页/子集请求时顺序错位会显示错备注。
            let aliases = state.social().read(|social| {
                let friends = social.friends(&uid);
                id_list
                    .iter()
                    .map(|id| {
                        friends
                            .iter()
                            .find(|friend| &friend.uid == id)
                            .map(|friend| friend.alias.clone())
                            .unwrap_or_default()
                    })
                    .collect::<Vec<_>>()
            });
            let profiles = match social_profiles_for(&state,&uid,clock.server_time_seconds(),&id_list,&[]).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            Ok(json_ok(dtnext_contract::response::get_friend_list_body(
                &json_array(&profiles),
                &json_serialize(&aliases),
                &json_serialize(&id_list),
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::GetFriendAndRequestSendList => {
            // 官方请求类零字段（GetFriendAndRequestSendListRequest）；仍解析以拒绝坏 JSON。
            let Some(_req) =
                dtnext_contract::request::GetFriendAndRequestSendListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 响应无 playerDataDelta（客户端类不继承 PlayerDeltaResponse）：
            // friendsList = [{uid, friendAlias}]，requestSendIdList = 已发出且未处理的申请目标。
            let (friends_list, request_send_id_list) = state.social().read(|social| {
                let friends_list = social
                    .friends(&uid)
                    .iter()
                    .map(friend_simple_json)
                    .collect::<Vec<_>>();
                (friends_list, social.sent_request_targets(&uid))
            });
            Ok(json_ok(
                dtnext_contract::response::get_friend_and_request_send_list_body(
                    &json_array(&friends_list),
                    &json_serialize(&request_send_id_list),
                ),
            ))
        }
        Handler::GetFriendRequestList => {
            let Some(req) =
                dtnext_contract::request::GetFriendRequestListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let id_list = req.id_list.unwrap_or_default();
            let profiles = match social_profiles_for(&state,&uid,clock.server_time_seconds(),&id_list,&[]).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            Ok(json_ok(
                dtnext_contract::response::get_friend_request_list_body(
                    &json_array(&profiles),
                    &json_serialize(&id_list),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::SendFriendRequest => {
            let Some(req) =
                dtnext_contract::request::SendFriendRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let friend_id = req.friend_id.unwrap_or_default();
            if friend_id.is_empty() {
                return Ok(social_bad_request("缺少好友 uid"));
            }
            let now = clock.server_time_seconds();
            if let Err(response) = social_profiles(&state, std::slice::from_ref(&friend_id)).await {
                return Ok(response);
            }
            match state.social().update(|social| social.send_request(&uid, &friend_id, now)) {
                Ok(Ok(())) => {},
                Ok(Err(reject)) => return Ok(social_reject(&reject)),
                Err(err) => { tracing::error!(error=%err, "persist social request failed"); return Ok(service_unavailable()); }
            }
            let target_for_shard = friend_id.clone();
            let out = send_to_shard(&state, &friend_id, |reply| ShardRequest::SetPushFlag {
                uid: target_for_shard,
                now,
                key: "hasFriendRequest".to_string(),
                value: 1,
                reply,
            })
            .await;
            if !matches!(out, Some(Ok(_))) { tracing::warn!(uid,friend_id,"friend request committed; red dot repair deferred"); }
            // 红点属于收件人，不能把收件人的 delta 应用到发件人的模型。
            Ok(json_ok(dtnext_contract::response::send_friend_request_body(
                0, dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::ProcessFriendRequest => {
            let Some(req) =
                dtnext_contract::request::ProcessFriendRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let friend_id = req.friend_id;
            let action = req.action;
            if friend_id.is_empty() {
                return Ok(social_bad_request("缺少好友 uid"));
            }
            let now = clock.server_time_seconds();
            let (processed, clear_red_dot) = match state.social().update(|social| {
                let processed = social.process_request(&uid, &friend_id, action, now);
                let clear_red_dot = social.requests(&uid).is_empty();
                (processed, clear_red_dot)
            }) {
                Ok(value) => value,
                Err(err) => { tracing::error!(error=%err, "persist social process failed"); return Ok(service_unavailable()); }
            };
            let result = match processed {
                Ok(_) => 0,
                Err(reject) => return Ok(social_reject(&reject)),
            };
            if !clear_red_dot {
                return Ok(json_ok(
                    dtnext_contract::response::process_friend_request_body(
                        result,
                        dtnext_contract::encode::EMPTY_DELTA,
                    ),
                ));
            }
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetPushFlag {
                uid: uid_for_shard,
                now,
                key: "hasFriendRequest".to_string(),
                value: 0,
                reply,
            })
            .await;
            if !matches!(out,Some(Ok(_))){
                tracing::warn!(uid,"friend processing committed; red dot reconciliation deferred");
                return Ok(json_ok(dtnext_contract::response::process_friend_request_body(result,dtnext_contract::encode::EMPTY_DELTA)));
            }
            Ok(social_delta_reply(out, |delta| dtnext_contract::response::process_friend_request_body(result, delta)))
        }
        Handler::DeleteFriend => {
            let Some(req) = dtnext_contract::request::DeleteFriendRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let friend_id = req.friend_id.unwrap_or_default();
            if friend_id.is_empty() {
                return Ok(social_bad_request("缺少好友 uid"));
            }
            if let Err(err) = state.social().update(|social| social.delete_friend(&uid, &friend_id)) {
                tracing::error!(error=%err, "persist social deletion failed");
                return Ok(service_unavailable());
            }
            Ok(json_ok(dtnext_contract::response::delete_friend_body(
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::SetFriendAlias => {
            let Some(req) = dtnext_contract::request::SetFriendAliasRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let friend_id = req.friend_id.unwrap_or_default();
            if friend_id.is_empty() {
                return Ok(social_bad_request("缺少好友 uid"));
            }
            let alias = req.alias.unwrap_or_default();
            if let Err(err) = state.social().update(|social| social.set_alias(&uid, &friend_id, &alias)) {
                tracing::error!(error=%err, "persist social alias failed");
                return Ok(service_unavailable());
            }
            Ok(json_ok(dtnext_contract::response::set_friend_alias_body(
                b"0", dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::SetStarFriendList => {
            let Some(req) = dtnext_contract::request::SetStarFriendListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let id_list = req.id_list.unwrap_or_default();
            let applied = match state.social().update(|social| social.set_star(&uid, &id_list, dtnext_social::MAX_STAR_FRIENDS)) {
                Ok(value) => value,
                Err(err) => { tracing::error!(error=%err, "persist social stars failed"); return Ok(service_unavailable()); }
            };
            Ok(json_ok(
                dtnext_contract::response::set_star_friend_list_body(
                    b"0",
                    &json_serialize(&applied),
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::SearchPlayer => {
            let Some(req) = dtnext_contract::request::SearchPlayerRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let id_list = req.id_list.unwrap_or_default();
            let statuses = state.social().read(|social| {
                id_list
                    .iter()
                    .map(|other| social.friend_status(&uid, other))
                    .collect::<Vec<_>>()
            });
            let profiles = match social_profiles_for(&state,&uid,clock.server_time_seconds(),&id_list,&[]).await {
                Ok(profiles) => profiles,
                Err(response) => return Ok(response),
            };
            Ok(json_ok(dtnext_contract::response::search_player_body(
                &json_array(&profiles),
                &json_serialize(&statuses),
                &json_serialize(&id_list),
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::GetSortListInfo => {
            let Some(req) = dtnext_contract::request::GetSortListInfoRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let sort_keys = req.sort_key_list.unwrap_or_default();
            let param = req.param;
            let result: Vec<serde_json::Value> = match req.service_type {
                0 => {
                    // SEARCH_FRIEND：按完整昵称（nickName#nickNumber）在已登记账号里精确匹配。
                    let nick_name = param
                        .get("nickName")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    let nick_number = param
                        .get("nickNumber")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_default();
                    if nick_name.is_empty() {
                        Vec::new()
                    } else {
                        let candidates = match social_player_ids(&state).await {
                            Ok(ids) => ids,
                            Err(response) => return Ok(response),
                        };
                        let profiles = match social_profiles_for(&state,&uid,clock.server_time_seconds(),&candidates,&sort_keys).await {
                            Ok(profiles) => profiles,
                            Err(response) => return Ok(response),
                        };
                        profiles
                            .iter()
                            .filter_map(|bytes| {
                                serde_json::from_slice::<serde_json::Value>(bytes).ok()
                            })
                            .filter(|profile| {
                                profile_text(profile, "nickName") == nick_name
                                    && (nick_number.is_empty() || profile_text(profile, "nickNumber") == nick_number)
                            })
                            .map(|profile| profile_pick(&profile, &["level".to_string()]))
                            .collect()
                    }
                }
                1 => {
                    // GET_FRIEND_LIST：好友名片按客户端给的 sortKeyList 裁剪（uid 必带）。
                    let ids = social_friend_ids(&state, &uid);
                    let profiles = match social_profiles_for(&state,&uid,clock.server_time_seconds(),&ids,&sort_keys).await {
                        Ok(profiles) => profiles,
                        Err(response) => return Ok(response),
                    };
                    profiles
                        .iter()
                        .filter_map(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
                        .map(|profile| profile_pick(&profile, &sort_keys))
                        .collect()
                }
                2 => {
                    // GET_FRIEND_REQUEST：收件箱申请者的完整名片。
                    let ids = state.social().read(|social| social.requests(&uid));
                    let profiles = match social_profiles_for(&state,&uid,clock.server_time_seconds(),&ids,&sort_keys).await {
                        Ok(profiles) => profiles,
                        Err(response) => return Ok(response),
                    };
                    profiles
                        .iter()
                        .filter_map(|bytes| serde_json::from_slice::<serde_json::Value>(bytes).ok())
                        .collect()
                }
                _ => return Ok(social_bad_request("未知社交排序类型")),
            };
            let stars = state.social().read(|social| social.stars(&uid));
            Ok(json_ok(dtnext_contract::response::get_sort_list_info_body(
                &json_serialize(&result),
                &json_serialize(&stars),
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::ReceiveSocialPoint => {
            let Some(_req) = dtnext_contract::request::ReceiveSocialPointRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ReceiveSocialPoint {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetAssistCharList => {
            let Some(req) = dtnext_contract::request::SetAssistCharListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(entries) = req.assist_char_list.as_array().cloned() else {
                return Ok(social_bad_request("assistCharList 必须是数组"));
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetAssistCharList {
                uid: uid_for_shard,
                now,
                assist_char_list: entries,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetCardShowMedal => {
            let Some(req) = dtnext_contract::request::SetCardShowMedalRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetCardShowMedal {
                uid: uid_for_shard,
                now,
                board_type: req.board_type,
                custom_index: req.custom_index.unwrap_or_default(),
                template_group: req.template_group.unwrap_or_default(),
                reply,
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
            let Some(req) = dtnext_contract::request::BuildingAssignCharRequest::parse(&body).ok()
            else {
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
                index: req.index,
                reply,
            })
            .await;
            // 参考实现用 202 Accepted（客户端只读 body）。
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AddPresetQueue => {
            let Some(req) =
                dtnext_contract::request::BuildingAddPresetQueueRequest::parse(&body).ok()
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
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ChangeManufactureSolution {
                    uid: uid_for_shard,
                    now,
                    room_slot_id: req.room_slot_id,
                    target_formula_id: req.target_formula_id,
                    solution_count: req.solution_count,
                    reply,
                }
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
        Handler::ChangeSecretary => {
            let Some(req) = dtnext_contract::request::ChangeSecretaryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeSecretary {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                skin_id: Some(req.skin_id),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeAvatar => {
            let Some(req) = dtnext_contract::request::ChangeAvatarRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeAvatar {
                uid: uid_for_shard,
                now,
                avatar_type: req.avatar_type,
                avatar_id: req.avatar_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeResume => {
            let Some(req) = dtnext_contract::request::ChangeResumeRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeResume {
                uid: uid_for_shard,
                now,
                resume: req.resume,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BindNickName => {
            let Some(req) = dtnext_contract::request::BindNickNameRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BindNickName {
                uid: uid_for_shard,
                now,
                nick_name: req.nick_name,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseRenameCard => {
            let Some(req) = dtnext_contract::request::UseRenameCardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UseRenameCard {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                nick_name: req.nick_name,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuyAp => {
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BuyAp {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ExchangeDiamondShard => {
            let Some(req) =
                dtnext_contract::request::ExchangeDiamondShardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ExchangeDiamondShard {
                uid: uid_for_shard,
                now,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseItems => {
            let Some(req) = dtnext_contract::request::UseItemsRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            // 与规则层同口径的整批校验：items 必须是数组，每项 cnt 为正整数。
            let Some(items) = req.items.as_array() else {
                return Ok(bad_request());
            };
            if items.iter().any(|item| {
                item.get("cnt")
                    .and_then(serde_json::Value::as_i64)
                    .map_or(true, |count| count <= 0)
            }) {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UseItems {
                uid: uid_for_shard,
                now,
                items: req.items,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetDefaultSkill => {
            let Some(req) = dtnext_contract::request::SetDefaultSkillRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetDefaultSkill {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                default_skill_index: req.default_skill_index,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeSkill => {
            let Some(req) = dtnext_contract::request::UpgradeSkillRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeSkill {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                target_level: req.target_level,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeCharSkin => {
            let Some(req) = dtnext_contract::request::ChangeCharSkinRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeCharSkin {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                skin_id: req.skin_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeCharTemplate => {
            let Some(req) = dtnext_contract::request::ChangeCharTemplateRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeCharTemplate {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeSkinSpState => {
            let Some(req) =
                dtnext_contract::request::ChangeCharSkinSpStateRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeSkinSpState {
                uid: uid_for_shard,
                now,
                skin_id: req.skin_id,
                is_special: req.is_special,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BoostPotential => {
            let Some(req) = dtnext_contract::request::BoostPotentialRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BoostPotential {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                target_rank: req.target_rank,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetCharVoiceLan => {
            let Some(req) = dtnext_contract::request::SetCharVoiceLanRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetCharVoiceLan {
                uid: uid_for_shard,
                now,
                char_list: req.char_list,
                voice_lan: req.voice_lan,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BatchSetCharVoiceLan => {
            let Some(req) =
                dtnext_contract::request::BatchSetCharVoiceLanRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BatchSetCharVoiceLan {
                uid: uid_for_shard,
                now,
                voice_lan: req.voice_lan,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChangeMarkStar => {
            let Some(req) = dtnext_contract::request::ChangeMarkStarRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(marks) = req.set.as_object().cloned() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeMarkStar {
                uid: uid_for_shard,
                now,
                marks,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeChar => {
            let Some(req) = dtnext_contract::request::UpgradeCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let exp_mats = match parse_exp_mats(&req.exp_mats) {
                Some(mats) => mats,
                None => return Ok(bad_request()),
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeChar {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                exp_mats,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EvolveChar => {
            let Some(req) = dtnext_contract::request::EvolveCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EvolveChar {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                dest_evolve_phase: req.dest_evolve_phase,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::EvolveCharUseItem => {
            let Some(req) = dtnext_contract::request::EvolveCharUseItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EvolveCharUseItem {
                uid: uid_for_shard,
                now,
                char_inst_id: req.char_inst_id,
                item_id: req.item_id,
                inst_id: req.inst_id.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeCharLevelMaxUseItem => {
            let Some(req) =
                dtnext_contract::request::UpgradeCharLevelMaxUseItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::UpgradeCharLevelMaxUseItem {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: req.char_inst_id,
                    item_id: req.item_id,
                    inst_id: req.inst_id.unwrap_or_default(),
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeSpecializedSkillUseItem => {
            let Some(req) =
                dtnext_contract::request::UpgradeSpecializedSkillUseItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(skill_index) = req.skill_index else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::UpgradeSpecializedSkillUseItem {
                    uid: uid_for_shard,
                    now,
                    char_inst_id: req.char_inst_id,
                    skill_index,
                    item_id: req.item_id,
                    inst_id: req.inst_id.unwrap_or_default(),
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetEquipment => {
            let Some(req) = dtnext_contract::request::SetEquipmentRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetEquipment {
                uid: uid_for_shard,
                now: clock.server_time_seconds(),
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
                equip_id: req.equip_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UnlockEquipment => {
            let Some(req) = dtnext_contract::request::UnlockEquipmentRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UnlockEquipment {
                uid: uid_for_shard,
                now: clock.server_time_seconds(),
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
                equip_id: req.equip_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UpgradeEquipment => {
            let Some(req) = dtnext_contract::request::UpgradeEquipmentRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UpgradeEquipment {
                uid: uid_for_shard,
                now: clock.server_time_seconds(),
                char_inst_id: req.char_inst_id,
                template_id: req.template_id,
                equip_id: req.equip_id,
                target_level: req.target_level,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::HomeThemeChange => {
            let Some(req) = dtnext_contract::request::HomeThemeChangeRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetHomeTheme {
                uid: uid_for_shard,
                now,
                theme_id: req.theme_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetBackground => {
            let Some(req) = dtnext_contract::request::SetBackgroundRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetBackground {
                uid: uid_for_shard,
                now,
                bg_id: req.bg_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetLowPower => {
            let Some(req) = dtnext_contract::request::SetLowPowerRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetLowPower {
                uid: uid_for_shard,
                now,
                new_value: req.new_value,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::NpcAudioChangeLan => {
            let Some(req) = dtnext_contract::request::NpcAudioChangeLanRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::NpcAudioChangeLan {
                uid: uid_for_shard,
                now,
                char_id: req.id,
                voice_lan: req.voice_lan,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationSetCurrent => {
            let Some(req) =
                dtnext_contract::request::CharRotationSetCurrentRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CharRotationSetCurrent {
                uid: uid_for_shard,
                now,
                preset_id: req.inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationCreatePreset => {
            if dtnext_contract::request::CharRotationCreatePresetRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharRotationCreatePreset {
                    uid: uid_for_shard,
                    now,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationDeletePreset => {
            let Some(req) =
                dtnext_contract::request::CharRotationDeletePresetRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharRotationDeletePreset {
                    uid: uid_for_shard,
                    now,
                    preset_id: req.inst_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharRotationUpdatePreset => {
            let Some(req) =
                dtnext_contract::request::CharRotationUpdatePresetRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if !req.data.is_object() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharRotationUpdatePreset {
                    uid: uid_for_shard,
                    now,
                    preset_id: req.inst_id,
                    flag: req.flag,
                    data: req.data,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::OnlinePing => Ok(json_ok(
            br#"{"alertTime":600,"interval":120,"message":"OK","result":0,"timeLeft":-1}"#.to_vec(),
        )),
        Handler::OnlineLoginout => Ok(json_ok(br#"{"result":0}"#.to_vec())),
        Handler::GetMetaInfoList => {
            let Some(_req) = dtnext_contract::request::GetMetaInfoListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MailMeta {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ListMailBox => {
            let Some(req) = dtnext_contract::request::ListMailBoxRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MailList {
                uid: uid_for_shard,
                now,
                mail_ids: req.mail_id_list.unwrap_or_default(),
                sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
                survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReceiveMail => {
            let Some(req) = dtnext_contract::request::ReceiveMailRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let Ok(mail_type) = mail_type_text(&req.mail_type) else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MailReceive {
                uid: uid_for_shard,
                now,
                mail_id: req.mail_id,
                mail_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReceiveAllMail => {
            let Some(req) = dtnext_contract::request::ReceiveAllMailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MailReceiveAll {
                uid: uid_for_shard,
                now,
                mail_ids: req.mail_id_list.unwrap_or_default(),
                sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
                survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RemoveAllReceivedMail => {
            let Some(req) =
                dtnext_contract::request::RemoveAllRecievedMailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MailRemoveAll {
                uid: uid_for_shard,
                now,
                mail_ids: req.mail_id_list.unwrap_or_default(),
                sys_mail_ids: req.sys_mail_id_list.unwrap_or_default(),
                survey_mail_ids: req.survey_mail_id_list.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestSquadFormation => {
            let Some(req) = dtnext_contract::request::SquadFormationRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(squad_id) = req
                .squad_id
                .as_deref()
                .and_then(|raw| raw.trim().parse::<i64>().ok())
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let slots = req.slots;
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SquadFormation {
                uid: uid_for_shard,
                now,
                squad_id,
                slots,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestChangeSquadName => {
            let Some(req) = dtnext_contract::request::SquadRenameRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(squad_id) = req
                .squad_id
                .as_deref()
                .and_then(|raw| raw.trim().parse::<i64>().ok())
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let name = req.name;
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ChangeSquadName {
                uid: uid_for_shard,
                now,
                squad_id,
                name,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetAssistList => {
            let Some(req) = dtnext_contract::request::GetFriendAssistCharListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let profession = req.profession;
            let friends = state.social().read(|social| social.friends(&uid));
            let friend_ids: Vec<String> = friends.iter().map(|friend| friend.uid.clone()).collect();
            // 候选账号：好友 → 其它已登记账号 → 自己；每个候选带是否好友与备注名。
            let mut candidates: Vec<(String, bool, Option<String>)> = Vec::new();
            for friend in &friends {
                let alias = if friend.alias.is_empty() {
                    None
                } else {
                    Some(friend.alias.clone())
                };
                candidates.push((friend.uid.clone(), true, alias));
            }
            let registered: Vec<String> = state
                .social()
                .read(|social| social.players.keys().cloned().collect());
            for other in registered {
                if other == uid || friend_ids.contains(&other) {
                    continue;
                }
                candidates.push((other, false, None));
            }
            candidates.truncate(20);
            let uids: Vec<String> = candidates.iter().map(|(id, _, _)| id.clone()).collect();
            let profiles = social_profiles(&state, &uids).await.unwrap_or_default();
            let mut parsed: Vec<Option<serde_json::Value>> = Vec::with_capacity(uids.len());
            for raw in &profiles {
                parsed.push(serde_json::from_slice(raw).ok());
            }
            // 一次性查所有候选助战干员的职业（缺包时全部 null → 空列表）。
            let mut char_ids: Vec<String> = Vec::new();
            for profile in parsed.iter().flatten() {
                let Some(list) = profile.get("assistCharList").and_then(|v| v.as_array()) else {
                    continue;
                };
                for entry in list {
                    let Some(char_id) = entry.get("charId").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    if !char_ids.iter().any(|known| known == char_id) {
                        char_ids.push(char_id.to_string());
                    }
                }
            }
            let (professions, display_limit): (Vec<Option<String>>, usize) = if char_ids.is_empty() {
                (Vec::new(), 0)
            } else {
                match send_to_shard(&state, &uid, |reply| ShardRequest::QuestCharProfessions {
                    char_ids: char_ids.clone(),
                    reply,
                })
                .await
                {
                    Some(Ok(reply)) => serde_json::from_slice(&reply.bytes).unwrap_or_default(),
                    _ => return Ok(service_unavailable()),
                }
            };
            let mut assist_list: Vec<serde_json::Value> = Vec::new();
            let mut used_char_ids: Vec<String> = Vec::new();
            for (index, profile) in parsed.iter().enumerate() {
                if assist_list.len() >= display_limit {
                    break;
                }
                let (candidate_uid, is_friend, alias) = &candidates[index];
                let Some(profile) = profile else {
                    continue;
                };
                let Some(list) = profile.get("assistCharList").and_then(|v| v.as_array()) else {
                    continue;
                };
                for (slot, entry) in list.iter().enumerate() {
                    let Some(char_id) = entry.get("charId").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Some(position) = char_ids.iter().position(|known| known == char_id) else {
                        continue;
                    };
                    let matches = professions
                        .get(position)
                        .and_then(|value| value.as_deref())
                        .map(|value| value == profession.as_str())
                        .unwrap_or(false);
                    if !matches || used_char_ids.iter().any(|known| known == char_id) {
                        continue;
                    }
                    used_char_ids.push(char_id.to_string());
                    assist_list.push(serde_json::json!({
                        "uid": candidate_uid,
                        "nickName": profile_text(profile, "nickName"),
                        "nickNumber": profile_text(profile, "nickNumber"),
                        "level": profile_i64(profile, "level"),
                        "avatar": profile.get("avatar").cloned().unwrap_or(serde_json::Value::Null),
                        "aliasName": alias,
                        "isFriend": is_friend,
                        "canRequestFriend": !is_friend,
                        "powerScore": 200,
                        "lastOnlineTime": profile_i64(profile, "lastOnlineTime"),
                        "assistSlotIndex": slot,
                        "assistCharList": profile
                            .get("assistCharList")
                            .cloned()
                            .unwrap_or_else(|| serde_json::json!([])),
                    }));
                    break;
                }
            }
            let stars = state.social().read(|social| social.stars(&uid));
            for entry in &mut assist_list {
                let starred = entry.get("uid").and_then(serde_json::Value::as_str)
                    .is_some_and(|candidate| stars.iter().any(|star| star == candidate));
                entry["isStarFriend"] = serde_json::json!(starred);
            }
            let star_list: Vec<_> = assist_list.iter().filter(|entry|
                entry.get("isStarFriend").and_then(serde_json::Value::as_bool) == Some(true)).collect();
            let star_list_json = serde_json::to_vec(&star_list).unwrap_or_else(|_| b"[]".to_vec());
            assist_list.retain(|entry| entry.get("isStarFriend").and_then(serde_json::Value::as_bool) != Some(true));
            let list_json = serde_json::to_vec(&assist_list).unwrap_or_else(|_| b"[]".to_vec());
            tracing::info!(entries = assist_list.len(), "getAssistList");
            Ok(json_ok(
                dtnext_contract::response::quest_get_assist_list_body(
                    &json_serialize(&clock.server_time_seconds()), &list_json, &star_list_json,
                ),
            ))
        }
        Handler::QuestUnlockStageFog => {
            let Some(_req) = dtnext_contract::request::UnlockStageFog::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            Ok(json_ok(
                dtnext_contract::response::quest_unlock_stage_fog_body(
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::QuestUnlockHideStage => {
            let Some(req) = dtnext_contract::request::HiddenStageUnlockRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UnlockHideStage {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestFinishStoryStage => {
            let Some(req) =
                dtnext_contract::request::SpecialStoryStageRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::FinishStoryStage {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetCowLevelReward => {
            let Some(req) = dtnext_contract::request::SpecialStoryStageRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetCowLevelReward {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetMainlineRecordRewards => {
            let Some(req) =
                dtnext_contract::request::ZoneRecordRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::GetMainlineRecordRewards {
                    uid: uid_for_shard,
                    now,
                    stage_ids: req.stage_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetMainlineCache => {
            let Some(_req) = dtnext_contract::request::GetMainlineCacheRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetMainlineCache {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestEditStageSixStarTag => {
            let Some(req) =
                dtnext_contract::request::EditStageSixStarTagRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EditStageSixStarTag {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                selected: req.selected,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestConfirmSixStarReward => {
            let Some(req) =
                dtnext_contract::request::ConfirmSixStarRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmSixStarReward {
                uid: uid_for_shard,
                now,
                group_id: req.group_id,
                reward_ids: req.reward_ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReslockLockInventory => {
            let Some(req) =
                dtnext_contract::request::ReslockLockInventoryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Reslock {
                uid: uid_for_shard,
                now,
                kind: dtnext_shard::ReslockKind::LockInventory,
                item_id: req.item_id,
                inst_id: None,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReslockUnlockInventory => {
            let Some(req) =
                dtnext_contract::request::ReslockUnlockInventoryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Reslock {
                uid: uid_for_shard,
                now,
                kind: dtnext_shard::ReslockKind::UnlockInventory,
                item_id: req.item_id,
                inst_id: None,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReslockLockConsumable => {
            let Some(req) =
                dtnext_contract::request::ReslockLockConsumableRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Reslock {
                uid: uid_for_shard,
                now,
                kind: dtnext_shard::ReslockKind::LockConsumable,
                item_id: req.item_id,
                inst_id: Some(req.inst_id),
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ReslockUnlockConsumable => {
            let Some(req) =
                dtnext_contract::request::ReslockUnlockConsumableRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Reslock {
                uid: uid_for_shard,
                now,
                kind: dtnext_shard::ReslockKind::UnlockConsumable,
                item_id: req.item_id,
                inst_id: Some(req.inst_id),
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MedalRewardMedal => {
            let Some(req) = dtnext_contract::request::GetRewardMedalRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MedalReward {
                uid: uid_for_shard,
                now,
                medal_id: req.medal_id,
                group: req.group,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MedalSetCustomData => {
            let Some(req) = dtnext_contract::request::MedalSetCustomDataRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MedalSetCustomData {
                uid: uid_for_shard,
                index: req.index,
                data: req.data,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BusinessCardEditNameCard => {
            let Some(req) = dtnext_contract::request::EditNameCardRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::EditNameCard {
                uid: uid_for_shard,
                now,
                flag: req.flag.unwrap_or(0),
                content: req.content,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BusinessCardGetOtherPlayerNameCard => {
            let Some(req) =
                dtnext_contract::request::GetOtherPlayerNameCardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if req.uid.is_empty() {
                return Ok(social_bad_request("uid 不能为空"));
            }
            let target_uid = req.uid;
            let Some(out) = send_to_shard(&state, &target_uid, |reply| {
                ShardRequest::SocialProfile {
                    uid: target_uid.clone(),
                    require_existing: true,
                    context: None,
                    sort_keys: Vec::new(),
                    reply,
                }
            })
            .await
            else {
                return Ok(service_unavailable());
            };
            let name_card = match out {
                Ok(profile) => profile.bytes,
                Err(err) => return Ok(shard_reply(Some(Err(err)), endpoint.status)),
            };
            Ok(json_ok(
                dtnext_contract::response::business_card_get_other_player_name_card_body(
                    &name_card,
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::UserCheckIn => {
            if dtnext_contract::request::CheckInRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CheckIn {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UserRecvLongTermCheckInReward => {
            let Some(req) =
                dtnext_contract::request::ReceiveLongTermCheckInRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::UserRecvLongTermCheckInReward {
                    uid: uid_for_shard,
                    now,
                    group_id: req.group_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CgGetCollection => {
            if dtnext_contract::request::CGGalleryGetFavouriteRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CgGetCollection {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CgAddCollection => {
            let Some(req) =
                dtnext_contract::request::CGGalleryAddFavouriteRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CgAddCollection {
                uid: uid_for_shard,
                now,
                cg_id: req.cg_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CgRemoveCollection => {
            let Some(req) =
                dtnext_contract::request::CGGalleryRemoveFavouriteRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CgRemoveCollection {
                uid: uid_for_shard,
                now,
                cg_id: req.cg_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MainlineClueUnlock => {
            let Some(req) =
                dtnext_contract::request::Anniv7thUnlockClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MainlineClueUnlock {
                uid: uid_for_shard,
                now,
                clue_id: req.id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MainlineClueRead => {
            let Some(req) = dtnext_contract::request::Anniv7thReadClueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MainlineClueRead {
                uid: uid_for_shard,
                now,
                clue_id: req.id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MainlineClueRewards => {
            let Some(req) =
                dtnext_contract::request::Anniv7thGetRewardsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MainlineClueRewards {
                uid: uid_for_shard,
                now,
                ids: req.ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TroopPinSpecialOperator => {
            let Some(req) =
                dtnext_contract::request::ChangePinnedSpecialOperatorRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let Some(inst_id) = req.inst_id else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::PinSpecialOperator {
                uid: uid_for_shard,
                now,
                inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UserReceiveTeamCollectionReward => {
            let Some(req) =
                dtnext_contract::request::ReceiveTeamCollectionRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TeamCollectionReward {
                uid: uid_for_shard,
                now,
                reward_id: req.reward_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewMarkAcceKnown => {
            if dtnext_contract::request::MarkStoryAcceKnownRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::StoryReviewMarkAcceKnown {
                    uid: uid_for_shard,
                    now,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewReadStory => {
            let Some(req) = dtnext_contract::request::ReadStoryRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::StoryReviewRead {
                uid: uid_for_shard,
                now,
                story_id: req.story_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewUnlockStoryByCoin => {
            let Some(req) = dtnext_contract::request::UnlockReviewByCoinRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::StoryReviewUnlock {
                uid: uid_for_shard,
                now,
                story_id: req.story_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewRewardGroup => {
            let Some(req) = dtnext_contract::request::StoryReviewRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::StoryReviewRewardGroup {
                uid: uid_for_shard,
                now,
                group_id: req.group_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryreviewTrailReward => {
            let Some(req) =
                dtnext_contract::request::StoryReviewGetTrialRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::StoryReviewTrailReward {
                uid: uid_for_shard,
                now,
                group_id: req.group_id,
                reward_ids: req.reward_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryFinishStory => {
            let Some(req) = dtnext_contract::request::FinishStoryRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::FinishStory {
                uid: uid_for_shard,
                now,
                story_id: req.story_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::MailCollectionGetList => {
            let Some(_req) =
                dtnext_contract::request::MailCollectionGetListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::MailCollectionSnapshot {
                uid: uid.clone(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityGetChainLogInReward => {
            let Some(req) = dtnext_contract::request::GetChainLogInRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ActivityChainLogInReward {
                    uid: uid_for_shard,
                    now,
                    index: req.index,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityGetChainLogInFinalRewards => {
            let Some(_req) =
                dtnext_contract::request::GetChainLogInFinalRewardsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ActivityChainLogInFinalRewards {
                    uid: uid_for_shard,
                    now,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityGetOpenServerCheckInReward => {
            let Some(req) =
                dtnext_contract::request::GetOpenServerCheckInRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ActivityOpenServerCheckInReward {
                    uid: uid_for_shard,
                    now,
                    index: req.index,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::InviteRefreshList => {
            let Some(_req) = dtnext_contract::request::InvitedRefreshRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 客户端 refresh 的响应类型只带增量，不回邀请列表。
            Ok(json_ok(
                dtnext_contract::response::invite_refresh_list_body(
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::InviteSend => {
            let Some(_req) = dtnext_contract::request::InviteRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            Ok(json_ok(dtnext_contract::response::invite_send_body(
                0,
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::InviteProcess => {
            let Some(req) = dtnext_contract::request::ProcessInviteRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::InviteProcess {
                uid: uid_for_shard,
                now,
                invite_type: req.invite_type.unwrap_or_default(),
                invite_id: req.invite_id.unwrap_or_default(),
                from_uid: req.from_uid.unwrap_or_default(),
                from_idx: req.from_idx.unwrap_or(-1),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::InviteSwitchAccept => {
            let Some(req) = dtnext_contract::request::InvitedSettingRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::InviteSwitchAccept {
                uid: uid_for_shard,
                now,
                invite_type: req.invite_type.unwrap_or_default(),
                invite_id: req.invite_id.unwrap_or_default(),
                operate: req.operate.unwrap_or(0),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TemplateTrapSetTrapSquad => {
            let Some(req) = dtnext_contract::request::SetTemplateTrapRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TemplateTrapSetSquad {
                uid: uid_for_shard,
                now,
                trap_domain_id: req.trap_domain_id,
                trap_squad: req.trap_squad,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GalleryGetFirstRewards | Handler::GalleryChangeMagazineSquad
        | Handler::GallerySaveDiyMagazineV1 | Handler::GallerySaveDiyMagazineV2
        | Handler::GalleryGetThumbnailUrl | Handler::GalleryGetCollectionRewards => {
            let action = path.rsplit('/').next().unwrap_or_default().to_string();
            let Some((args, thumbnail)) = crate::gallery::parse(&action, &content_type, &body) else { return Ok(bad_request()); };
            if origin.is_empty() && action == "getThumbnailUrl" { return Ok(bad_request()); }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GalleryCommand {
                uid: uid_for_shard, now, action, args, thumbnail, origin, reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PerformanceStoryStartStory => {
            let Some(req) = dtnext_contract::request::PerformanceStoryRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::PerformanceStoryStart {
                uid: uid_for_shard,
                now,
                story_id: req.story_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SurveyStartSurvey => {
            let Some(req) = dtnext_contract::request::StartSurveyRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            if req.survey_id.trim().is_empty() {
                return Ok(bad_request());
            }
            // 本地尚未配置问卷服务。成功回调会直接打开 url，不能以空对象伪装成功。
            Ok(json_status(
                StatusCode::BAD_REQUEST,
                dtnext_contract::errors::body_with_msg(
                    dtnext_contract::errors::RULE_BAD_REQUEST,
                    "问卷服务暂不可用",
                ),
            ))
        }
        Handler::AdminCheat => {
            let Some(_req) = dtnext_contract::request::CheatRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            Ok(json_ok(br#"{"status":0,"result":0}"#.to_vec()))
        }
        Handler::AdminGetVersion => Ok(json_ok(br#"{"status":0,"result":0}"#.to_vec())),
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
        Handler::ShopLowGoodList => {
            let Some(_req) = dtnext_contract::request::GetLowGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "low".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopHighGoodList => {
            let Some(_req) = dtnext_contract::request::GetHighGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "high".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopClassicGoodList => {
            let Some(_req) = dtnext_contract::request::GetClassicGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "classic".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopExtraGoodList => {
            let Some(_req) = dtnext_contract::request::GetExtraGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "extra".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopLmtgsGoodList => {
            let Some(_req) = dtnext_contract::request::GetLMTGSGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "lmtgs".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopEpgsGoodList => {
            let Some(_req) = dtnext_contract::request::GetEPGSGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "epgs".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopRepGoodList => {
            let Some(_req) = dtnext_contract::request::GetREPGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "rep".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopSkinGoodList => {
            let Some(req) = dtnext_contract::request::GetSkinGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "skin".to_string(),
                char_id_list: req.char_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopCashGoodList => {
            let Some(_req) = dtnext_contract::request::GetCashGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "cash".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopGpGoodList => {
            let Some(_req) = dtnext_contract::request::GetGPGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "gp".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopFurniGoodList => {
            let Some(_req) = dtnext_contract::request::GetFurniGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "furni".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopSocialGoodList => {
            let Some(_req) = dtnext_contract::request::GetSocialGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "social".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopVoucherSkinGoodList => {
            let Some(_req) =
                dtnext_contract::request::GetVoucherSkinGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopList {
                uid: uid_for_shard,
                now,
                kind: "voucher-skin".to_string(),
                char_id_list: None,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopGoodPurchaseState => {
            let Some(req) =
                dtnext_contract::request::GetGoodPurchaseStateRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopPurchaseState {
                uid: uid_for_shard,
                good_id_map: Some(req.good_id_map),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopCashPurchaseResult => {
            let Some(_req) =
                dtnext_contract::request::GetCashGoodPurchaseResultRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopCashPurchaseResult {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopCheckForbidden => {
            let Some(_req) =
                dtnext_contract::request::PlayerCheckForbiddenRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopCheckForbidden {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyLowGood => {
            let Some(req) = dtnext_contract::request::BuyLowGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "low".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyHighGood => {
            let Some(req) = dtnext_contract::request::BuyHighGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "high".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyClassicGood => {
            let Some(req) = dtnext_contract::request::BuyClassicGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "classic".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyExtraGood => {
            let Some(req) = dtnext_contract::request::BuyExtraGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "extra".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyLmtgsGood => {
            let Some(req) = dtnext_contract::request::BuyLMTGSGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "lmtgs".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyEpgsGood => {
            let Some(req) = dtnext_contract::request::BuyEPGSGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "epgs".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyRepGood => {
            let Some(req) = dtnext_contract::request::BuyREPGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "rep".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuySocialGood => {
            let Some(req) = dtnext_contract::request::BuySocialGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGood {
                uid: uid_for_shard,
                now,
                kind: "social".to_string(),
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyCashGood => {
            let Some(req) = dtnext_contract::request::BuyCashGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyCashGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyFurniGood => {
            let Some(req) =
                dtnext_contract::request::BuildingBuyFurnitureGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyFurniGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                buy_count: req.buy_count,
                cost_type: req.cost_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyFurniGroup => {
            let Some(req) = dtnext_contract::request::BuyFurnGroupRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyFurniGroup {
                uid: uid_for_shard,
                now,
                group_id: req.group_id,
                goods: req.goods,
                cost_type: req.cost_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuySkinGood => {
            let Some(_req) = dtnext_contract::request::BuySkinGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuySkinGood {
                uid: uid_for_shard,
                now,
                good_id: _req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyGachaSkinGood => {
            let Some(req) = dtnext_contract::request::BuyBlindboxRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGachaSkinGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyGpGood => {
            let Some(req) = dtnext_contract::request::BuyGPGoodRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopBuyGpGood {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopBuyGpGoodWithTicket => {
            let Some(req) = dtnext_contract::request::BuyGpGoodWithTicketRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ShopBuyGpGoodWithTicket {
                    uid: uid_for_shard,
                    now,
                    good_id: req.good_id,
                    ticket_id: req.ticket_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopDecomposePotentialItem => {
            let Some(req) =
                dtnext_contract::request::DecomposePotentialItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopDecomposePotential {
                uid: uid_for_shard,
                now,
                classic: false,
                char_inst_ids: req.char_inst_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopDecomposeClassicPotentialItem => {
            let Some(req) =
                dtnext_contract::request::DecomposeClassicPotentialItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopDecomposePotential {
                uid: uid_for_shard,
                now,
                classic: true,
                char_inst_ids: req.char_inst_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ShopUseVoucherSkin => {
            let Some(req) = dtnext_contract::request::VoucherSkinUseRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ShopUseVoucherSkin {
                uid: uid_for_shard,
                now,
                good_id: req.good_id,
                skin_id: req.skin_id,
                item_id: req.item_id,
                inst_id: req.inst_id,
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
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let used_assist = battle_assist_used(&body);
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisBattleStart {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                rune: req.rune,
                used_assist,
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
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisChallengeReward {
                uid: uid_for_shard,
                now,
                season_id: req.season_id,
                task_id: Some(req.task_id),
                point_id: None,
                claim_all: false,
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
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisChallengeReward {
                uid: uid_for_shard,
                now,
                season_id: req.season_id,
                task_id: None,
                point_id: Some(req.point_id),
                claim_all: false,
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
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisChallengeReward {
                uid: uid_for_shard,
                now,
                season_id: req.season_id,
                task_id: None,
                point_id: None,
                claim_all: true,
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
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisUnlockRune {
                uid: uid_for_shard,
                now,
                season_id: req.season_id,
                rune_id: req.rune_id,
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
            let used_assist = battle_assist_used(&body);
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisV2BattleStart {
                uid: uid_for_shard,
                now,
                map_id: req.map_id,
                rune_slots: req.rune_slots,
                used_assist,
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
                battle_data: req.data.unwrap_or_default(),
                battle_log: req.battle_log.unwrap_or_default(),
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
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CrisisV2GetSnapshot {
                uid: uid_for_shard,
                now,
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
        Handler::AdvancedGacha => {
            let Some(req) = dtnext_contract::request::AdvancedGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaAdvanced {
                uid: uid_for_shard,
                now,
                pool_id: req.pool_id,
                use_tkt: req.use_tkt,
                item_id: req.item_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TenAdvancedGacha => {
            let Some(req) = dtnext_contract::request::TenAdvancedGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaTenAdvanced {
                uid: uid_for_shard,
                now,
                pool_id: req.pool_id,
                use_tkt: req.use_tkt,
                item_list: req.item_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetPoolDetail => {
            let Some(req) = dtnext_contract::request::GetDetailGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaPoolDetail {
                uid: uid_for_shard,
                pool_id: req.pool_id,
                group_type: req.gacha_obj_group_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ChoosePoolUp => {
            let Some(req) = dtnext_contract::request::ChoosePoolUpRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaChoosePoolUp {
                uid: uid_for_shard,
                now,
                pool_id: req.pool_id,
                choose_char: req.choose_char,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetFreeChar => {
            let Some(req) = dtnext_contract::request::GetFreeCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GachaFreeChar {
                uid: uid_for_shard,
                now,
                pool_id: req.pool_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TemplateShopGetGoodList => {
            let Some(req) = dtnext_contract::request::TemplateGetGoodListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::TemplateShopGetGoodList {
                    uid: uid_for_shard,
                    now,
                    shop_id: req.shop_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TemplateShopBuyGood => {
            let Some(req) = dtnext_contract::request::TemplateBuyGoodRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TemplateShopBuyGood {
                uid: uid_for_shard,
                now,
                shop_id: req.shop_id,
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PayGetUnconfirmedOrderIdList => {
            let Some(_req) =
                dtnext_contract::request::PayGetUnconfirmedOrderIdListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::PayGetUnconfirmedOrderIdList {
                    uid: uid_for_shard,
                    now: clock.server_time_seconds(),
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PayCreateOrder => {
            let Some(req) = dtnext_contract::request::PayCreateOrderRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::PayCreateOrder {
                uid: uid_for_shard,
                now,
                store_id: req.store_id,
                good_id: req.good_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PayConfirmOrder => {
            let Some(req) = dtnext_contract::request::PayConfirmOrderRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::PayConfirmOrder {
                uid: uid_for_shard,
                now,
                order_id: req.order_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::PayCreateOrderAppstore => {
            let Some(_req) =
                dtnext_contract::request::PayCreateOrderAppstoreRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            Ok(json_ok(PAY_APPSTORE_STUB.to_vec()))
        }
        Handler::PayConfirmOrderAppstore => {
            let Some(_req) =
                dtnext_contract::request::PayConfirmOrderAppstoreRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            Ok(json_ok(PAY_APPSTORE_STUB.to_vec()))
        }
        Handler::PayConfirmOrderAppstoreNew => {
            let Some(_req) =
                dtnext_contract::request::PayConfirmOrderAppstoreNewRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            Ok(json_ok(PAY_APPSTORE_STUB.to_vec()))
        }
        Handler::QuestBattleStart => {
            let Some(req) = dtnext_contract::request::DefaultStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let provider_uid = ["uid", "friendId"].into_iter()
                .filter_map(|key| req.assist_friend.get(key))
                .find_map(|value| value.as_str().filter(|text| !text.is_empty()).map(str::to_string)
                    .or_else(|| value.as_u64().map(|id| id.to_string())));
            if let Some(provider) = provider_uid.as_ref() {
                if provider == &uid { return Ok(bad_request()); }
                if let Err(response) = social_profiles(&state, std::slice::from_ref(provider)).await {
                    return Ok(response);
                }
            }
            let provider_is_friend = provider_uid.as_ref()
                .is_some_and(|provider| state.social().read(|social| social.has_friend(&uid, provider)));
            let assist_friend = req
                .assist_friend
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .map(|id| id.to_string())
                .or_else(|| {
                    req.assist_friend
                        .as_str()
                        .filter(|text| !text.is_empty())
                        .map(str::to_string)
                });
            let is_replay = req.is_replay.unwrap_or(false);
            let six_star_tags = req
                .extra
                .get("sixStar")
                .and_then(|value| value.get("tags"))
                .and_then(serde_json::Value::as_array)
                .map(|tags| {
                    tags.iter()
                        .filter_map(serde_json::Value::as_str)
                        .map(str::to_string)
                        .collect::<Vec<_>>()
                });
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestBattleStart {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
                six_star_tags,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestBattleFinish => {
            let Some(req) = dtnext_contract::request::DefaultFinishBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestBattleFinish {
                uid: uid_for_shard,
                now,
                data: req.data,
                reply,
            })
            .await;
            if matches!(&out, Some(Ok(_))) && social_drain(&state, &uid, now).await.is_err() {
                tracing::warn!(uid, "quest assist credit delivery deferred");
            }
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildAddonBattleStart => {
            let Some(req) =
                dtnext_contract::request::AddonStageBattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharBuildAddonBattleStart {
                    uid: uid_for_shard,
                    now,
                    char_id: req.char_id,
                    stage_id: Some(req.stage_id),
                    squad: req.squad,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildAddonBattleFinish => {
            let Some(req) =
                dtnext_contract::request::AddonStageBattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CharBuildAddonBattleFinish {
                    uid: uid_for_shard,
                    now,
                    data: req.data,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestGetBattleReplay => {
            let Some(req) = dtnext_contract::request::LoadBattleReplayRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestGetBattleReplay {
                uid: uid_for_shard,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestSaveBattleReplay => {
            let Some(req) = dtnext_contract::request::SaveBattleReplayRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestSaveBattleReplay {
                uid: uid_for_shard,
                now,
                battle_id: req.battle_id,
                battle_replay: req.battle_replay,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AprilFoolAct3BattleStart
        | Handler::AprilFoolAct3BattleFinish
        | Handler::AprilFoolAct4BattleStart
        | Handler::AprilFoolAct4BattleFinish
        | Handler::AprilFoolAct5BattleStart
        | Handler::AprilFoolAct5BattleFinish
        | Handler::AprilFoolAct6BattleStart
        | Handler::AprilFoolAct6BattleFinish
        | Handler::AprilFoolAct7BattleStart
        | Handler::AprilFoolAct7BattleFinish
        | Handler::AprilFoolAct6RecvReward
        | Handler::AprilFoolAct4LiveSettle
        | Handler::AprilFoolAct4RecvMission => {
            let Some((family, action)) = endpoint
                .path
                .strip_prefix("/aprilFool/")
                .and_then(|path| path.split_once('/'))
            else {
                return Ok(bad_request());
            };
            let Some(args) = april_fool_args(family, action, &body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AprilFoolCommand {
                uid: uid_for_shard,
                now,
                family: family.to_string(),
                action: action.to_string(),
                args,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityArcadeBattleStart => {
            let Some(_req) =
                dtnext_contract::request::ActivityMiniBattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ArcadeBattleStart {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityArcadeBattleFinish => {
            let Some(_req) =
                dtnext_contract::request::ActivityMiniBattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ArcadeBattleFinish {
                uid: uid_for_shard,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityFootballBattleStart => {
            let Some(req) = dtnext_contract::request::FootballBattleStartRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::FootballBattleStart {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                squad: req.squad,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ActivityFootballBattleFinish => {
            let Some(_req) =
                dtnext_contract::request::FootballBattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::FootballBattleFinish {
                uid: uid_for_shard,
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
        Handler::CampaignV2BattleStart => {
            let Some(req) = dtnext_contract::request::CampaignStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let provider_uid = ["uid", "friendId"].into_iter()
                .filter_map(|key| req.assist_friend.get(key))
                .find_map(|value| value.as_str().filter(|text| !text.is_empty()).map(str::to_string)
                    .or_else(|| value.as_u64().map(|id| id.to_string())));
            if let Some(provider) = provider_uid.as_ref() {
                if provider == &uid { return Ok(bad_request()); }
                if let Err(response) = social_profiles(&state, std::slice::from_ref(provider)).await {
                    return Ok(response);
                }
            }
            let provider_is_friend = provider_uid.as_ref()
                .is_some_and(|provider| state.social().read(|social| social.has_friend(&uid, provider)));
            let assist_friend = req
                .assist_friend
                .get("charInstId")
                .and_then(serde_json::Value::as_i64)
                .map(|id| id.to_string())
                .or_else(|| {
                    req.assist_friend
                        .as_str()
                        .filter(|text| !text.is_empty())
                        .map(str::to_string)
                });
            let is_replay = req.is_replay.unwrap_or(false);
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CampaignV2BattleStart {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend,
                provider_uid,
                provider_is_friend,
                is_replay,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CampaignV2BattleFinish => {
            let Some(req) =
                dtnext_contract::request::CampaignFinishBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CampaignV2BattleFinish {
                uid: uid_for_shard,
                now,
                data: req.data,
                reply,
            })
            .await;
            if matches!(&out, Some(Ok(_))) && social_drain(&state, &uid, now).await.is_err() {
                tracing::warn!(uid, "campaign assist credit delivery deferred");
            }
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TrainingGroundBattleStart => {
            let Some(req) =
                dtnext_contract::request::TrainingCampStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::TrainingGroundBattleStart {
                    uid: uid_for_shard,
                    now,
                    stage_id: req.stage_id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TrainingGroundBattleFinish => {
            let Some(req) =
                dtnext_contract::request::TrainingCampBattleFinishRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            // 结算上下文兼容两种形状：新版 battleData.isCheat、旧版扁平 isCheat。
            let is_cheat = req.is_cheat.or_else(|| {
                req.battle_data
                    .get("isCheat")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string)
            });
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::TrainingGroundBattleFinish {
                    uid: uid_for_shard,
                    now,
                    data: req.data,
                    is_cheat,
                    reply,
                }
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
            if dtnext_contract::request::VecBreakV2DefendFinishBattleRequest::parse(&body).is_err()
            {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakDefendFinish {
                uid: uid_for_shard,
                now,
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
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::VecBreakOffenseStart {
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
        Handler::GetVoucherDetail => {
            let Some(req) = dtnext_contract::request::GetVoucherDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotVoucherDetail {
                uid: uid_for_shard,
                item_id: req.item_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetCharGachaVoucherDetail => {
            let Some(req) = dtnext_contract::request::VoucherCharDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotCharGachaInfo {
                uid: uid_for_shard,
                item_id: req.item_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetMaterialVoucherDetail => {
            let Some(req) = dtnext_contract::request::VoucherItemDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotMaterialInfo {
                uid: uid_for_shard,
                item_id: req.item_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::VoucherGacha => {
            let Some(req) = dtnext_contract::request::VoucherGachaDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotVoucherGacha {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                char_id: req.char_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseCharGachaVoucher => {
            let Some(req) = dtnext_contract::request::UseCharGachaVoucherRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotUseCharVoucher {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseMaterialVoucher => {
            let Some(req) = dtnext_contract::request::UseMaterialVoucherRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::DepotUseMaterialVoucher {
                    uid: uid_for_shard,
                    now,
                    item_id: req.item_id,
                    inst_id: req.inst_id,
                    count: req.count,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseFullPotentialItem => {
            let Some(req) =
                dtnext_contract::request::UseFullPotentialItemRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotUseFullPotential {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                char_inst_id: req.char_inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::UseOptionVoucher => {
            let Some(req) = dtnext_contract::request::UseOptionalVoucherRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotUseOptionVoucher {
                uid: uid_for_shard,
                now,
                item_id: req.item_id,
                inst_id: req.inst_id,
                voucher_count: req.voucher_count,
                choices: req.choices,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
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
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerInitCard {
                uid: uid_for_shard,
                now,
                slots: req.slots,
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
                char_id: req.char_id,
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
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::TowerSweepGame {
                uid: uid_for_shard,
                now,
                tower: req.tower,
                is_hard: req.is_hard,
                item_id: req.item_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BattleSweep => {
            let Some(req) = dtnext_contract::request::CampaignSweepRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CampaignBattleSweep {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                item_id: req.item_id.unwrap_or_default(),
                inst_id: req.inst_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetBreakReward => {
            let Some(req) =
                dtnext_contract::request::CampaignConfirmBreakRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CampaignBreakReward {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                index_list: req.index_list.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::GetExMissionReward => {
            let Some(req) =
                dtnext_contract::request::CampaignGetCommonMissionRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::CampaignExMissionReward {
                    uid: uid_for_shard,
                    now,
                    mission_id: req.id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::LockChar => {
            let Some(req) = dtnext_contract::request::LockCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::LockChar {
                uid: uid_for_shard,
                char_inst_ids: req.char_inst_ids.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SellChar => {
            let Some(req) = dtnext_contract::request::SellCharRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SellChar {
                uid: uid_for_shard,
                char_inst_ids: req.char_inst_ids.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMission => {
            let Some(req) = dtnext_contract::request::ConfirmMissionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmMission {
                uid: uid_for_shard,
                now,
                mission_id: req.mission_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMissionList => {
            let Some(req) = dtnext_contract::request::ConfirmMissionListRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmMissionList {
                uid: uid_for_shard,
                now,
                mission_ids: req.mission_ids.unwrap_or_default(),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::AutoConfirmMissions => {
            let Some(req) = dtnext_contract::request::AutoConfirmMissionsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AutoConfirmMissions {
                uid: uid_for_shard,
                now,
                mission_type: req.mission_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMissionGroup => {
            let Some(req) = dtnext_contract::request::ConfirmMissionGroupRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmMissionGroup {
                uid: uid_for_shard,
                now,
                mission_group_id: req.mission_group_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmMultiGroupMissionList => {
            let Some(req) =
                dtnext_contract::request::TemplateActivityConfirmMissionRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::ConfirmMultiGroupMissionList {
                    uid: uid_for_shard,
                    now,
                    mission_ids: req.mission_ids.unwrap_or_default(),
                    mission_group_ids: req.mission_group_ids.unwrap_or_default(),
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ExchangeMissionRewards => {
            let Some(req) =
                dtnext_contract::request::ExchangeMissionRewardsRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ExchangeMissionRewards {
                uid: uid_for_shard,
                now,
                target_rewards_id: req.target_rewards_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SyncNormalGacha => {
            if dtnext_contract::request::SyncNormalGachaRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitSync {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::FinishNormalGacha => {
            let Some(req) = dtnext_contract::request::FinishNormalGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitFinish {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::NormalGacha => {
            let Some(req) = dtnext_contract::request::NormalGachaRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            // 特殊招募池不属于普通标签；尚无活动规则时明确拒绝而非忽略。
            if !matches!(req.special_tag_id.unwrap_or(0), -1 | 0) {
                return Ok(bad_request());
            }
            let (slot_id, tag_list, duration) = (req.slot_id, req.tag_list, req.duration);
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitNormal {
                uid: uid_for_shard,
                now,
                slot_id,
                tag_list,
                duration,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BoostNormalGacha => {
            let Some(req) = dtnext_contract::request::BoostNormalGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if req.buy.unwrap_or(0) != 0 {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitBoost {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CancelNormalGacha => {
            let Some(req) = dtnext_contract::request::CancelNormalGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitCancel {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BuyRecruitSlot => {
            let Some(req) = dtnext_contract::request::BuyRecruitSlotRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitBuySlot {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2CreateGame => {
            let Some(req) =
                dtnext_contract::request::RoguelikeTopicCreateGameRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2CreateGame {
                uid: uid_for_shard,
                now,
                theme: req.theme,
                mode: req.mode,
                mode_grade: req.mode_grade,
                predefined_id: req.predefined_id,
                activity_id: req.activity_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ChooseInitialRelic => {
            let Some(req) =
                dtnext_contract::request::RoguelikeSelectInitialRelicRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ChooseInitialRelic {
                uid: uid_for_shard,
                now,
                select: req.select,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ChooseInitialExploreTool => {
            let Some(req) =
                dtnext_contract::request::RoguelikeSelectInitialExploreToolRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::Rlv2ChooseInitialExploreTool {
                    uid: uid_for_shard,
                    now,
                    select: req.select,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ChooseInitialRecruitSet => {
            let Some(req) =
                dtnext_contract::request::RoguelikeSelectInitialRecruitSetRequest::parse(&body)
                    .ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::Rlv2ChooseInitialRecruitSet {
                    uid: uid_for_shard,
                    now,
                    select: req.select,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2GiveUpGame => {
            if dtnext_contract::request::RoguelikeTopicGiveUpGameRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2GiveUpGame {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2FinishEvent => {
            if dtnext_contract::request::RoguelikeFinishEventRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2FinishEvent {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ConfirmPredict => {
            if dtnext_contract::request::RoguelikeConfirmPredictRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ConfirmPredict {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ReadEndingChange => {
            if dtnext_contract::request::RoguelikeReadEndingChangeRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ReadEndingChange {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2SetPinned => {
            let Ok(request) = dtnext_contract::request::RoguelikePinTopicRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2SetPinned {
                uid: uid_for_shard,
                now,
                id: request.id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2MoveAndBattleStart => {
            let Ok(request) = dtnext_contract::request::RoguelikeStartBattleRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let to = request.to;
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2MoveAndBattleStart {
                uid: uid_for_shard,
                now,
                to,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2MoveTo => {
            let Ok(request) = dtnext_contract::request::RoguelikeMoveToRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let to = request.to;
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2MoveTo {
                uid: uid_for_shard,
                now,
                to,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2SelectChoice => {
            let Ok(request) = dtnext_contract::request::RoguelikeSelectChoiceRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let choice = request.choice;
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2SelectChoice {
                uid: uid_for_shard,
                now,
                choice,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ActiveRecruitTicket => {
            let Ok(request) =
                dtnext_contract::request::RoguelikeActivateTicketRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::Rlv2ActiveRecruitTicket {
                    uid: uid_for_shard,
                    now,
                    id: request.id,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2RecruitChar => {
            let Ok(request) = dtnext_contract::request::RoguelikeRecruitCharRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2RecruitChar {
                uid: uid_for_shard,
                now,
                ticket_index: request.ticket_index,
                option_id: request.option_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2CloseRecruitTicket => {
            let Ok(request) = dtnext_contract::request::RoguelikeCloseTicketRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2CloseRecruitTicket {
                uid: uid_for_shard,
                now,
                id: request.id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }

        Handler::Rlv2DiceChoice => {
            let Ok(request) = dtnext_contract::request::RoguelikeDiceChoiceRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2DiceChoice {
                uid: uid_for_shard,
                now,
                choice: request.choice,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2GameSettle => {
            let Ok(_request) =
                dtnext_contract::request::RoguelikeTopicGameSettleRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2GameSettle {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ShopAction => {
            let Ok(request) = dtnext_contract::request::RoguelikeShopActionRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ShopAction {
                uid: uid_for_shard,
                now,
                buy: request.buy.unwrap_or_default(),
                recycle: request.recycle.unwrap_or_default(),
                leave: request.leave.unwrap_or(0) != 0,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2BuyGoods => {
            let Ok(request) = dtnext_contract::request::RoguelikeShopBuyGoodsRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ShopAction {
                uid: uid_for_shard,
                now,
                buy: request.select,
                recycle: Vec::new(),
                leave: request.leave.unwrap_or(0) != 0,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2LeaveShop => {
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ShopAction {
                uid: uid_for_shard,
                now,
                buy: Vec::new(),
                recycle: Vec::new(),
                leave: true,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2RefreshShop => {
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2RefreshShop {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ShopBattleStart => {
            let Ok(_request) = dtnext_contract::request::RoguelikeShopBattleRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ShopBattleStart {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2BankPut => {
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2BankPut {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2BankWithdraw => {
            let Ok(request) = dtnext_contract::request::RoguelikeBankWithdrawRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2BankWithdraw {
                uid: uid_for_shard,
                now,
                count: request.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ConfirmTraderReturn => {
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| {
                ShardRequest::Rlv2ConfirmTraderReturn {
                    uid: uid_for_shard,
                    now,
                    reply,
                }
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ConfirmZoneReward => {
            let Ok(request) = dtnext_contract::request::RoguelikeZoneRewardRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ConfirmZoneReward {
                uid: uid_for_shard,
                now,
                item_type: request.item_type,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2RerollNode => {
            let Ok(request) = dtnext_contract::request::RoguelikeRollNodeRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2RerollNode {
                uid: uid_for_shard,
                now,
                node_index: request.node_index,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2BattleFinish => {
            let Ok(request) = dtnext_contract::request::RoguelikeFinishBattleRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let data = request.data;
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2BattleFinish {
                uid: uid_for_shard,
                now,
                data,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2ChooseBattleReward => {
            let Ok(request) = dtnext_contract::request::RoguelikeSelectRewardRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2ChooseBattleReward {
                uid: uid_for_shard,
                now,
                index: request.index,
                sub: request.sub,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2FinishBattleReward => {
            if dtnext_contract::request::RoguelikeFinishRewardRequest::parse(&body).is_err() {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Rlv2FinishBattleReward {
                uid: uid_for_shard,
                now,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RefreshTags => {
            let Some(req) = dtnext_contract::request::RefreshTagsGachaRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RecruitRefreshTags {
                uid: uid_for_shard,
                now,
                slot_id: req.slot_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RetroUnlockBlock => {
            let Some(req) =
                dtnext_contract::request::RetroUnlockRetroBlockRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RetroUnlockBlock {
                uid: uid_for_shard,
                now,
                retro_id: req.retro_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RetroTrailReward => {
            let Some(req) = dtnext_contract::request::RetroTrailRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RetroTrailReward {
                uid: uid_for_shard,
                now,
                retro_id: req.retro_id,
                reward_id: req.reward_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::RetroPassReward => {
            let Some(req) = dtnext_contract::request::RetroGetPassRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::RetroPassReward {
                uid: uid_for_shard, now, retro_id: req.retro_id, activity_id: req.activity_id, reply,
            }).await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildGetSpCharMissionReward => {
            let Some(req) =
                dtnext_contract::request::GetSpCharMissionRewardRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SpCharMissionReward {
                uid: uid_for_shard,
                now,
                char_id: req.char_id,
                mission_id: req.mission_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildAddonStoryUnlock => {
            let Some(req) =
                dtnext_contract::request::HandBookUnlockStoryCharBuildRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::AddonStoryUnlock {
                uid: uid_for_shard,
                now,
                char_id: req.char_id,
                story_id: req.story_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::CharBuildUpgradeSpecialization => {
            let Some(req) =
                dtnext_contract::request::CharBuildUpgradeSpecializationRequest::parse(&body).ok()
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
        Handler::CharBuildCompleteUpgradeSpecialization => {
            let Some(_req) =
                dtnext_contract::request::CharBuildCompleteUpgradeSpecializationRequest::parse(
                    &body,
                )
                .ok()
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
        Handler::ServerTime | Handler::ServerTimeAuth | Handler::GalleryThumbnail => Ok(not_found(&method, &path)),
    }
}

/// 活动动态路由仍使用各自生成的请求契约；嵌套战斗统计交规则层完整校验。
fn april_fool_args(family: &str, action: &str, body: &[u8]) -> Option<serde_json::Value> {
    use dtnext_contract::request;

    macro_rules! battle_start {
        ($request:ty) => {{
            let req = <$request>::parse(body).ok()?;
            Some(serde_json::json!({"stageId": req.stage_id}))
        }};
    }
    macro_rules! battle_finish {
        ($request:ty) => {{
            let req = <$request>::parse(body).ok()?;
            if !req.battle_data.is_object() {
                return None;
            }
            Some(serde_json::json!({"data": req.data, "battleData": req.battle_data}))
        }};
    }

    match (family, action) {
        ("act3fun", "battleStart") => battle_start!(request::Act3FunBattleStartRequst),
        ("act3fun", "battleFinish") => battle_finish!(request::Act3FunBattleFinishRequest),
        ("act4fun", "battleStart") => battle_start!(request::Act4FunBattleStartRequst),
        ("act4fun", "battleFinish") => battle_finish!(request::Act4FunBattleFinishRequest),
        ("act5fun", "battleStart") => battle_start!(request::Act5FunBattleStartRequst),
        ("act5fun", "battleFinish") => battle_finish!(request::Act5FunBattleFinishRequest),
        ("act6fun", "battleStart") => battle_start!(request::Act6FunBattleStartRequest),
        ("act6fun", "battleFinish") => battle_finish!(request::Act6FunBattleFinishRequest),
        ("act7fun", "battleStart") => battle_start!(request::Act7FunBattleStartRequst),
        ("act7fun", "battleFinish") => battle_finish!(request::Act7FunBattleFinishRequest),
        ("act6fun", "recvReward") => {
            let req = request::Act6FunReceiveRewardsRequest::parse(body).ok()?;
            Some(serde_json::json!({"rewardId": req.reward_id}))
        }
        ("act4fun", "liveSettle") => {
            let req = request::Act4FunLiveSettleRequest::parse(body).ok()?;
            if !req.process.is_array() {
                return None;
            }
            Some(serde_json::json!({"liveId": req.live_id, "process": req.process}))
        }
        ("act4fun", "recvMission") => {
            request::Act4FunReceiveMissionRequest::parse(body).ok()?;
            Some(serde_json::json!({}))
        }
        _ => None,
    }
}

/// 从契约表解析 (method, path) → endpoint；只返回已实现端点。
fn contract_endpoint(method: &Method, path: &str) -> Option<&'static dtnext_contract::Endpoint> {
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

/// 合并所有分片的真实账号索引，包含尚未快照及离线的玩家。
async fn social_player_ids(state: &ServerState) -> Result<Vec<String>, Response<Full<Bytes>>> {
    let mut ids = std::collections::BTreeSet::new();
    for index in 0..state.shard_count() {
        let handle = state.shard_handle_at(index).ok_or_else(service_unavailable)?;
        let (reply, receiver) = tokio::sync::oneshot::channel();
        handle.send(ShardRequest::SocialPlayerIds { reply })
            .map_err(|_| service_unavailable())?;
        let out = receiver.await.map_err(|_| service_unavailable())?;
        let bytes = match out {
            Ok(out) => out.bytes,
            Err(err) => return Err(shard_reply(Some(Err(err)), 200)),
        };
        let shard_ids: Vec<String> = serde_json::from_slice(&bytes)
            .map_err(|_| service_unavailable())?;
        ids.extend(shard_ids);
    }
    Ok(ids.into_iter().collect())
}

/// 按请求顺序读取真实账号资料；任一失败则完整保留错误，不返回半截列表。
async fn social_profiles(
    state: &ServerState,
    uids: &[String],
) -> Result<Vec<Vec<u8>>, Response<Full<Bytes>>> {
    social_profiles_with(state, uids, None, &[]).await
}

async fn social_read(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    let out = send_to_shard(state, uid, |reply| ShardRequest::SocialRead {
        uid: uid.to_string(),
        now,
        reply,
    })
    .await
    .ok_or_else(service_unavailable)?;
    match out {
        Ok(reply) => serde_json::from_slice(&reply.bytes).map_err(|_| service_unavailable()),
        Err(err) => Err(shard_reply(Some(Err(err)), 200)),
    }
}
async fn social_command(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: &str,
    args: serde_json::Value,
    take_delta: bool,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    let out = send_to_shard(state, uid, |reply| ShardRequest::SocialCommand {
        uid: uid.to_string(),
        now,
        action: action.to_string(),
        args,
        take_delta,
        reply,
    })
    .await
    .ok_or_else(service_unavailable)?;
    match out {
        Ok(reply) => serde_json::from_slice(&reply.bytes).map_err(|_| service_unavailable()),
        Err(err) => Err(shard_reply(Some(Err(err)), 200)),
    }
}
async fn social_drain(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<(), Response<Full<Bytes>>> {
    let source = social_read(state, uid, now).await?;
    if let Some(events) = source.get("outbox").and_then(serde_json::Value::as_object) {
        for (id, event) in events.iter().take(32) {
            let target = event
                .get("target")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(service_unavailable)?;
            social_command(state, target, now, "receive", event.clone(), false).await?;
            social_command(state, uid, now, "ack", serde_json::json!({"id":id}), false).await?;
        }
    }
    Ok(())
}
async fn social_reconcile(state: &ServerState, uid: &str, now: i64) {
    let has_request = state.social().read(|s| !s.requests(uid).is_empty());
    if social_command(
        state,
        uid,
        now,
        "flag",
        serde_json::json!({"hasRequest":has_request}),
        false,
    )
    .await
    .is_err()
    {
        tracing::warn!(uid, "social flag reconciliation deferred");
    }
    if social_drain(state, uid, now).await.is_err() {
        tracing::warn!(uid, "social outbox delivery deferred");
    }
}
fn social_command_delta(value: &serde_json::Value) -> Vec<u8> {
    let delta = value
        .get("delta")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({"modified":{},"deleted":{}}));
    let bytes = serde_json::to_vec(&delta).unwrap_or_else(|_| b"{}".to_vec());
    bytes
        .get(1..bytes.len().saturating_sub(1))
        .unwrap_or(b"")
        .to_vec()
}

async fn building_visitor_snapshot(
    state: &ServerState,
    uid: &str,
    now: i64,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    let value = social_command(state, uid, now, "buildingVisitors", serde_json::Value::Null, false).await?;
    value.get("data").filter(|value| value.is_object()).cloned().ok_or_else(service_unavailable)
}

fn building_visitor_records(snapshot: &serde_json::Value, key: &str) -> Vec<(String, i64)> {
    let mut records: Vec<(String, i64)> = snapshot.get(key)
        .and_then(serde_json::Value::as_object).into_iter().flatten()
        .filter_map(|(uid, ts)| Some((uid.clone(), ts.as_i64()?))).collect();
    records.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    records
}

async fn building_visitor_profiles(
    state: &ServerState,
    visitors: &[(String, i64)],
) -> Result<Vec<(serde_json::Value, i64)>, Response<Full<Bytes>>> {
    let ids: Vec<String> = visitors.iter().map(|(uid, _)| uid.clone()).collect();
    let profiles = social_profiles(state, &ids).await?;
    profiles.into_iter().zip(visitors).map(|(profile, (_, ts))| {
        serde_json::from_slice(&profile).map(|profile| (profile, *ts)).map_err(|_| service_unavailable())
    }).collect()
}

async fn social_profiles_for(
    state: &ServerState,
    viewer: &str,
    now: i64,
    uids: &[String],
    sort_keys: &[String],
) -> Result<Vec<Vec<u8>>, Response<Full<Bytes>>> {
    let snapshot = social_read(state, viewer, now).await?;
    let context = serde_json::from_value(
        snapshot
            .get("context")
            .cloned()
            .ok_or_else(service_unavailable)?,
    )
    .map_err(|_| service_unavailable())?;
    social_profiles_with(state, uids, Some(context), sort_keys).await
}
async fn social_profiles_with(
    state: &ServerState,
    uids: &[String],
    context: Option<dtnext_shard::SocialProfileContext>,
    sort_keys: &[String],
) -> Result<Vec<Vec<u8>>, Response<Full<Bytes>>> {
    let mut profiles = Vec::with_capacity(uids.len());
    for uid in uids {
        let out = send_to_shard(state, uid, |reply| ShardRequest::SocialProfile {
            uid: uid.clone(),
            require_existing: true,
            context: context.clone(),
            sort_keys: sort_keys.to_vec(),
            reply,
        })
        .await
        .ok_or_else(service_unavailable)?;
        match out {
            Ok(reply) => profiles.push(reply.bytes.to_vec()),
            Err(err) => return Err(shard_reply(Some(Err(err)), 200)),
        }
    }
    Ok(profiles)
}

/// 把一堆已经是合法 JSON 的片段按原样拼成数组（好友名片）。
fn json_array(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + items.iter().map(Vec::len).sum::<usize>() + items.len());
    out.push(b'[');
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        if item.is_empty() {
            out.extend_from_slice(b"null");
        } else {
            out.extend_from_slice(item);
        }
    }
    out.push(b']');
    out
}

/// 社交响应里的字符串/整数数组字段。
fn json_serialize<T: serde::Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_else(|_| b"[]".to_vec())
}

/// 好友简要信息 {uid, friendAlias}（getFriendAndRequestSendList 的 friendsList 元素）。
fn friend_simple_json(friend: &dtnext_social::Friend) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"{\"uid\":");
    out.extend_from_slice(&json_serialize(&friend.uid));
    out.extend_from_slice(b",\"friendAlias\":");
    out.extend_from_slice(&json_serialize(&friend.alias));
    out.push(b'}');
    out
}

/// 社交业务拒绝（缺参/重复申请/冷却）：400 + 动态文案，线上 code 仍是 BAD_REQUEST。
fn social_bad_request(msg: &str) -> Response<Full<Bytes>> {
    json_status(
        StatusCode::BAD_REQUEST,
        dtnext_contract::errors::body_with_msg(dtnext_contract::errors::RULE_BAD_REQUEST, msg),
    )
}

/// 社交规则拒绝 → 400。
fn social_reject(reject: &dtnext_social::SocialReject) -> Response<Full<Bytes>> {
    social_bad_request(&reject.message())
}

/// 把分片返回的 delta 内层片段包进社交响应体；分片错误/不可用原样透传。
fn social_delta_reply(
    out: Option<ShardResult>,
    encode: impl FnOnce(&[u8]) -> Vec<u8>,
) -> Response<Full<Bytes>> {
    match out {
        Some(Ok(reply)) => json_ok(encode(&reply.bytes)),
        Some(Err(err)) => json_status(
            StatusCode::from_u16(err.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
            err.body.to_vec(),
        ),
        None => service_unavailable(),
    }
}

/// 好友 uid 列表（社交关系存储，调用方不在好友图里 → 空）。
fn social_friend_ids(state: &ServerState, uid: &str) -> Vec<String> {
    state.social().read(|social| social.friend_ids(uid))
}

/// 好友名片 JSON 列表（按好友图顺序；解析失败的条目跳过）。
async fn social_friend_profiles(state: &ServerState, uid: &str) -> Vec<serde_json::Value> {
    let ids = social_friend_ids(state, uid);
    if ids.is_empty() {
        return Vec::new();
    }
    let Ok(raw) = social_profiles(state, &ids).await else {
        return Vec::new();
    };
    raw.into_iter()
        .filter_map(|bytes| serde_json::from_slice(&bytes).ok())
        .collect()
}

/// 名片字段（缺字段 → 协议默认值）。
fn profile_text(profile: &serde_json::Value, key: &str) -> String {
    profile
        .get(key)
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .to_string()
}

fn profile_i64(profile: &serde_json::Value, key: &str) -> i64 {
    profile
        .get(key)
        .and_then(|value| value.as_i64())
        .unwrap_or(0)
}
/// 从名片里按客户端排序键裁剪字段（uid 必带；不存在的键静默跳过，与参考实现 pickLoose 一致）。
fn profile_pick(profile: &serde_json::Value, keys: &[String]) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    out.insert(
        "uid".to_string(),
        profile
            .get("uid")
            .cloned()
            .unwrap_or(serde_json::Value::Null),
    );
    for key in keys {
        if key.starts_with("activity.") {
            let parts:Vec<_>=key.split('.').collect();
            if parts.len()==3 {
                if let Some(value)=profile.get("activity").and_then(|v|v.get(parts[1])).and_then(|v|v.get(parts[2])) {
                    let activity=out.entry("activity".to_string()).or_insert_with(||serde_json::json!({}));
                    if let Some(object)=activity.as_object_mut(){
                        let family=object.entry(parts[1].to_string()).or_insert_with(||serde_json::json!({}));
                        if let Some(object)=family.as_object_mut(){object.insert(parts[2].to_string(),value.clone());}
                    }
                }
            }
            continue;
        }
        if let Some(value) = profile.get(key) {
            out.insert(key.clone(), value.clone());
        }
    }
    serde_json::Value::Object(out)
}

/// getClueFriendList 的线索好友条目。
fn clue_friend_entry(profile: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "uid": profile_text(profile, "uid"),
        "nickName": profile_text(profile, "nickName"),
        "nickNumber": profile_text(profile, "nickNumber"),
        "level": profile_i64(profile, "level"),
    })
}

/// getRecentVisitors 的访客条目。
fn recent_visitor_entry(profile: &serde_json::Value, ts: i64) -> serde_json::Value {
    serde_json::json!({
        "uid": profile_text(profile, "uid"),
        "nickName": profile_text(profile, "nickName"),
        "nickNumber": profile_text(profile, "nickNumber"),
        "secretary": profile_text(profile, "secretary"),
        "secretarySkinId": profile_text(profile, "secretarySkinId"),
        "level": profile_i64(profile, "level"),
        "ts": ts,
    })
}

/// getInfoShareReward 的 VisitorInfo 条目；头像与秘书沿用真实名片，时间来自访问事实。
fn info_share_visitor_entry(profile: &serde_json::Value, ts: i64) -> serde_json::Value {
    let secretary = profile_text(profile, "secretary");
    serde_json::json!({
        "uid": profile_text(profile, "uid"),
        "nickName": profile_text(profile, "nickName"),
        "nickNumber": profile_text(profile, "nickNumber"),
        "level": profile_i64(profile, "level"),
        "alias": serde_json::Value::Null,
        "ts": ts,
        "avatar": profile.get("avatar").cloned().unwrap_or(serde_json::Value::Null),
        "secretary": secretary,
        "secretarySkinId": profile_text(profile, "secretarySkinId"),
        "secretarySkinSp": profile.get("secretarySkinSp").and_then(serde_json::Value::as_bool).unwrap_or(false),
    })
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

/// `/user` 的 SDK 兼容域；与带 secret header 的玩家业务端点分开处理。
fn is_user_sdk_handler(handler: Handler) -> bool {
    matches!(
        handler,
        Handler::UserAuth
            | Handler::UserLogin
            | Handler::UserAuthenticateIdentity
            | Handler::UserCheckIdCard
            | Handler::UserUpdateAgreement
            | Handler::UserSendSmsCode
            | Handler::UserLoginBySmsCode
            | Handler::UserChangePassword
            | Handler::UserChangePhone
            | Handler::UserChangePhoneCheck
            | Handler::UserRegister
            | Handler::UserGuestLogin
    )
}

/// PC 2.7.91 `HGSDK.ResultCode.UNKNOWN`。SDK 整数结果不使用游戏业务的 ExaminResultType。
const USER_SDK_UNSUPPORTED: i64 = 65_535;
const USER_SDK_UNSUPPORTED_MESSAGE: &str =
    "本地开发服务不提供官方账号注册、短信、实名、改密、改绑或官方协议确认";

/// SDK 的旧契约曾为 lenient，不能用解析失败后的默认对象继续登录。
/// 请求 captcha 在 PC 2.7.91 是 string，响应 captcha 才是 JObject。
fn user_sdk_request(
    handler: Handler,
    bytes: &[u8],
) -> Result<dtnext_contract::Body, dtnext_contract::BodyError> {
    let body = dtnext_contract::Body::parse(bytes, dtnext_contract::BodyMode::StrictObject)?;
    let fields: &[&'static str] = match handler {
        Handler::UserAuth | Handler::UserUpdateAgreement | Handler::UserChangePhoneCheck => &["token"],
        Handler::UserLogin => &["account", "password", "deviceId", "platform", "captcha"],
        Handler::UserAuthenticateIdentity => &["token", "name", "idCardNum", "captcha"],
        Handler::UserCheckIdCard => &["token", "idCardNum"],
        Handler::UserSendSmsCode => &["account", "captcha"],
        Handler::UserLoginBySmsCode => &["account", "smsCode", "deviceId", "platform", "captcha"],
        Handler::UserChangePassword => &["token", "newPassword", "phoneCode"],
        Handler::UserChangePhone => &["token", "phoneCode", "newPhone", "newPhoneCode"],
        Handler::UserRegister => &[
            "account", "password", "smsCode", "deviceId", "platform", "captcha",
        ],
        Handler::UserGuestLogin => &["deviceId", "captcha"],
        _ => return Err(dtnext_contract::BodyError::Malformed),
    };
    for &field in fields {
        body.string(&[field])?;
    }
    if handler == Handler::UserSendSmsCode {
        body.i64(&["type"])?;
    }
    Ok(body)
}

/// 只提供配置账号的本地会话。没有账号库或外部服务，不能声称任何官方操作成功。
/// `/account/login` 的 single/dev 游戏接入语义不在这里改动。
fn user_sdk_response(
    handler: Handler,
    bytes: &[u8],
    state: &ServerState,
    now: i64,
) -> Response<Full<Bytes>> {
    let Ok(body) = user_sdk_request(handler, bytes) else {
        return bad_request();
    };
    match handler {
        Handler::UserAuth => {
            let Ok(Some(token)) = body.string(&["token"]) else {
                return unauthorized();
            };
            // sdk_uid 的旧兼容回退会把任意 token 当固定账号，不能用来验证会话。
            if state.authenticate(Some(&state.uid), Some(&token)).is_none() {
                return unauthorized();
            }
            json_ok(
                serde_json::json!({
                    "uid": state.uid, "isAuthenticate": false, "isMinor": false,
                    "isGuest": true, "needAuthenticate": false,
                    "isLatestUserAgreement": false, "localOnly": true,
                })
                .to_string()
                .into_bytes(),
            )
        }
        Handler::UserLogin => {
            let account = body.string(&["account"]).ok().flatten().unwrap_or_default();
            let password = body.string(&["password"]).ok().flatten().unwrap_or_default();
            if account != state.uid {
                return json_ok(br#"{"result":4}"#.to_vec());
            }
            if state.authenticate(Some(&account), Some(&password)).is_none() {
                return json_ok(br#"{"result":1}"#.to_vec());
            }
            // LoginResponse 的 issuedAt/expiresIn 是 DateTime；保持缺省，不写入整数秒。
            json_ok(
                serde_json::json!({
                    "result": 0, "uid": state.uid, "role": 1, "token": state.secret,
                    "isAuthenticate": false, "isMinor": false, "needAuthenticate": false,
                    "isLatestUserAgreement": false, "localOnly": true,
                })
                .to_string()
                .into_bytes(),
            )
        }
        Handler::UserGuestLogin => json_ok(
            serde_json::json!({
                "result": 0, "message": "仅本地开发会话", "uid": state.uid,
                "role": 1, "token": state.secret, "issueAt": now,
                "expiresIn": now.saturating_add(2_592_000),
                "isLatestUserAgreement": false, "captchaTips": "", "localOnly": true,
            })
            .to_string()
            .into_bytes(),
        ),
        _ => json_ok(user_sdk_unsupported_body(handler)),
    }
}

fn user_sdk_unsupported_body(handler: Handler) -> Vec<u8> {
    // 只写各客户端响应类实际声明的说明字段；拒绝响应不返回 uid/token 或认证成功标志。
    let value = match handler {
        Handler::UserAuthenticateIdentity | Handler::UserCheckIdCard => serde_json::json!({
            "result": USER_SDK_UNSUPPORTED, "message": USER_SDK_UNSUPPORTED_MESSAGE,
        }),
        Handler::UserSendSmsCode => serde_json::json!({
            "result": USER_SDK_UNSUPPORTED, "code": "LOCAL_SERVICE_UNSUPPORTED",
        }),
        Handler::UserRegister
        | Handler::UserChangePassword
        | Handler::UserChangePhone
        | Handler::UserChangePhoneCheck => serde_json::json!({
            "result": USER_SDK_UNSUPPORTED, "errMsg": USER_SDK_UNSUPPORTED_MESSAGE,
        }),
        _ => serde_json::json!({"result": USER_SDK_UNSUPPORTED}),
    };
    value.to_string().into_bytes()
}

fn unauthorized() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::MISSING_SECRET)
}

/// 解析 upgradeChar 的 expMats（`[{id,count}]`；非数组视为畸形，返回 None）。
fn parse_exp_mats(value: &serde_json::Value) -> Option<Vec<(String, i64)>> {
    if value.is_null() {
        return Some(Vec::new());
    }
    let items = value.as_array()?;
    let mut out: Vec<(String, i64)> = Vec::new();
    for item in items {
        let id = item.get("id").and_then(serde_json::Value::as_str)?;
        let count = item
            .get("count")
            .and_then(serde_json::Value::as_i64)?;
        if count <= 0 {
            return None;
        }
        match out.iter_mut().find(|(existing, _)| existing == id) {
            Some((_, total)) => *total = total.checked_add(count)?,
            None => out.push((id.to_string(), count)),
        }
    }
    Some(out)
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

/// 邮件请求里的 type 字段（枚举名或序号；null / 缺省视为不限制类型）。
fn mail_type_text(value: &serde_json::Value) -> Result<Option<String>, ()> {
    if value.is_null() {
        return Ok(None);
    }
    let text = match value {
        serde_json::Value::String(text) => text.trim().to_owned(),
        serde_json::Value::Number(num) => num.as_i64().ok_or(())?.to_string(),
        _ => return Err(()),
    };
    let name = match text.as_str() {
        "0" | "FROM_PERSON" => "FROM_PERSON",
        "1" | "FROM_SYSTEM" => "FROM_SYSTEM",
        "2" | "SURVEY" => "SURVEY",
        _ => return Err(()),
    };
    Ok(Some(name.to_owned()))
}

/// 危机合约战斗请求里的「是否使用助战」（`assistFriend` 非 null / 非空串）。
///
/// 客户端 `CrisisV1/V2BattleStartRequest` 继承 `CrisisStartBattleBaseRequest`（含 `squad` /
/// `assistFriend`），但契约只声明了 `stageId` / `rune`（V2 为 `mapId` / `runeSlots`）——
/// 与 V2 battleFinish 的 raw body 提取同法，从原始 JSON 只读取该继承字段，不改契约形状。
fn battle_assist_used(body: &[u8]) -> bool {
    let Ok(raw) = serde_json::from_slice::<serde_json::Value>(body) else {
        return false;
    };
    match raw.get("assistFriend") {
        None | Some(serde_json::Value::Null) => false,
        Some(serde_json::Value::String(text)) => !text.is_empty(),
        Some(_) => true,
    }
}

/// 指定状态码的按需 gzip JSON 响应。
fn json_encoded_status(status: StatusCode, body: Bytes, gzip: bool) -> Response<Full<Bytes>> {
    let mut builder = Response::builder().status(status).header(
        hyper::header::CONTENT_TYPE,
        "application/json; charset=utf-8",
    );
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

/// Appstore 支付三端点（客户端不走，参考实现同样回固定体）。
const PAY_APPSTORE_STUB: &[u8] = br#"{"result":0,"playerDataDelta":{"modified":{},"deleted":{}}}"#;

fn json_ok(body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header(
            hyper::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
        .body(Full::new(Bytes::from(body)))
        .expect("valid response")
}

fn json_status(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(
            hyper::header::CONTENT_TYPE,
            "application/json; charset=utf-8",
        )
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
