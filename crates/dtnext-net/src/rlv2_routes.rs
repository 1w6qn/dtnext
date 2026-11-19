//! 集成战略路由：协议解析与分片命令投递。

use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::Handler;
use dtnext_core::Clock;
use dtnext_shard::ShardRequest;

use super::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(super) struct Context<'a> {
    pub(super) state: &'a ServerState,
    pub(super) uid: &'a String,
    pub(super) body: &'a Bytes,
    pub(super) clock: Clock,
    pub(super) status: u16,
}

pub(super) async fn dispatch(
    handler: Handler,
    context: Context<'_>,
) -> Result<Response<Full<Bytes>>, Infallible> {
    let Context {
        state,
        uid,
        body,
        clock,
        status,
    } = context;

    match handler {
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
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
            Ok(shard_reply(out, status))
        }
        _ => unreachable!("non-RLV2 handler routed to RLV2 routes"),
    }
}
