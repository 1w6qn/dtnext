use bytes::Bytes;
use dtnext_contract::{request, BodyError, Handler};
use dtnext_clock::Clock;
use dtnext_shard::{
    Act25SideCommand, Act27SideCommand, Act29SideCommand, Act35SideCommand, Act42SideCommand,
    Act44SideCommand, Act45SideAction, Act54SideCommand, ShardRequest, ShardResult,
};
use http_body_util::Full;
use hyper::Response;
use tokio::sync::oneshot;

use crate::server::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

// 仅收录“解析契约请求，投递一次分片命令”的活动。额外校验、助战或结算副作用留在专用路由中。
// 同一张表生成总路由的匹配模式和请求转换，避免漏接 handler 或退回通用 JSON 解析。
macro_rules! direct_side_activities {
    ($(
        $family:ident { $id:ident: $req:ident.$wire_id:ident, $op:ident: $ty:ident } {
            $( $handler:path: $parser:ident => $command:expr; )+
        }
    )+) => {
        macro_rules! handlers {
            () => { $( $( $handler )|+ )|+ };
        }
        pub(in crate::server) use handlers;

        enum Command {
            $( $family(String, $ty), )+
        }

        impl Command {
            fn parse(handler: Handler, body: &[u8]) -> Result<Self, BodyError> {
                Ok(match handler {
                    $($(
                        $handler => {
                            let $req = request::$parser::parse(body)?;
                            Self::$family($req.$wire_id, $command)
                        }
                    )+)+
                    _ => unreachable!("not a direct side activity handler: {handler:?}"),
                })
            }

            fn into_request(
                self,
                uid: String,
                now: i64,
                reply: oneshot::Sender<ShardResult>,
            ) -> ShardRequest {
                match self {
                    $( Self::$family(id, op) => ShardRequest::$family {
                        uid, now, $id: id, $op: op, reply,
                    }, )+
                }
            }
        }
    };
}

direct_side_activities! {
    Act25Side { edition: req.act_id, command: Act25SideCommand } {
        Handler::Act25sideDailyRefresh: Act25sideDailyRefreshRequest => Act25SideCommand::DailyRefresh;
        Handler::Act25sideHarvest: Act25sideDailyHarvestRequest => Act25SideCommand::Harvest;
        Handler::Act25sideInvestigate: Act25sideResearchRequest =>
            Act25SideCommand::Investigate(req.area_id);
        Handler::Act25sideFinishInvestigation: Act25sideFinishInvestigationRequest =>
            Act25SideCommand::FinishInvestigation(req.area_id);
    }

    Act27Side { activity_id: req.activity_id, command: Act27SideCommand } {
        Handler::Act27sideNextDay: GroceryNextDayRequest => Act27SideCommand::NextDay;
        Handler::Act27sideSaleStart: GroceryStartSaleRequest => Act27SideCommand::Start;
        Handler::Act27sideInquirePurchase: GroceryOrderInquireRequest =>
            Act27SideCommand::InquirePurchase { good_id: req.good_id, shop_id: req.shop_id };
        Handler::Act27sidePurchase: GroceryOrderPurchaseRequest =>
            Act27SideCommand::Purchase { strategy_ids: req.strategy_ids };
        Handler::Act27sideInquireSell: GrocerySellInquireRequest => Act27SideCommand::InquireSell;
        Handler::Act27sideSell: GrocerySellRequest => Act27SideCommand::Sell { price: req.price };
        Handler::Act27sideSaleSettle: GrocerySaleSettleRequest => Act27SideCommand::Settle;
    }

    Act29Side { act_id: req.act_id, command: Act29SideCommand } {
        Handler::Act29sideStartMajorInvest: TuningStartMajorInvestRequest =>
            Act29SideCommand::StartMajorInvest;
        Handler::Act29sideSyncthesize: TuningProductMusicRequest =>
            Act29SideCommand::Synthesise { fragments: req.fragments, orche_id: req.orche_id };
        Handler::Act29sideCommitMelody: TuningChatCommitRequest =>
            Act29SideCommand::CommitMelody { melody_id: req.melody_id, npc: req.npc };
    }

    Act35Side { activity_id: req.activity_id, command: Act35SideCommand } {
        Handler::Act35sideCreate: CarvingCreateGameRequest =>
            Act35SideCommand::Create { challenge_id: req.challenge_id };
        Handler::Act35sideToBuy: CarvingShopToBuyRequest => Act35SideCommand::ToBuy;
        Handler::Act35sideRefreshShop: CarvingRefreshShopRequest => Act35SideCommand::RefreshShop;
        Handler::Act35sideBuyCard: CarvingShopBuyCardRequest =>
            Act35SideCommand::BuyCard { slot: req.slot };
        Handler::Act35sideBuySlot: CarvingShopBuySlotRequest => Act35SideCommand::BuySlot;
        Handler::Act35sideToProcess: CarvingShopToProcessRequest => Act35SideCommand::ToProcess;
        Handler::Act35sideProcess: CarvingProcessRequest =>
            Act35SideCommand::Process { cards: req.cards };
        Handler::Act35sideNextRound: CarvingNextRoundRequest => Act35SideCommand::NextRound;
        Handler::Act35sideSettle: CarvingSettleRequest => Act35SideCommand::Settle;
    }

    Act42Side { activity_id: req.activity_id, command: Act42SideCommand } {
        Handler::Act42sideGetDailyRewards: Act42sideDailyRewardRequest =>
            Act42SideCommand::GetDailyRewards;
        Handler::Act42sideGetDailyTrustedItem: Act42sideTrustTokenRequest =>
            Act42SideCommand::GetDailyTrustedItem;
        Handler::Act42sideAcceptTask: Act42sideAcceptTaskRequest =>
            Act42SideCommand::AcceptTask { task_id: req.task_id };
        Handler::Act42sideConfirmTask: Act42sideSubmitTaskRequest =>
            Act42SideCommand::ConfirmTask { task_id: req.task_id };
    }

    Act44Side { activity_id: req.activity_id, command: Act44SideCommand } {
        Handler::Act44sideStartGame: InformantStartGameRequest => Act44SideCommand::StartGame;
        Handler::Act44sideNextState: InformantNextStateRequest =>
            Act44SideCommand::NextState { state: req.state };
        Handler::Act44sideSelectChoice: InformantSelectChoiceRequest =>
            Act44SideCommand::SelectChoice { index: req.index };
        Handler::Act44sideUseInsight: InformantUseInsightRequest => Act44SideCommand::UseInsight;
    }

    Act45Side { activity_id: req.activity_id, action: Act45SideAction } {
        Handler::Act45sideConfirmChar: Act45SideConfirmCharRequest => Act45SideAction::ConfirmChar;
        Handler::Act45sideConfirmMail: Act45SideConfirmMailRequest => Act45SideAction::ConfirmMail;
    }

    Act54Side { activity_id: req.activity_id, command: Act54SideCommand } {
        Handler::Act54sideReading: Act54SideDivineRequest =>
            Act54SideCommand::Reading { spread_id: req.spread_id };
        Handler::Act54sideGetFinalReward: Act54SideGetCollectionRewardRequest =>
            Act54SideCommand::GetFinalReward;
    }
}

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Response<Full<Bytes>> {
    let Ok(command) = Command::parse(handler, body) else {
        return bad_request();
    };
    let out = send_to_shard(state, uid, |reply| {
        command.into_request(uid.to_owned(), clock.server_time_seconds(), reply)
    })
    .await;
    shard_reply(out, status)
}
