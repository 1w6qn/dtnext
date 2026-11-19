//! 集成战略路由：协议解析与分片命令投递。

use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{Handler, request};
use dtnext_core::Clock;
use dtnext_shard::{Rlv2Command, ShardRequest};

use super::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(super) struct Context<'a> {
    pub(super) state: &'a ServerState,
    pub(super) uid: &'a str,
    pub(super) body: &'a [u8],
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

    macro_rules! parse {
        ($request:ident) => {{
            let Ok(parsed) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            parsed
        }};
    }

    let command = match handler {
        Handler::Rlv2CreateGame => {
            let req = parse!(RoguelikeTopicCreateGameRequest);
            Rlv2Command::CreateGame {
                theme: req.theme,
                mode: req.mode,
                mode_grade: req.mode_grade,
                predefined_id: req.predefined_id,
                activity_id: req.activity_id,
            }
        }
        Handler::Rlv2ChooseInitialRelic => Rlv2Command::ChooseInitialRelic {
            select: parse!(RoguelikeSelectInitialRelicRequest).select,
        },
        Handler::Rlv2ChooseInitialExploreTool => Rlv2Command::ChooseInitialExploreTool {
            select: parse!(RoguelikeSelectInitialExploreToolRequest).select,
        },
        Handler::Rlv2ChooseInitialRecruitSet => Rlv2Command::ChooseInitialRecruitSet {
            select: parse!(RoguelikeSelectInitialRecruitSetRequest).select,
        },
        Handler::Rlv2GiveUpGame => {
            parse!(RoguelikeTopicGiveUpGameRequest);
            Rlv2Command::GiveUpGame
        }
        Handler::Rlv2FinishEvent => {
            parse!(RoguelikeFinishEventRequest);
            Rlv2Command::FinishEvent
        }
        Handler::Rlv2ConfirmPredict => {
            parse!(RoguelikeConfirmPredictRequest);
            Rlv2Command::ConfirmPredict
        }
        Handler::Rlv2ReadEndingChange => {
            parse!(RoguelikeReadEndingChangeRequest);
            Rlv2Command::ReadEndingChange
        }
        Handler::Rlv2SetPinned => Rlv2Command::SetPinned {
            id: parse!(RoguelikePinTopicRequest).id,
        },
        Handler::Rlv2MoveAndBattleStart => Rlv2Command::MoveAndBattleStart {
            to: parse!(RoguelikeStartBattleRequest).to,
        },
        Handler::Rlv2MoveTo => Rlv2Command::MoveTo {
            to: parse!(RoguelikeMoveToRequest).to,
        },
        Handler::Rlv2SelectChoice => Rlv2Command::SelectChoice {
            choice: parse!(RoguelikeSelectChoiceRequest).choice,
        },
        Handler::Rlv2ActiveRecruitTicket => Rlv2Command::ActiveRecruitTicket {
            id: parse!(RoguelikeActivateTicketRequest).id,
        },
        Handler::Rlv2RecruitChar => {
            let req = parse!(RoguelikeRecruitCharRequest);
            Rlv2Command::RecruitChar {
                ticket_index: req.ticket_index,
                option_id: req.option_id,
            }
        }
        Handler::Rlv2CloseRecruitTicket => Rlv2Command::CloseRecruitTicket {
            id: parse!(RoguelikeCloseTicketRequest).id,
        },
        Handler::Rlv2DiceChoice => Rlv2Command::DiceChoice {
            choice: parse!(RoguelikeDiceChoiceRequest).choice,
        },
        Handler::Rlv2GameSettle => {
            parse!(RoguelikeTopicGameSettleRequest);
            Rlv2Command::GameSettle
        }
        Handler::Rlv2ShopAction => {
            let req = parse!(RoguelikeShopActionRequest);
            Rlv2Command::ShopAction {
                buy: req.buy.unwrap_or_default(),
                recycle: req.recycle.unwrap_or_default(),
                leave: req.leave.unwrap_or(0) != 0,
            }
        }
        Handler::Rlv2BuyGoods => {
            let req = parse!(RoguelikeShopBuyGoodsRequest);
            Rlv2Command::ShopAction {
                buy: req.select,
                recycle: Vec::new(),
                leave: req.leave.unwrap_or(0) != 0,
            }
        }
        Handler::Rlv2LeaveShop => Rlv2Command::ShopAction {
            buy: Vec::new(),
            recycle: Vec::new(),
            leave: true,
        },
        Handler::Rlv2RefreshShop => Rlv2Command::RefreshShop,
        Handler::Rlv2ShopBattleStart => {
            parse!(RoguelikeShopBattleRequest);
            Rlv2Command::ShopBattleStart
        }
        Handler::Rlv2BankPut => Rlv2Command::BankPut,
        Handler::Rlv2BankWithdraw => Rlv2Command::BankWithdraw {
            count: parse!(RoguelikeBankWithdrawRequest).count,
        },
        Handler::Rlv2ConfirmTraderReturn => Rlv2Command::ConfirmTraderReturn,
        Handler::Rlv2ConfirmZoneReward => Rlv2Command::ConfirmZoneReward {
            item_type: parse!(RoguelikeZoneRewardRequest).item_type,
        },
        Handler::Rlv2RerollNode => Rlv2Command::RerollNode {
            node_index: parse!(RoguelikeRollNodeRequest).node_index,
        },
        Handler::Rlv2BattleFinish => Rlv2Command::BattleFinish {
            data: parse!(RoguelikeFinishBattleRequest).data,
        },
        Handler::Rlv2ChooseBattleReward => {
            let req = parse!(RoguelikeSelectRewardRequest);
            Rlv2Command::ChooseBattleReward {
                index: req.index,
                sub: req.sub,
            }
        }
        Handler::Rlv2FinishBattleReward => {
            parse!(RoguelikeFinishRewardRequest);
            Rlv2Command::FinishBattleReward
        }
        _ => unreachable!("non-RLV2 handler routed to RLV2 routes"),
    };

    let now = clock.server_time_seconds();
    let out = send_to_shard(state, uid, |reply| ShardRequest::Rlv2 {
        uid: uid.to_owned(),
        now,
        command,
        reply,
    })
    .await;
    Ok(shard_reply(out, status))
}
