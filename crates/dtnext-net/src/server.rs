use std::convert::Infallible;
use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::{Body as HttpBody, Incoming};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;

use dtnext_contract::{time_response, Handler};
use dtnext_core::Clock;
use dtnext_rules::vec_break::Version as VecBreakVersion;
use dtnext_shard::{Act5D1Action, ClueOp, ShardRequest, ShardResult, TeamQuestCommand};

use crate::state::ServerState;

const CRISIS_V1_PERMANENT_STAGE_TYPE: i64 = 1;

#[path = "act12side_routes.rs"]
mod act12side_routes;

#[path = "act24side_routes.rs"]
mod act24side_routes;

#[path = "act13side_routes.rs"]
mod act13side_routes;

#[path = "act17side_routes.rs"]
mod act17side_routes;

#[path = "act20side_routes.rs"]
mod act20side_routes;

#[path = "act21side_routes.rs"]
mod act21side_routes;

#[path = "act29side_routes.rs"]
mod act29side_routes;

#[path = "act3d0_routes.rs"]
mod act3d0_routes;

#[path = "story_collection_legacy_routes.rs"]
mod story_collection_legacy_routes;

#[path = "act35side_routes.rs"]
mod act35side_routes;

#[path = "act38side_routes.rs"]
mod act38side_routes;

#[path = "act42side_routes.rs"]
mod act42side_routes;

#[path = "act44side_routes.rs"]
mod act44side_routes;
#[path = "act45side_routes.rs"]
mod act45side_routes;
#[path = "act27side_routes.rs"]
mod act27side_routes;

#[path = "act46side_routes.rs"]
mod act46side_routes;

#[path = "act54side_routes.rs"]
mod act54side_routes;

#[path = "act25side_routes.rs"]
mod act25side_routes;

#[path = "activity_mission_routes.rs"]
mod activity_mission_routes;

#[path = "arcade_routes.rs"]
mod arcade_routes;

#[path = "act_dp_routes.rs"]
mod act_dp_routes;

#[path = "act12d6_routes.rs"]
mod act12d6_routes;

#[path = "act42d0_routes.rs"]
mod act42d0_routes;

#[path = "team_quest_routes.rs"]
mod team_quest_routes;

#[path = "boss_rush_routes.rs"]
mod boss_rush_routes;

#[path = "football_routes.rs"]
mod football_routes;
#[path = "halfidle_routes.rs"]
mod halfidle_routes;

#[path = "interlock_routes.rs"]
mod interlock_routes;

#[path = "mainline_bp_routes.rs"]
mod mainline_bp_routes;
#[path = "fifth_anniv_routes.rs"]
mod fifth_anniv_routes;

#[path = "arkodc_routes.rs"]
mod arkodc_routes;

#[path = "external_pay/mod.rs"]
pub(crate) mod external_pay;

#[path = "social_routes.rs"]
mod social_routes;

#[path = "assist_routes.rs"]
pub(crate) mod assist_routes;

#[path = "shop_routes.rs"]
mod shop_routes;

#[path = "autochess_routes.rs"]
mod autochess_routes;
#[path = "autochess_verify1_routes.rs"]
mod autochess_verify1_routes;
#[path = "enemy_duel_routes.rs"]
mod enemy_duel_routes;
#[path = "multiplay_routes.rs"]
mod multiplay_routes;
#[path = "multiplay_v3_routes.rs"]
mod multiplay_v3_routes;
#[path = "multiplay_verify2_routes.rs"]
mod multiplay_verify2_routes;

#[path = "rlv2_routes.rs"]
mod rlv2_routes;
#[path = "sandbox_v2_routes.rs"]
mod sandbox_v2_routes;
#[path = "sandbox_v3_routes.rs"]
mod sandbox_v3_routes;

/// 启动 HTTP 服务：接受连接并为每个连接起一个 task。
pub async fn serve(
    listener: TcpListener,
    clock: Clock,
    state: Arc<ServerState>,
    assets: Option<Arc<crate::assets::Distribution>>,
    plugins: Option<Arc<crate::plugin_delivery::PluginDelivery>>,
    client_lua_console: bool,
) -> std::io::Result<()> {
    let local_game = listener.local_addr()?.ip() == std::net::Ipv4Addr::LOCALHOST;
    loop {
        let (stream, peer) = listener.accept().await?;
        let io = TokioIo::new(stream);
        let clock = clock;
        let state = Arc::clone(&state);
        let assets = assets.clone();
        let plugins = plugins.clone();
        tokio::spawn(async move {
            let service = service_fn(move |req| {
                let state = Arc::clone(&state);
                let assets = assets.clone();
                let plugins = plugins.clone();
                async move {
                    if req.uri().path() == "/dtnext/client-lua-console/v1" {
                        let allowed = local_game
                            && client_lua_console
                            && peer.ip().is_loopback()
                            && req.method() == http::Method::HEAD;
                        let builder = Response::builder().header(http::header::CACHE_CONTROL, "no-store");
                        let builder = if allowed {
                            builder.status(204).header("X-DTNext-Lua-Console", "1")
                        } else {
                            builder.status(404)
                        };
                        let body = Full::new(Bytes::new()).map_err(|never| match never {}).boxed_unsync();
                        return Ok(builder.body(body).expect("client console capability response"));
                    }
                    if let Some(plugins) = plugins {
                        if let Some(response) = crate::plugin_delivery::PluginDelivery::route(plugins, &req).await {
                            return Ok(response);
                        }
                    }
                    if let Some(assets) = assets {
                        if let Some(response) = assets.route(&req).await {
                            return Ok(response);
                        }
                    }
                    handle(req, clock, state).await.map(|response| {
                        response.map(|body| body.map_err(|never| match never {}).boxed_unsync())
                    })
                }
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
    if dtnext_core::ops_gold::is_credential_path(req.uri().path())
        || is_account_capture_path(req.uri().path())
        || req.uri().path().starts_with("/pay/external/")
        || req.uri().path() == "/pay/createOrder"
        || matches!(req.uri().path(), "/pixelArt/review" | "/activity/arkhub/getPixelArt" | "/activity/arkhub/pixel")
    {
        let mut draft = crate::capture::CaptureDraft::disabled();
        let mut response = handle_inner(req, clock, state, &mut draft).await?;
        response.headers_mut().insert(hyper::header::CACHE_CONTROL, hyper::header::HeaderValue::from_static("no-store"));
        response.headers_mut().insert(hyper::header::REFERRER_POLICY, hyper::header::HeaderValue::from_static("no-referrer"));
        return Ok(response);
    }
    if !state.capture().enabled() {
        return handle_inner(req, clock, state, &mut crate::capture::CaptureDraft::disabled()).await;
    }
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
            Handler::ArkhubPixel => crate::arkhub::http_download(&state, ts, req.uri().query().unwrap_or_default()).await,
            Handler::ServerTime => json_ok(time_response::server_time_body(ts)),
            Handler::ServerTimeAuth => json_ok(time_response::server_time_body_auth(ts)),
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
    let authority = req.headers().get(hyper::header::HOST).and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<http::uri::Authority>().ok()).filter(|v| !v.as_str().contains('@'));
    let host = authority.as_ref().map_or("", |authority| authority.host());
    let origin = authority.as_ref()
        .map(|authority| format!("{}://{authority}", req.uri().scheme_str().unwrap_or("http"))).unwrap_or_default();
    let external = path.starts_with("/pay/external/");
    let payment_request = external || handler == Handler::PayCreateOrder;
    let external_headers = payment_request.then(|| req.headers().clone());
    let arkhub = path.starts_with("/activity/arkhub/") || handler == Handler::ArkhubReviewPixelArt;
    let pixel_reviewer = handler == Handler::ArkhubReviewPixelArt && state.arkhub_pixel_reviewer(req.headers());
    let multiplay_log = handler == Handler::MultiplayUploadClientLog;
    let sdk_sensitive = is_user_sdk_handler(handler) || handler == Handler::Login;
    let limit = if sdk_sensitive {
        Some(8 * 1024)
    } else if payment_request {
        Some(external_pay::BODY_LIMIT)
    } else if arkhub {
        Some(crate::arkhub::BODY_LIMIT)
    } else if path.starts_with("/gallery/") {
        Some(crate::gallery::BODY_LIMIT)
    } else if multiplay_log {
        Some(multiplay_routes::UPLOAD_BODY_LIMIT)
    } else {
        None
    };
    let body = if let Some(limit) = limit {
        match http_body_util::Limited::new(req.into_body(), limit).collect().await {
            Ok(body) => body.to_bytes(), Err(_) => return Ok(bad_request()),
        }
    } else { read_body(req).await };
    // SDK 请求和客户端诊断日志可能携带个人资料，抓包仅保留请求体字节数。
    if payment_request || sdk_sensitive || handler == Handler::ArkhubSavePixelArt || multiplay_log {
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
        Handler::PayExternalCreate | Handler::PayExternalStatus => {
            Ok(external_pay::authenticated(
                &state, clock.server_time_seconds(), &uid,
                external_headers.as_ref().expect("external headers"), &body,
                handler == Handler::PayExternalCreate,
            ).await)
        }
        Handler::PayExternalNotifyWechat | Handler::PayExternalNotifyAlipay => {
            let channel = if handler == Handler::PayExternalNotifyWechat { "wechat" } else { "alipay" };
            Ok(external_pay::notification(
                &state, clock.server_time_seconds(), channel,
                external_headers.as_ref().expect("external headers"), &body,
            ).await)
        }
        Handler::DefaultActivityShopInfo => {
            let Ok(req) = dtnext_contract::request::ActivityGetShopListRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DefaultActivityShopInfo {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::DefaultActivityExchangeShop => {
            let Ok(req) = dtnext_contract::request::ActivityFirstExchangeShopRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DefaultActivityExchangeShop {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                good_id: req.good_id,
                count: req.count,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TypeAct9d0ReadNews => {
            let Ok(req) = dtnext_contract::request::Act9D0ReadNewsRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act9D0ReadNews {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                news_ids: req.news_ids,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Act24sideAlchemy
        | Handler::Act24sideBattleFinish
        | Handler::Act24sideBattleStart
        | Handler::Act24sideEat
        | Handler::Act24sideGetHuntCollectRewards
        | Handler::Act24sideSetTool => {
            act24side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act13sideClearFlag
        | Handler::Act13sideDailyMissionAccept
        | Handler::Act13sideDailyMissionCancel
        | Handler::Act13sideDailyMissionCommit
        | Handler::Act13sideDailyMissionRandom
        | Handler::Act13sideDailyMissionReplace
        | Handler::Act13sideLongMissionCommit
        | Handler::Act13sideLongMissionCommitBatch => {
            act13side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::DeepSeaPlace
        | Handler::DeepSeaNode
        | Handler::DeepSeaStory
        | Handler::DeepSeaTreasure
        | Handler::DeepSeaTechTreeUnlock
        | Handler::DeepSeaTechTreeActive
        | Handler::DeepSeaChoice
        | Handler::DeepSeaEvent
        | Handler::DeepSeaBranch => {
            act17side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act20sideBattleCar
        | Handler::Act20sideExhibitionCar
        | Handler::Act20sideJudge
        | Handler::Act20sidePick
        | Handler::Act20sideClaimPacks
        | Handler::Act20sideRecycle
        | Handler::Act20sideCompetitionStart
        | Handler::Act20sideCompetitionFinish
        | Handler::Act20sideRetroCompetitionStart
        | Handler::Act20sideRetroCompetitionFinish => {
            act20side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::SiracusaMapAvgItemCardGain
        | Handler::SiracusaMapAvgOptionSelect
        | Handler::SiracusaMapAvgTaskFinish
        | Handler::SiracusaMapCardSelect
        | Handler::SiracusaMapOperaCommentLike
        | Handler::SiracusaMapTaskRingGainReward => {
            act21side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act29sideCommitMelody
        | Handler::Act29sideStartMajorInvest
        | Handler::Act29sideSyncthesize => {
            act29side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act3d0SelectFaction
        | Handler::Act3d0GetGachaInfo
        | Handler::Act3d0GetMilestoneReward
        | Handler::Act3d0Gacha => {
            act3d0_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act5d0GetReward => {
            let Ok(req) = dtnext_contract::request::Act5D0MileStoneRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act5D0ClaimReward {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                reward_id: req.reward_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Act5d1GetInfo
        | Handler::Act5d1GetGoodsList
        | Handler::Act5d1BuyRune
        | Handler::Act5d1BuyGoods => {
            use dtnext_contract::request::{
                Act5D1BuyGoodsRequest, Act5D1BuyRuneRequest, Act5D1GetDetailRequest,
                Act5D1GetGoodsListRequest,
            };

            let action = match handler {
                Handler::Act5d1GetInfo => {
                    let Ok(req) = Act5D1GetDetailRequest::parse(&body) else {
                        return Ok(bad_request());
                    };
                    Act5D1Action::GetInfo {
                        activity_id: req.activity_id,
                        keys: req.keys.unwrap_or_default(),
                    }
                }
                Handler::Act5d1GetGoodsList => {
                    let Ok(req) = Act5D1GetGoodsListRequest::parse(&body) else {
                        return Ok(bad_request());
                    };
                    Act5D1Action::GetGoodsList {
                        activity_id: req.activity_id,
                    }
                }
                Handler::Act5d1BuyRune => {
                    let Ok(req) = Act5D1BuyRuneRequest::parse(&body) else {
                        return Ok(bad_request());
                    };
                    Act5D1Action::BuyRune {
                        activity_id: req.activity_id,
                        stage_id: req.stage_id,
                        rune_id: req.rune_id,
                    }
                }
                Handler::Act5d1BuyGoods => {
                    let Ok(req) = Act5D1BuyGoodsRequest::parse(&body) else {
                        return Ok(bad_request());
                    };
                    Act5D1Action::BuyGoods {
                        activity_id: req.activity_id,
                        good_id: req.good_id,
                        count: req.count,
                    }
                }
                _ => unreachable!("non-act5d1 handler {handler:?}"),
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act5D1 {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                action,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::StoryCollectionLegacyGetReward
        | Handler::StoryCollectionLegacyUnlockStory
        | Handler::StoryCollectionLegacyFinishStory => {
            story_collection_legacy_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status)
                .await
        }
        Handler::ArkOdcBattleStart
        | Handler::ArkOdcBattleFinish
        | Handler::ArkOdcSavePosition
        | Handler::ArkOdcTriggerInteraction
        | Handler::ArkOdcRestart => {
            arkodc_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::EnemyDuelSingleBattleStart
        | Handler::EnemyDuelSingleBattleFinish
        | Handler::EnemyDuelStartMatch
        | Handler::EnemyDuelQueryMatch
        | Handler::EnemyDuelCreateTeam
        | Handler::EnemyDuelJoinTeam
        | Handler::EnemyDuelMultiBattleStart
        | Handler::EnemyDuelMultiBattleFinish => {
            enemy_duel_routes::dispatch(handler, &state, &uid, &body, clock, host).await
        }
        Handler::MultiplayCopySquad
        | Handler::MultiplaySquadFormation
        | Handler::MultiplaySetSquadName
        | Handler::MultiplayCreateTeam
        | Handler::MultiplayJoinTeam
        | Handler::MultiplayGetFriendTeamList
        | Handler::MultiplayStartMatch
        | Handler::MultiplayQueryMatch
        | Handler::MultiplayBattleStart
        | Handler::MultiplayBattleFinish
        | Handler::MultiplayGetForbiddenStatus
        | Handler::MultiplayUploadClientLog => {
            multiplay_routes::dispatch(handler, &state, &uid, &body, clock, host).await
        }
        Handler::MultiplayVerify2GetInfo
        | Handler::MultiplayVerify2SetSquads
        | Handler::MultiplayVerify2CreateTeam
        | Handler::MultiplayVerify2JoinTeam
        | Handler::MultiplayVerify2StartMatch
        | Handler::MultiplayVerify2QueryMatch
        | Handler::MultiplayVerify2BattleStart
        | Handler::MultiplayVerify2BattleFinish
        | Handler::MultiplayVerify2GuideBattleStart
        | Handler::MultiplayVerify2GuideBattleFinish
        | Handler::MultiplayVerify2Report => {
            multiplay_verify2_routes::dispatch(handler, &state, &uid, &body, clock, host).await
        }
        Handler::MultiplayV3GetInfo
        | Handler::MultiplayV3SetSquads
        | Handler::MultiplayV3SetBuff
        | Handler::MultiplayV3UnlockBuff
        | Handler::MultiplayV3ChangeTitle
        | Handler::MultiplayV3ChangePhoto
        | Handler::MultiplayV3CommitAlbum
        | Handler::MultiplayV3CreateTeam
        | Handler::MultiplayV3JoinTeam
        | Handler::MultiplayV3StartMatch
        | Handler::MultiplayV3QueryMatch
        | Handler::MultiplayV3BattleStart
        | Handler::MultiplayV3BattleFinish
        | Handler::MultiplayV3GuideBattleStart
        | Handler::MultiplayV3GuideBattleFinish
        | Handler::MultiplayV3Report
        | Handler::MultiplayV3SettleLike => {
            multiplay_v3_routes::dispatch(handler, &state, &uid, &body, clock, host).await
        }
        Handler::AutoChessSyncInfo
        | Handler::AutoChessSeasonSyncInfo
        | Handler::AutoChessQuitSingleGame
        | Handler::AutoChessSeasonReport
        | Handler::AutoChessCreateTeam
        | Handler::AutoChessJoinTeam
        | Handler::AutoChessStartMatch
        | Handler::AutoChessQueryMatch
        | Handler::AutoChessGetSceneInfo
        | Handler::AutoChessQuitGame
        | Handler::AutoChessSetChessPoolDeploy
        | Handler::AutoChessSetChessPoolDiyChar
        | Handler::AutoChessGetFriendCharAssistList
        | Handler::AutoChessSetChessPoolAssist
        | Handler::AutoChessRemoveChessPoolChar
        | Handler::AutoChessStartGuideBattle
        | Handler::AutoChessFinishGuideBattle
        | Handler::AutoChessMultiBattleStart
        | Handler::AutoChessMultiBattleFinish
        | Handler::AutoChessSettleGame
        | Handler::AutoChessSettleLike
        | Handler::AutoChessGetGoodList
        | Handler::AutoChessBuyGood
        | Handler::AutoChessRecvAccumulativePrize
        | Handler::AutoChessChooseSkin
        | Handler::AutoChessChooseSkinVoice => {
            let legacy_season = endpoint.path.starts_with("/activity/autochessSeason/");
            autochess_routes::dispatch(handler, &state, &uid, &body, clock, host, legacy_season)
                .await
        }
        Handler::AutoChessVerify1BattleStart
        | Handler::AutoChessVerify1BattleFinish
        | Handler::AutoChessVerify1RemoveChessPoolChar
        | Handler::AutoChessVerify1SetChessPoolDeploy
        | Handler::AutoChessVerify1SetChessPoolDiyChar
        | Handler::AutoChessVerify1ChooseBand
        | Handler::AutoChessVerify1SettleGame
        | Handler::AutoChessVerify1StartGame
        | Handler::AutoChessVerify1SyncChessPool
        | Handler::AutoChessVerify1SetChessPoolAssist
        | Handler::AutoChessVerify1GetFriendCharAssistList
        | Handler::AutoChessVerify1ChooseTalent
        | Handler::AutoChessVerify1Buy
        | Handler::AutoChessVerify1Sale
        | Handler::AutoChessVerify1FreezeStore
        | Handler::AutoChessVerify1RefreshStore
        | Handler::AutoChessVerify1UpdateStore
        | Handler::AutoChessVerify1WearEquipment
        | Handler::AutoChessVerify1UseSpell
        | Handler::AutoChessVerify1RoundBattleStart
        | Handler::AutoChessVerify1RoundBattleFinish => {
            autochess_verify1_routes::dispatch(handler, &state, &uid, &body, clock).await
        }
        Handler::SandboxV2ChangeTopic
        | Handler::SandboxV2PinTopic
        | Handler::SandboxV2Alchemy
        | Handler::SandboxV2BaseUpgrade
        | Handler::SandboxV2BattleFinish
        | Handler::SandboxV2BattleStart
        | Handler::SandboxV2Build
        | Handler::SandboxV2Cook
        | Handler::SandboxV2CreateGame
        | Handler::SandboxV2DiscardAp
        | Handler::SandboxV2EatFood
        | Handler::SandboxV2EnterChallenge
        | Handler::SandboxV2EventChoice
        | Handler::SandboxV2ExitChallenge
        | Handler::SandboxV2Extract
        | Handler::SandboxV2GetChallengeReward
        | Handler::SandboxV2GuideLoad
        | Handler::SandboxV2HomeBuildSave
        | Handler::SandboxV2Load
        | Handler::SandboxV2MonthBattleFinish
        | Handler::SandboxV2MonthBattleStart
        | Handler::SandboxV2NextDay
        | Handler::SandboxV2RacingBattleFinish
        | Handler::SandboxV2RacingBattleStart
        | Handler::SandboxV2RacingLearnTalent
        | Handler::SandboxV2RacingRegister
        | Handler::SandboxV2RacingRelease
        | Handler::SandboxV2RacingSaveMark
        | Handler::SandboxV2RemoveSupply
        | Handler::SandboxV2RiftClose
        | Handler::SandboxV2RiftCreate
        | Handler::SandboxV2RiftSetDifficulty
        | Handler::SandboxV2RiftSetTeam
        | Handler::SandboxV2RiftSettle
        | Handler::SandboxV2SetSquad
        | Handler::SandboxV2SetSupply
        | Handler::SandboxV2SettleChallenge
        | Handler::SandboxV2SettleDay
        | Handler::SandboxV2SettleGame
        | Handler::SandboxV2ShopBuy
        | Handler::SandboxV2StartMission
        | Handler::SandboxV2SwitchMode
        | Handler::SandboxV2ToLoad
        | Handler::SandboxV2UnlockTech => {
            sandbox_v2_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::SandboxV3BattleFinish
        | Handler::SandboxV3BattleStart
        | Handler::SandboxV3ChangeDefend
        | Handler::SandboxV3ChooseBand
        | Handler::SandboxV3CreateGame
        | Handler::SandboxV3DailyRecruit
        | Handler::SandboxV3EatFood
        | Handler::SandboxV3EventChoice
        | Handler::SandboxV3GetDailyRecruitList
        | Handler::SandboxV3GiveUpGame
        | Handler::SandboxV3HomeEnter
        | Handler::SandboxV3HomeSave
        | Handler::SandboxV3HomeShopBuy
        | Handler::SandboxV3HomeShopSell
        | Handler::SandboxV3HomeUpgrade
        | Handler::SandboxV3InitRecruit
        | Handler::SandboxV3NextDay
        | Handler::SandboxV3ProductionHarvest
        | Handler::SandboxV3ProductionRefresh
        | Handler::SandboxV3SettleGame
        | Handler::SandboxV3ShopBuy
        | Handler::SandboxV3ShopBuyRecruit
        | Handler::SandboxV3ShopRefresh
        | Handler::SandboxV3ShopSell
        | Handler::SandboxV3SwitchMode
        | Handler::SandboxV3UnlockTech => {
            sandbox_v3_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::ArkhubEnterHall
        | Handler::ArkhubSyncInfo
        | Handler::ArkhubGetFriendUidList
        | Handler::ArkhubSetSecretary
        | Handler::ArkhubSetSquad
        | Handler::ArkhubSavePixelArt
        | Handler::ArkhubGetPixelArt
        | Handler::ArkhubReport
        | Handler::ArkhubReviewPixelArt => Ok(crate::arkhub::http_dispatch(handler, crate::arkhub::HttpRequest {
            state: &state, uid: &uid, body: &body, content_type: &content_type, origin: &origin, host, clock,
            pixel_reviewer,
        }).await),
        Handler::SendClue
        | Handler::SendClueAuto
        | Handler::StartInfoShare
        | Handler::GetClueFriendList
        | Handler::GetInfoShareReward
        | Handler::GetInfoShareVisitorsNum
        | Handler::GetRecentVisitors
        | Handler::VisitBuilding
        | Handler::SendEmoji
        | Handler::GetFriendList
        | Handler::GetFriendAndRequestSendList
        | Handler::GetFriendRequestList
        | Handler::SendFriendRequest
        | Handler::ProcessFriendRequest
        | Handler::DeleteFriend
        | Handler::SetFriendAlias
        | Handler::SetStarFriendList
        | Handler::SearchPlayer
        | Handler::GetSortListInfo
        | Handler::ReceiveSocialPoint
        | Handler::SetAssistCharList
        | Handler::SetCardShowMedal
        | Handler::BusinessCardEditNameCard
        | Handler::GetNameCardWithStatus
        | Handler::BusinessCardGetOtherPlayerNameCard
        | Handler::QuestGetAssistList => {
            social_routes::dispatch(
                handler,
                social_routes::Context {
                    endpoint,
                    state,
                    uid,
                    body,
                    clock,
                },
            )
            .await
        }
        Handler::Act35sideCreate
        | Handler::Act35sideToBuy
        | Handler::Act35sideRefreshShop
        | Handler::Act35sideBuyCard
        | Handler::Act35sideBuySlot
        | Handler::Act35sideToProcess
        | Handler::Act35sideProcess
        | Handler::Act35sideNextRound
        | Handler::Act35sideSettle => {
            act35side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act36sideConfirmDexNavReward => {
            let Ok(req) = dtnext_contract::request::FoodHandbookClaimCollectRewardRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act36SideClaim {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Act38sideGetInfo
        | Handler::Act38sideCompletePuzzle
        | Handler::Act38sideUseHint
        | Handler::FireworkChangeAnimal
        | Handler::FireworkSavePlateSlots => {
            act38side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act42sideGetDailyRewards
        | Handler::Act42sideGetDailyTrustedItem
        | Handler::Act42sideAcceptTask
        | Handler::Act42sideConfirmTask => {
            act42side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act44sideStartGame
        | Handler::Act44sideNextState
        | Handler::Act44sideSelectChoice
        | Handler::Act44sideUseInsight => {
            act44side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act45sideConfirmChar | Handler::Act45sideConfirmMail => {
            act45side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act27sideNextDay
        | Handler::Act27sideSaleStart
        | Handler::Act27sideInquirePurchase
        | Handler::Act27sidePurchase
        | Handler::Act27sideInquireSell
        | Handler::Act27sideSell
        | Handler::Act27sideSaleSettle => {
            act27side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act46sideStartGame
        | Handler::Act46sideMove
        | Handler::Act46sideMining
        | Handler::Act46sideEndRound
        | Handler::Act46sideSettleGame => {
            act46side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act25sideDailyRefresh
        | Handler::Act25sideFinishInvestigation
        | Handler::Act25sideHarvest
        | Handler::Act25sideInvestigate => {
            act25side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act54sideReading | Handler::Act54sideGetFinalReward => {
            act54side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act55sideSettleGame => {
            let Ok(req) = dtnext_contract::request::Act55SideSettleGameRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::Act55SideSettleGame {
                uid: uid.clone(),
                now: clock.server_time_seconds(),
                activity_id: req.activity_id,
                newspaper_id: req.newspaper_id,
                cards: req.card_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::Rlv2CreateGame
            | Handler::Rlv2ChooseInitialRelic
            | Handler::Rlv2ChooseInitialExploreTool
            | Handler::Rlv2ChooseInitialRecruitSet
            | Handler::Rlv2GiveUpGame
            | Handler::Rlv2FinishEvent
            | Handler::Rlv2CopperRedraw
            | Handler::Rlv2CopperConfirmDraw
            | Handler::Rlv2CopperChange
            | Handler::Rlv2CopperGild
            | Handler::Rlv2ConfirmPredict
            | Handler::Rlv2UseTotem
            | Handler::Rlv2ReadEndingChange
            | Handler::Rlv2NodeMissionConfirm
            | Handler::Rlv2NodeMissionGiveUp
            | Handler::Rlv2NodeMissionCloseTip
            | Handler::Rlv2SetPinned
            | Handler::Rlv2MoveAndBattleStart
            | Handler::Rlv2MoveTo
            | Handler::Rlv2SelectChoice
            | Handler::Rlv2ActiveRecruitTicket
            | Handler::Rlv2RecruitChar
            | Handler::Rlv2CloseRecruitTicket
            | Handler::Rlv2GetTicketAssistList
            | Handler::Rlv2RecruitAssistChar
            | Handler::Rlv2StashRecruitTicket
            | Handler::Rlv2UseStashedTicket
            | Handler::Rlv2DiceChoice
            | Handler::Rlv2GameSettle
            | Handler::Rlv2ShopAction
            | Handler::Rlv2BuyGoods
            | Handler::Rlv2LeaveShop
            | Handler::Rlv2RefreshShop
            | Handler::Rlv2ShopBattleStart
            | Handler::Rlv2BankPut
            | Handler::Rlv2BankWithdraw
            | Handler::Rlv2ConfirmTraderReturn
            | Handler::Rlv2ConfirmZoneReward
            | Handler::Rlv2RerollNode
            | Handler::Rlv2LoseFragment
            | Handler::Rlv2UseInspiration
            | Handler::Rlv2SetTroopCarry
            | Handler::Rlv2Alchemy
            | Handler::Rlv2AlchemyReward
            | Handler::Rlv2UpgradeNode
            | Handler::Rlv2BattleFinish
            | Handler::Rlv2ChooseBattleReward
            | Handler::Rlv2FinishBattleReward
            | Handler::Rlv2ScrapChangeVehicle
            | Handler::Rlv2ScrapLoseScrap
            | Handler::Rlv2ScrapIdentify
            | Handler::Rlv2ExpeditionChoice
            | Handler::Rlv2ConfirmExpeditionReturn
            | Handler::Rlv2UnlockBuff
            | Handler::Rlv2RefreshMonthMission
            | Handler::Rlv2ClaimSamples
            | Handler::Rlv2PurchaseLevels
            | Handler::Rlv2SacrificeChoice
            | Handler::Rlv2SpecialZoneLeave
            | Handler::Rlv2GridZoneMoveTo
            | Handler::Rlv2GridZoneMoveAndBattleStart
            | Handler::Rlv2GridZoneEmptyStep
            | Handler::Rlv2GridZoneReadStepZero => {
            rlv2_routes::dispatch(
                handler,
                rlv2_routes::Context {
                    state: &state,
                    uid: &uid,
                    body: &body,
                    clock,
                    status: endpoint.status,
                },
            )
            .await
        }        Handler::Login => {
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
        ).await),
        Handler::SyncData => {
            let ts = clock.server_time_seconds();
            social_routes::social_reconcile(&state, &uid, ts).await;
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
            social_routes::social_reconcile(&state, &uid, ts).await;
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
            social_routes::social_reconcile(&state, &uid, ts).await;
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
        Handler::SettleRecycleRoom => {
            let Ok(req) = dtnext_contract::request::BuildingSettleRecycleRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SettleRecycleRoom {
                uid: uid_for_shard,
                now,
                room_slot_ids: req.room_slot_id_list,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BoostRecycleRoom => {
            let Ok(req) = dtnext_contract::request::BuildingBoostRecycleRequest::parse(&body)
            else {
                return Ok(bad_request());
            };
            let Some(costs) = dtnext_shard::parse_recycle_cost_items(&req.cost_item_list) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BoostRecycleRoom {
                uid: uid_for_shard,
                now,
                room_slot_id: req.room_slot_id,
                costs,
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
                target_level: req.target_level,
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
            let Some(req) =
                dtnext_contract::request::BuildingGetThumbnailUrlRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::GetThumbnailUrl {
                uid: uid_for_shard,
                solution_ids: req.solution_ids.unwrap_or_default(),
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
                payload: serde_json::json!({
                    "name": req.name,
                    "solutionId": req.solution_id,
                    "roomType": req.room_type,
                    "thumbnail": req.thumbnail,
                    "solution": req.solution,
                }),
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
                target_level: req.target_level,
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
            let Ok(req) = dtnext_contract::request::BuildingPayloadGetOthersMessageBoardContentRequest::parse(&body) else {
                return Ok(bad_request());
            };
            if req.uid.as_ref().zip(req.friend_id.as_ref()).is_some_and(|(a,b)| a != b) {
                return Ok(bad_request());
            }
            let Some(target) = req.uid.or(req.friend_id).filter(|target| !target.is_empty() && target != &uid) else {
                return Ok(bad_request());
            };
            if !state.social().read(|graph| graph.has_friend(&uid, &target)) {
                return Ok(bad_request());
            }
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &target, |reply| {
                ShardRequest::MessageBoardSnapshot { uid: target.clone(), now, reply }
            }).await;
            match out {
                Some(Ok(reply)) => Ok(json_ok(dtnext_contract::response::get_others_message_board_content_body(
                    &reply.bytes, dtnext_contract::encode::EMPTY_DELTA,
                ))),
                out => Ok(shard_reply(out, endpoint.status)),
            }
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
        Handler::BindBirthday => {
            let Ok(req) = dtnext_contract::request::BirthdaySettingRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BindBirthday {
                uid: uid.clone(),
                now,
                month: req.month,
                day: req.day,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::ConfirmShareMission => {
            let Ok(req) = dtnext_contract::request::ConfirmShareMissionRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ConfirmShareMission {
                uid: uid.clone(),
                now,
                share_mission_id: req.share_mission_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::SetFriendPrivate => {
            let Ok(req) = dtnext_contract::request::SetFriendPrivateRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::SetFriendPrivate {
                uid: uid.clone(),
                now,
                enabled: req.new_value != 0,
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
        Handler::CharRotationSetPresetRandom => {
            let Ok(req) = dtnext_contract::request::CharRotationSetPresetRandomizedRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let now = clock.server_time_seconds();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::CharRotationSetPresetRandom {
                uid: uid_for_shard,
                now,
                enabled: req.enabled,
                preset_id: req.inst_id.unwrap_or_default(),
                reply,
            }).await;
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
        Handler::QuestUnlockStageFog => {
            let Ok(req) = dtnext_contract::request::UnlockStageFog::parse(&body) else {
                return Ok(bad_request());
            };
            if matches!(
                req.stage_id.as_str(),
                "act12side_s01" | "act12side_s02" | "act12side_s03" | "act12side_s04"
            ) {
                return act12side_routes::send_command(
                    &state,
                    &uid,
                    clock,
                    endpoint.status,
                    dtnext_shard::Act12SideCommand::UnlockFog {
                        stage_id: req.stage_id,
                    },
                )
                .await;
            }
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UnlockStageFog {
                uid: uid_for_shard,
                now,
                stage_id: req.stage_id,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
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
        Handler::TroopUnlockSpecialOperatorNode => {
            let Ok(req) = dtnext_contract::request::SpecialOperatorBoardUnlockNodeRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::UnlockSpecialOperatorNode {
                uid: uid_for_shard, now, inst_id: req.inst_id, node_id: req.node_id, reply,
            }).await;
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
        Handler::BackflowV2GetShowDetail => Ok(backflow_news_show_detail(&body)),
        Handler::BackflowV2GetDisposableReward
        | Handler::BackflowV2GetSignInReward
        | Handler::BackflowV2GetMissionReward
        | Handler::BackflowV2AutoGetReward
        | Handler::BackflowV2GetPointReward => {
            use dtnext_contract::request as wire;
            use dtnext_rules::backflow::NativeRewardClaim;
            let action = match handler {
                Handler::BackflowV2GetDisposableReward =>
                    wire::BackflowV2GetDisposableRewardRequest::parse(&body).ok()
                        .map(|_| NativeRewardClaim::Welcome),
                Handler::BackflowV2GetSignInReward =>
                    wire::BackflowV2GetSignInRewardRequest::parse(&body).ok()
                        .filter(|req| req.index >= 0)
                        .map(|req| NativeRewardClaim::SignIn(req.index)),
                Handler::BackflowV2GetMissionReward =>
                    wire::BackflowV2GetMissionRewardRequest::parse(&body).ok()
                        .filter(|req| !req.group_id.trim().is_empty())
                        .map(|req| NativeRewardClaim::MissionGroup(req.group_id)),
                Handler::BackflowV2AutoGetReward =>
                    wire::BackflowV2AutoGetRewardRequest::parse(&body).ok()
                        .map(|_| NativeRewardClaim::AllMissions),
                Handler::BackflowV2GetPointReward =>
                    wire::BackflowV2GetPointRewardRequest::parse(&body).ok()
                        .map(|_| NativeRewardClaim::Points),
                _ => unreachable!("already matched a native backflow reward"),
            };
            let Some(action) = action else { return Ok(bad_request()); };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BackflowNativeReward {
                uid: uid_for_shard,
                now,
                action,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::BackflowClaim => {
            let Ok(req) = dtnext_contract::request::BackflowClaimRequest::parse(&body) else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::BackflowClaim {
                uid: uid_for_shard,
                now,
                kind: req.kind.to_owned(),
                id: req.id,
                index: req.index,
                reply,
            }).await;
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
        Handler::ActivityCheckin | Handler::ActivityFloatParadeRaffle => {
            let body = if handler == Handler::ActivityFloatParadeRaffle {
                let Ok(req) = dtnext_contract::request::ActivityFloatParadeRaffleRequest::parse(&body)
                else {
                    return Ok(bad_request());
                };
                serde_json::json!({"activityId": req.activity_id, "strategy": req.strategy})
            } else if path == "/activity/year5General/getInfReward" {
                let Ok(request) = dtnext_contract::request::Act1MainSSGetInfRewardRequest::parse(&body)
                else {
                    return Ok(bad_request());
                };
                serde_json::json!({
                    "activityId": request.activity_id,
                    "rewardCount": request.reward_count,
                })
            } else {
                let Some(body) = serde_json::from_slice::<serde_json::Value>(&body)
                    .ok()
                    .filter(serde_json::Value::is_object)
                else {
                    return Ok(bad_request());
                };
                body
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let path_for_shard = path.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::ActivityCheckin {
                uid: uid_for_shard,
                now,
                path: path_for_shard,
                body,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::TeamQuestRefreshInfo
        | Handler::TeamQuestConfirmMissionList
        | Handler::TeamQuestJoinTeam
        | Handler::TeamQuestLeaveTeam => {
            team_quest_routes::dispatch(
                handler,
                &state,
                &uid,
                &body,
                clock.server_time_seconds(),
                endpoint.status,
            )
            .await
        }
        Handler::InviteRefreshList => {
            let Some(req) = dtnext_contract::request::InvitedRefreshRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if let Some(activity) = autochess_routes::invite_activity(
                req.invite_type.as_deref(), req.invite_id.as_deref(),
            ) {
                return Ok(autochess_routes::invite(&state, &uid, activity,
                    clock.server_time_seconds(), "inviteRefresh", serde_json::json!({})).await);
            }
            if let Some(activity_id) = team_quest_routes::invite_activity(
                &state,
                req.invite_type.as_deref(),
                req.invite_id.as_deref(),
            ) {
                return Ok(
                    team_quest_routes::send(
                        &state,
                        &uid,
                        clock.server_time_seconds(),
                        activity_id,
                        TeamQuestCommand::RefreshInvites,
                        endpoint.status,
                    )
                    .await,
                );
            }
            if crate::arkhub::is_hall_invite(req.invite_type.as_deref(), req.invite_id.as_deref()) {
                return Ok(crate::arkhub::refresh_invites(&state, &uid, clock).await);
            }
            if let Some(activity_id) = multiplay_v3_routes::invite_activity(
                &state,
                req.invite_type.as_deref(),
                req.invite_id.as_deref(),
            ) {
                return Ok(multiplay_v3_routes::refresh_invites(
                    &state,
                    &uid,
                    activity_id,
                    clock.server_time_seconds(),
                )
                .await);
            }
            // 客户端 refresh 的响应类型只带增量，不回邀请列表。
            Ok(json_ok(
                dtnext_contract::response::invite_refresh_list_body(
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ))
        }
        Handler::InviteSend => {
            let Some(req) = dtnext_contract::request::InviteRequest::parse(&body).ok() else {
                return Ok(bad_request());
            };
            let (Some(id), Some(target)) = (req.invite_id.as_deref(), req.to_uid.as_deref()) else {
                return Ok(bad_request());
            };
            if !valid_invite_id(id)
                || !matches!(req.invite_type.as_deref(), Some("ACTIVITY" | "0"))
                || !crate::state::valid_dev_uid(target) || target == uid
            {
                return Ok(bad_request());
            }
            if let Some(activity) = autochess_routes::invite_activity(
                req.invite_type.as_deref(), req.invite_id.as_deref(),
            ) {
                if !state.social().read(|social| social.has_friend(&uid, target)) {
                    return Ok(json_ok(dtnext_contract::response::invite_send_body(
                        3, dtnext_contract::encode::EMPTY_DELTA,
                    )));
                }
                return Ok(autochess_routes::invite(&state, target, activity,
                    clock.server_time_seconds(), "inviteReceive", serde_json::json!({"fromUid":uid})).await);
            }
            if let Some(activity_id) = team_quest_routes::invite_activity(
                &state,
                req.invite_type.as_deref(),
                req.invite_id.as_deref(),
            ) {
                let Some(to_uid) = req.to_uid else {
                    return Ok(bad_request());
                };
                let is_friend = state.social().read(|social| social.has_friend(&uid, &to_uid));
                return Ok(
                    team_quest_routes::send(
                        &state,
                        &uid,
                        clock.server_time_seconds(),
                        activity_id,
                        TeamQuestCommand::SendInvite { to_uid, is_friend },
                        endpoint.status,
                    )
                    .await,
                );
            }
            if crate::arkhub::is_hall_invite(req.invite_type.as_deref(), req.invite_id.as_deref()) {
                return Ok(crate::arkhub::send_invite(&state, &uid, req.to_uid.as_deref(), clock).await);
            }
            if let Some(activity_id) = multiplay_v3_routes::invite_activity(
                &state,
                req.invite_type.as_deref(),
                req.invite_id.as_deref(),
            ) {
                return Ok(multiplay_v3_routes::send_invite(
                    &state,
                    &uid,
                    activity_id,
                    req.to_uid.as_deref(),
                    clock.server_time_seconds(),
                )
                .await);
            }
            Ok(json_ok(dtnext_contract::response::invite_send_body(
                3,
                dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::InviteProcess => {
            let Some(req) = dtnext_contract::request::ProcessInviteRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let (Some(id), Some(from), Some(index), Some(operate)) = (
                req.invite_id.as_deref(), req.from_uid.as_deref(), req.from_idx, req.operate,
            ) else {
                return Ok(bad_request());
            };
            if !valid_invite_id(id)
                || !matches!(req.invite_type.as_deref(), Some("ACTIVITY" | "0"))
                || !crate::state::valid_dev_uid(from) || from == uid
                || !(0..=i64::from(i32::MAX)).contains(&index) || !matches!(operate, 0 | 1)
            {
                return Ok(bad_request());
            }
            let friends = operate == 0 || state.social().read(|social| social.has_friend(&uid, from));
            if let Some(activity) = autochess_routes::invite_activity(
                req.invite_type.as_deref(), req.invite_id.as_deref(),
            ) {
                return Ok(autochess_routes::invite(&state, &uid, activity,
                    clock.server_time_seconds(), "inviteProcess", serde_json::json!({
                        "fromUid":from, "fromIdx":index, "operate":operate, "canAccept":friends,
                    })).await);
            }
            if let Some(activity_id) = team_quest_routes::invite_activity(
                &state,
                req.invite_type.as_deref(),
                req.invite_id.as_deref(),
            ) {
                let (Some(from_uid), Some(from_idx), Some(operate)) =
                    (req.from_uid, req.from_idx, req.operate)
                else {
                    return Ok(bad_request());
                };
                return Ok(
                    team_quest_routes::send(
                        &state,
                        &uid,
                        clock.server_time_seconds(),
                        activity_id,
                        TeamQuestCommand::ProcessInvite {
                            from_uid,
                            from_idx,
                            operate,
                            can_accept: friends,
                        },
                        endpoint.status,
                    )
                    .await,
                );
            }
            if crate::arkhub::is_hall_invite(req.invite_type.as_deref(), req.invite_id.as_deref()) {
                return Ok(crate::arkhub::process_invite(&state, &uid, req, clock).await);
            }
            if let Some(activity_id) = multiplay_v3_routes::invite_activity(
                &state,
                req.invite_type.as_deref(),
                req.invite_id.as_deref(),
            ) {
                return Ok(multiplay_v3_routes::process_invite(
                    &state,
                    &uid,
                    activity_id,
                    &req,
                    clock.server_time_seconds(),
                )
                .await);
            }
            Ok(json_ok(dtnext_contract::response::invite_process_body(
                2, dtnext_contract::encode::EMPTY_DELTA,
            )))
        }
        Handler::InviteSwitchAccept => {
            let Some(req) = dtnext_contract::request::InvitedSettingRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if let Some(activity) = autochess_routes::invite_activity(
                req.invite_type.as_deref(), req.invite_id.as_deref(),
            ) {
                return Ok(autochess_routes::invite(&state, &uid, activity,
                    clock.server_time_seconds(), "inviteSwitch", serde_json::json!({"operate":req.operate})).await);
            }
            if let Some(activity_id) = team_quest_routes::invite_activity(
                &state,
                req.invite_type.as_deref(),
                req.invite_id.as_deref(),
            ) {
                let Some(operate) = req.operate else {
                    return Ok(bad_request());
                };
                return Ok(
                    team_quest_routes::send(
                        &state,
                        &uid,
                        clock.server_time_seconds(),
                        activity_id,
                        TeamQuestCommand::SwitchInvite { operate },
                        endpoint.status,
                    )
                    .await,
                );
            }
            if let Some(activity_id) = multiplay_v3_routes::invite_activity(
                &state,
                req.invite_type.as_deref(),
                req.invite_id.as_deref(),
            ) {
                return Ok(multiplay_v3_routes::switch_invite_accept(
                    &state,
                    &uid,
                    activity_id,
                    req.operate,
                    clock.server_time_seconds(),
                )
                .await);
            }
            let invite_type = if crate::arkhub::is_hall_invite(req.invite_type.as_deref(), req.invite_id.as_deref()) {
                if !matches!(req.operate, Some(0 | 1)) { return Ok(bad_request()); }
                "ACTIVITY".to_owned()
            } else {
                req.invite_type.unwrap_or_default()
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::InviteSwitchAccept {
                uid: uid_for_shard,
                now,
                invite_type,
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
            if let Some(url) = state.survey_url(&req.survey_id) {
                let encoded = serde_json::Value::String(url.to_owned()).to_string();
                return Ok(json_ok(dtnext_contract::response::survey_start_survey_body(
                    encoded.as_bytes(),
                )));
            }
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
        Handler::ShopLowGoodList
        | Handler::ShopHighGoodList
        | Handler::ShopClassicGoodList
        | Handler::ShopExtraGoodList
        | Handler::ShopLmtgsGoodList
        | Handler::ShopEpgsGoodList
        | Handler::ShopRepGoodList
        | Handler::ShopSkinGoodList
        | Handler::ShopCashGoodList
        | Handler::ShopGpGoodList
        | Handler::ShopFurniGoodList
        | Handler::ShopSocialGoodList
        | Handler::ShopVoucherSkinGoodList
        | Handler::ShopGoodPurchaseState
        | Handler::ShopCashPurchaseResult
        | Handler::ShopCheckForbidden
        | Handler::ShopBuyLowGood
        | Handler::ShopBuyHighGood
        | Handler::ShopBuyClassicGood
        | Handler::ShopBuyExtraGood
        | Handler::ShopBuyLmtgsGood
        | Handler::ShopBuyEpgsGood
        | Handler::ShopBuyRepGood
        | Handler::ShopBuySocialGood
        | Handler::ShopBuyCashGood
        | Handler::ShopBuyFurniGood
        | Handler::ShopBuyFurniGroup
        | Handler::ShopBuySkinGood
        | Handler::ShopBuyGachaSkinGood
        | Handler::ShopBuyGpGood
        | Handler::ShopBuyGpGoodWithTicket
        | Handler::ShopDecomposePotentialItem
        | Handler::ShopDecomposeClassicPotentialItem
        | Handler::ShopUseVoucherSkin => {
            shop_routes::dispatch(
                handler,
                shop_routes::Context {
                    state: &state,
                    uid: &uid,
                    body: &body,
                    clock,
                    status: endpoint.status,
                },
            )
            .await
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
            match (req.channel, req.request_id) {
                (Some(channel), Some(request_id)) => {
                    return Ok(external_pay::create_native(
                        &state, now, &uid,
                        external_headers.as_ref().expect("payment headers"),
                        req.store_id, req.good_id, channel, request_id,
                    ).await);
                }
                (None, None) => {}
                _ => return Ok(bad_request()),
            }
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
        Handler::QuestBattleStart | Handler::Act25sideBattleStart => {
            let Some(req) = dtnext_contract::request::DefaultStartBattleRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            if handler == Handler::Act25sideBattleStart
                && !req.stage_id.as_deref().is_some_and(|stage| stage.starts_with("act25side_"))
            {
                return Ok(bad_request());
            }
            use dtnext_rules::battle::continuous::{AutoDeploy, MAX_ROUNDS};
            let read_times = |value: &serde_json::Value| {
                value.get("battleTimes").and_then(serde_json::Value::as_i64)
                    .filter(|times| (2..=MAX_ROUNDS).contains(times))
            };
            let auto_deploy = match (req.battle_type.unwrap_or(0), &req.continuous, &req.multiple) {
                (0, serde_json::Value::Null, serde_json::Value::Null) => None,
                (1, value, serde_json::Value::Null)
                | (1, serde_json::Value::Null, value) => {
                    let Some(times) = read_times(value) else { return Ok(bad_request()); };
                    Some(AutoDeploy::Continuous(times))
                }
                (2, serde_json::Value::Null, value) => {
                    let Some(times) = read_times(value) else { return Ok(bad_request()); };
                    Some(AutoDeploy::Multiple(times))
                }
                _ => return Ok(bad_request()),
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let assist = match resolve_battle_assist(&state, &uid, &req.assist_friend).await {
                Ok(assist) => assist,
                Err(response) => return Ok(response),
            };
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
                start_ts: req.start_ts,
                use_practice_ticket: req.use_practice_ticket.unwrap_or(false),
                squad: req.squad,
                assist_friend: assist.assist_friend,
                provider_uid: assist.provider_uid,
                provider_is_friend: assist.provider_is_friend,
                native_assist: assist.native_assist,
                is_replay,
                is_retro: req.is_retro.unwrap_or(false),
                six_star_tags,
                auto_deploy,
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestBattleContinue => {
            let Some(req) = dtnext_contract::request::QuestBattleContinueRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let now = clock.server_time_seconds();
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::QuestBattleContinue {
                uid: uid_for_shard,
                now,
                data: req.data,
                battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
                reply,
            })
            .await;
            Ok(shard_reply(out, endpoint.status))
        }
        Handler::QuestBattleFinish | Handler::Act25sideBattleFinish => {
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
                battle_data: (!req.battle_data.is_null()).then_some(req.battle_data),
                lone_trail_entry: handler == Handler::Act25sideBattleFinish,
                reply,
            })
            .await;
            if matches!(&out, Some(Ok(_)))
                && social_routes::social_drain(&state, &uid, now)
                    .await
                    .is_err()
            {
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
        Handler::ActivityTryGetCharmFirstReward
        | Handler::ActivityRecycleCharms
        | Handler::CharmSetSquad => {
            act12side_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::ActivityArcadeBattleStart
        | Handler::ActivityArcadeBattleFinish
        | Handler::ActivityRewardMilestone
        | Handler::ActivityRewardAllMilestone => {
            arcade_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::ActDpBattleStart | Handler::ActDpBattleFinish => {
            act_dp_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act12d6CreateGame
        | Handler::Act12d6GiveUpGame
        | Handler::Act12d6FinishGame
        | Handler::Act12d6UpgradeOutBuff
        | Handler::Act12d6MilestoneReward
        | Handler::Act12d6MilestoneRewardTryBest
        | Handler::Act12d6ChooseInitialRelic
        | Handler::Act12d6ChooseInitialScene
        | Handler::Act12d6ChooseInitialRecruit
        | Handler::Act12d6MoveTo
        | Handler::Act12d6FinishNode
        | Handler::Act12d6BuyGoods
        | Handler::Act12d6SelectReward
        | Handler::Act12d6SelectChoice
        | Handler::Act12d6ActivateTicket
        | Handler::Act12d6RecruitChar
        | Handler::Act12d6UpgradeChar
        | Handler::Act12d6BattleStart
        | Handler::Act12d6BattleEnd => {
            act12d6_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::Act42d0BattleStart
        | Handler::Act42d0BattleFinish
        | Handler::Act42d0ChallengeStart
        | Handler::Act42d0ChallengeFinish
        | Handler::Act42d0RecvMilestone => {
            act42d0_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::BossRushBattleStart
        | Handler::BossRushBattleFinish
        | Handler::BossRushRelicSelect
        | Handler::BossRushRelicUpgrade => {
            boss_rush_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::InterlockMilestone
        | Handler::InterlockMilestoneBatch
        | Handler::InterlockRefreshSquad
        | Handler::InterlockSetSquad
        | Handler::InterlockSetDefend
        | Handler::InterlockBattleStart
        | Handler::InterlockBattleFinish
        | Handler::InterlockFinalBattleStart
        | Handler::InterlockFinalBattleFinish => {
            interlock_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::MainlineBpRewardMilestone
        | Handler::MainlineBpRewardAll
        | Handler::MainlineBpRewardInf => {
            mainline_bp_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::HalfidleBattleStart
        | Handler::HalfidleBattleFinish
        | Handler::HalfidleRefreshProduct
        | Handler::HalfidleHarvest
        | Handler::HalfidleUnlockTech
        | Handler::HalfidleRecruitNormal
        | Handler::HalfidleRecruitDirect
        | Handler::HalfidleUpgradeChar
        | Handler::HalfidleUpgradeSkill
        | Handler::HalfidleEvolveChar
        | Handler::HalfidleReplaceRate
        | Handler::HalfidleSetAssistChar => {
            halfidle_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
        }
        Handler::FifthAnnivArchiveEnter
        | Handler::FifthAnnivArchiveClaim
        | Handler::FifthAnnivExploreSingle
        | Handler::FifthAnnivExploreAll
        | Handler::FifthAnnivExploreInit
        | Handler::FifthAnnivExploreEvent
        | Handler::FifthAnnivExploreTarget
        | Handler::FifthAnnivExplorePass
        | Handler::FifthAnnivExploreSettle
        | Handler::FifthAnnivExploreGiveUp => {
            fifth_anniv_routes::dispatch(&state, &uid, &path, &body, clock, endpoint.status).await
        }
        Handler::ActivityFootballBattleStart | Handler::ActivityFootballBattleFinish => {
            football_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status).await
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
                if let Err(response) =
                    social_routes::social_profiles(&state, std::slice::from_ref(provider)).await
                {
                    return Ok(response);
                }
            }
            let provider_is_friend = provider_uid.as_ref()
                .is_some_and(|provider| state.social().read(|social| social.has_friend(&uid, provider)));
            let assist_friend = start_battle_assist(&req.assist_friend);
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
            if matches!(&out, Some(Ok(_)))
                && social_routes::social_drain(&state, &uid, now)
                    .await
                    .is_err()
            {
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
        Handler::GetVoucherDetail => {
            let Some(req) = dtnext_contract::request::GetVoucherDetailRequest::parse(&body).ok()
            else {
                return Ok(bad_request());
            };
            let uid_for_shard = uid.clone();
            let out = send_to_shard(&state, &uid, |reply| ShardRequest::DepotVoucherDetail {
                uid: uid_for_shard,
                now: clock.server_time_seconds(),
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
        Handler::ActivityConfirmMission
        | Handler::ActivityConfirmMissionGroup
        | Handler::ActivityConfirmMissionList => {
            activity_mission_routes::dispatch(handler, &state, &uid, &body, clock, endpoint.status)
                .await
        }
        Handler::ActivityGetCollectionReward => {
            activity_mission_routes::claim_collection_rewards(
                &state,
                &uid,
                &body,
                clock,
                endpoint.status,
            )
            .await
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
                target_level: req.target_level,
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
        Handler::ServerTime | Handler::ServerTimeAuth | Handler::GalleryThumbnail | Handler::ArkhubPixel => Ok(not_found(&method, &path)),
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
pub(crate) fn bad_request() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::BAD_REQUEST)
}
/// 校验请求凭据并返回玩家 uid。
fn authenticate(req: &Request<Incoming>, state: &ServerState) -> Option<String> {
    state.authenticate(auth_uid(req).as_deref(), auth_secret(req).as_deref())
}

fn valid_invite_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 128
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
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

pub(crate) fn service_unavailable() -> Response<Full<Bytes>> {
    error_response(dtnext_contract::errors::SHARD_UNAVAILABLE)
}

/// `/user` 的 SDK 兼容域；与带 secret header 的玩家业务端点分开处理。
pub(crate) fn is_account_capture_path(path: &str) -> bool {
    dtnext_contract::find_endpoint(dtnext_contract::Method::Post, path)
        .is_some_and(|endpoint| {
            endpoint.handler.is_some_and(|handler| handler == Handler::Login || is_user_sdk_handler(handler))
        })
}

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
        Handler::UserLogin => &["account", "password", "deviceId", "captcha"],
        Handler::UserAuthenticateIdentity => &["token", "name", "idCardNum", "captcha"],
        Handler::UserCheckIdCard => &["token", "idCardNum"],
        Handler::UserSendSmsCode => &["account", "captcha"],
        Handler::UserLoginBySmsCode => &["account", "smsCode", "deviceId", "captcha"],
        Handler::UserChangePassword => &["token", "newPassword", "phoneCode"],
        Handler::UserChangePhone => &["token", "phoneCode", "newPhone", "newPhoneCode"],
        Handler::UserRegister => &[
            "account", "password", "smsCode", "deviceId", "captcha",
        ],
        Handler::UserGuestLogin => &["deviceId", "captcha"],
        _ => return Err(dtnext_contract::BodyError::Malformed),
    };
    for &field in fields {
        body.string(&[field])?;
    }
    // HGSDK PlatformKey may be serialized as an enum name or integral value.
    if matches!(handler, Handler::UserLogin | Handler::UserLoginBySmsCode | Handler::UserRegister) {
        body.string(&["platform"]).map(|_| ()).or_else(|_| body.i64(&["platform"]).map(|_| ()))?;
    }
    if handler == Handler::UserSendSmsCode {
        body.i64(&["type"])?;
    }
    Ok(body)
}

/// 只提供配置账号的本地会话。没有账号库或外部服务，不能声称任何官方操作成功。
/// `/account/login` 的 single/dev 游戏接入语义不在这里改动。
async fn user_sdk_response(
    handler: Handler,
    bytes: &[u8],
    state: &ServerState,
    now: i64,
) -> Response<Full<Bytes>> {
    let Ok(body) = user_sdk_request(handler, bytes) else {
        return bad_request();
    };
    if state.auth_mode() == crate::AuthMode::Managed {
        let Some(accounts) = &state.accounts else { return service_unavailable(); };
        let result = match accounts.dispatch(handler, body).await {
            Ok(value) => value,
            Err(_) if handler == Handler::UserAuth => return unauthorized(),
            Err(_) => crate::user_accounts::failure(handler),
        };
        return json_ok(result.to_string().into_bytes());
    }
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
pub(crate) fn shard_reply(result: Option<ShardResult>, status: u16) -> Response<Full<Bytes>> {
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

struct BattleAssist {
    assist_friend: Option<String>,
    provider_uid: Option<String>,
    provider_is_friend: bool,
    native_assist: Option<dtnext_shard::NativeQuestAssist>,
}

struct NativeAssistIdentity<'a> {
    uid: &'a str,
    slot: usize,
    char_id: &'a str,
    template: &'a str,
}

async fn resolve_battle_assist(
    state: &ServerState,
    uid: &str,
    friend: &serde_json::Value,
) -> Result<BattleAssist, Response<Full<Bytes>>> {
    let provider_uid = ["uid", "friendId"]
        .into_iter()
        .filter_map(|key| friend.get(key))
        .find_map(|value| {
            value
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .or_else(|| value.as_u64().map(|id| id.to_string()))
        });
    let mut provider_is_friend = false;
    let mut native_assist = None;
    let assist_friend = if friend.get("assistSlotIndex").is_some() || friend.get("assistChar").is_some() {
        use sha2::{Digest, Sha256};

        let identity = parse_native_assist(uid, friend)?;
        let stale = match load_assist_snapshot(state, &identity).await {
            Ok(_) => false,
            Err(reply) if reply.status() == StatusCode::BAD_REQUEST => true,
            Err(reply) => return Err(reply),
        };
        // 指纹覆盖整个原生快照，包括选中技能/模组；仅原请求可读回回执。
        let request = serde_json::to_vec(friend).map_err(|_| bad_request())?;
        native_assist = Some(dtnext_shard::NativeQuestAssist {
            request_key: format!("{:x}", Sha256::digest(request)),
            stale,
        });
        Some(if identity.template.is_empty() { identity.char_id } else { identity.template }.to_owned())
    } else {
        if let Some(provider) = provider_uid.as_ref() {
            if provider == uid {
                return Err(bad_request());
            }
            social_routes::social_profiles(state, std::slice::from_ref(provider)).await?;
        }
        start_battle_assist(friend)
    };
    if let Some(provider) = provider_uid.as_ref() {
        provider_is_friend = state.social().read(|social| social.has_friend(uid, provider));
    }
    Ok(BattleAssist {
        assist_friend,
        provider_uid,
        provider_is_friend,
        native_assist,
    })
}

async fn resolve_assist_snapshot(
    state: &ServerState,
    uid: &str,
    friend: &serde_json::Value,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    use serde_json::Value;

    if friend.is_null() {
        return Ok(Value::Null);
    }
    let identity = parse_native_assist(uid, friend)?;
    load_assist_snapshot(state, &identity).await
}

fn parse_native_assist<'a>(
    uid: &str,
    friend: &'a serde_json::Value,
) -> Result<NativeAssistIdentity<'a>, Response<Full<Bytes>>> {
    use serde_json::Value;

    let provider_uid = friend["uid"]
        .as_str()
        .filter(|provider| !provider.is_empty() && *provider != uid)
        .ok_or_else(bad_request)?;
    let slot = friend["assistSlotIndex"]
        .as_u64()
        .and_then(|slot| usize::try_from(slot).ok())
        .ok_or_else(bad_request)?;
    let requested = &friend["assistChar"];
    let char_id = requested["charId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(bad_request)?;
    let current_tmpl = match &requested["currentTmpl"] {
        Value::Null => "",
        Value::String(id) => id.as_str(),
        _ => return Err(bad_request()),
    };
    Ok(NativeAssistIdentity { uid: provider_uid, slot, char_id, template: current_tmpl })
}

async fn load_assist_snapshot(
    state: &ServerState,
    identity: &NativeAssistIdentity<'_>,
) -> Result<serde_json::Value, Response<Full<Bytes>>> {
    let profiles = social_routes::social_profiles(state, &[identity.uid.to_owned()]).await?;
    let profile = profiles.first().ok_or_else(service_unavailable)?;
    let profile: serde_json::Value = serde_json::from_slice(profile).map_err(|_| service_unavailable())?;
    profile["assistCharList"]
        .as_array()
        .and_then(|slots| slots.get(identity.slot))
        .filter(|entry| {
            entry["charId"].as_str() == Some(identity.char_id)
                && entry["currentTmpl"].as_str().unwrap_or_default() == identity.template
        })
        .cloned()
        .ok_or_else(bad_request)
}

async fn resolve_tower_assists(
    state: &ServerState,
    uid: &str,
    requested: &serde_json::Value,
) -> Result<Vec<serde_json::Value>, Response<Full<Bytes>>> {
    use serde_json::Value;

    if requested.is_null() {
        return Ok(Vec::new());
    }
    let requested = requested.as_array().ok_or_else(bad_request)?;
    let identities = requested
        .iter()
        .map(|entry| {
            let provider = entry["uid"]
                .as_str()
                .filter(|provider| !provider.is_empty() && *provider != uid)
                .ok_or_else(bad_request)?;
            let char_id = entry["charId"]
                .as_str()
                .filter(|id| !id.is_empty())
                .ok_or_else(bad_request)?;
            let template_id = match &entry["templateId"] {
                Value::Null => "",
                Value::String(id) => id,
                _ => return Err(bad_request()),
            };
            Ok((provider, char_id, template_id))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let providers: Vec<_> = identities.iter().map(|(uid, _, _)| (*uid).to_owned()).collect();
    let profiles = social_routes::social_profiles(state, &providers).await?;
    identities
        .into_iter()
        .zip(profiles)
        .map(|((provider, char_id, template_id), profile)| {
            let profile: Value = serde_json::from_slice(&profile).map_err(|_| service_unavailable())?;
            let mut character = profile["assistCharList"]
                .as_array()
                .and_then(|entries| {
                    entries.iter().find(|entry| {
                        entry["charId"].as_str() == Some(char_id)
                            && (template_id.is_empty() || entry["tmpl"].get(template_id).is_some())
                    })
                })
                .cloned()
                .ok_or_else(bad_request)?;
            character["uid"] = Value::String(provider.to_owned());
            character["templateId"] = Value::String(template_id.to_owned());
            character["skin"] = character["skinId"].clone();
            character["defaultSkillIndex"] = character["skillIndex"].clone();
            if let Some(templates) = character.get_mut("tmpl").and_then(Value::as_object_mut) {
                for template in templates.values_mut().filter_map(Value::as_object_mut) {
                    if let Some(skin) = template.get("skinId").cloned() {
                        template.insert("skin".to_owned(), skin);
                    }
                    if let Some(skill) = template.get("skillIndex").cloned() {
                        template.insert("defaultSkillIndex".to_owned(), skill);
                    }
                }
            }
            Ok(character)
        })
        .collect()
}

/// 普通开战的助战形态来自 SquadFriendData.assistChar，实例号与本方编队无关。
fn start_battle_assist(friend: &serde_json::Value) -> Option<String> {
    use serde_json::Value;

    if let Some(char) = friend.get("assistChar") {
        return ["currentTmpl", "charId"]
            .into_iter()
            .filter_map(|field| char.get(field).and_then(Value::as_str))
            .find(|id| !id.is_empty())
            .map(str::to_owned);
    }
    friend
        .as_str()
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .or_else(|| friend.get("charInstId")?.as_i64().map(|id| id.to_string()))
}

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


fn backflow_news_show_detail(body: &[u8]) -> Response<Full<Bytes>> {
    if dtnext_contract::request::BackflowV2GetShowDetailRequest::parse(body).is_err() {
        return bad_request();
    }
    // Only preview metadata is requested. Unknown sandbox shops are absent;
    // the native callback requires the map itself even when it has no entries.
    json_ok(dtnext_contract::response::backflow_v2_get_show_detail_body(0, b"{}"))
}

#[cfg(test)]
mod backflow_news_tests {
    use super::*;

    #[tokio::test]
    async fn sandbox_news_preview_returns_an_empty_shop_map_without_mutation() {
        let response = backflow_news_show_detail(br#"{"shopIdList":["sandbox_test_shop"]}"#);
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value, serde_json::json!({"result": 0, "shopInfo": {}}));
    }

    #[test]
    fn sandbox_news_preview_rejects_invalid_shop_lists() {
        let response = backflow_news_show_detail(br#"{"shopIdList":"sandbox_test_shop"}"#);
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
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

pub(crate) fn json_status(status: StatusCode, body: Vec<u8>) -> Response<Full<Bytes>> {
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
