//! 集成战略路由：协议解析与分片命令投递。

use std::convert::Infallible;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Response;

use dtnext_contract::{Handler, request};
use dtnext_core::Clock;
use dtnext_rules::rlv2::CopperCommand;
use dtnext_shard::{Rlv2Command, Rlv2SarkazCommand, ShardRequest};

use super::{assist_routes, bad_request, send_to_shard, shard_reply};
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
        Handler::Rlv2UseTotem => {
            let req = parse!(RL03UseTotemRequest);
            Rlv2Command::UseTotem {
                totem_index: req.totem_index,
                node_index: req.node_index.unwrap_or_default(),
            }
        }
        Handler::Rlv2CopperRedraw => Rlv2Command::Copper(CopperCommand::Redraw {
            freeze_indexes: parse!(RoguelikeRedrawCopperRequest).freeze_indexes.unwrap_or_default(),
        }),
        Handler::Rlv2CopperConfirmDraw => {
            parse!(RoguelikeConfirmDrawCopperRequest);
            Rlv2Command::Copper(CopperCommand::ConfirmDraw)
        }
        Handler::Rlv2CopperChange => Rlv2Command::Copper(CopperCommand::Change {
            index: parse!(RoguelikeChangeCopperRequest).index.unwrap_or_default(),
        }),
        Handler::Rlv2CopperGild => {
            let req = parse!(RoguelikeGildRequest);
            Rlv2Command::Copper(CopperCommand::Gild {
                choice: req.choice,
                leave: req.leave.unwrap_or(false),
            })
        }
        Handler::Rlv2ReadEndingChange => {
            parse!(RoguelikeReadEndingChangeRequest);
            Rlv2Command::ReadEndingChange
        }
        Handler::Rlv2NodeMissionConfirm => {
            parse!(RoguelikeConfirmNodeMissionRequest);
            Rlv2Command::NodeMission(dtnext_shard::NodeMissionAction::Confirm)
        }
        Handler::Rlv2NodeMissionGiveUp => {
            parse!(RoguelikeGiveUpNodeMissionRequest);
            Rlv2Command::NodeMission(dtnext_shard::NodeMissionAction::GiveUp)
        }
        Handler::Rlv2NodeMissionCloseTip => {
            parse!(RoguelikeReadMissionTipRequest);
            Rlv2Command::NodeMission(dtnext_shard::NodeMissionAction::CloseTip)
        }
        Handler::Rlv2SetPinned => Rlv2Command::SetPinned {
            id: parse!(RoguelikePinTopicRequest).id,
        },
        Handler::Rlv2MoveAndBattleStart => {
            let req = parse!(RoguelikeStartBattleRequest);
            Rlv2Command::MoveAndBattleStart {
                to: req.to,
                stage_id: req.stage_id,
                squad: req.squad,
            }
        }
        Handler::Rlv2MoveTo => Rlv2Command::MoveTo {
            to: parse!(RoguelikeMoveToRequest).to,
        },
        Handler::Rlv2SelectChoice => Rlv2Command::SelectChoice {
            choice: parse!(RoguelikeSelectChoiceRequest).choice,
        },
        Handler::Rlv2ActiveRecruitTicket => Rlv2Command::ActiveRecruitTicket {
            id: parse!(Rlv2ActivateTicketRequest).id,
        },
        Handler::Rlv2RecruitChar => {
            let req = parse!(Rlv2RecruitCharRequest);
            Rlv2Command::RecruitChar {
                ticket_index: req.ticket_index,
                option_id: req.option_id,
            }
        }
        Handler::Rlv2CloseRecruitTicket => Rlv2Command::CloseRecruitTicket {
            id: parse!(RoguelikeCloseTicketRequest).id,
        },
        Handler::Rlv2GetTicketAssistList => {
            let req = parse!(RoguelikeGetTicketAssistListRequest);
            let Some(page) = state.assist_refresh.next_ticket_page(
                uid, &req.profession, clock.server_time_seconds(),
            ) else {
                return Ok(bad_request());
            };
            let assist_list = match assist_routes::providers(state, uid, page, true).await {
                Ok(profiles) => profiles,
                Err(reply) => return Ok(reply),
            };
            Rlv2Command::GetTicketAssistList {
                ticket_index: req.ticket_index,
                profession: req.profession,
                assist_list,
            }
        }
        Handler::Rlv2RecruitAssistChar => {
            let req = parse!(RoguelikeRecruitAssistCharRequest);
            Rlv2Command::RecruitAssistChar {
                ticket_index: req.ticket_index,
                profession: req.profession,
                assist_uid: req.assist_uid,
                assist_char_id: req.assist_char_id,
            }
        }
        Handler::Rlv2StashRecruitTicket => Rlv2Command::StashRecruitTicket {
            index: parse!(RoguelikeStashTicketRequest).index,
        },
        Handler::Rlv2UseStashedTicket => Rlv2Command::UseStashedTicket {
            id: parse!(RoguelikeStashedTicketUseRequest).id,
        },
        Handler::Rlv2DiceChoice => Rlv2Command::DiceChoice {
            choice: parse!(RoguelikeDiceChoiceRequest).choice,
        },
        Handler::Rlv2LoseFragment => Rlv2Command::Sarkaz(Rlv2SarkazCommand::LoseFragment {
            fragment_index: parse!(RL04LoseFragmentRequest).fragment_index,
        }),
        Handler::Rlv2UseInspiration => Rlv2Command::Sarkaz(Rlv2SarkazCommand::UseInspiration {
            fragment_index: parse!(RL04UseInspirationRequest).fragment_index,
        }),
        Handler::Rlv2SetTroopCarry => Rlv2Command::Sarkaz(Rlv2SarkazCommand::SetTroopCarry {
            troop_carry: parse!(RL04SetFragmentCharRequest).troop_carry,
        }),
        Handler::Rlv2Alchemy => {
            let req = parse!(RL04StartAlchemyRequest);
            Rlv2Command::Sarkaz(Rlv2SarkazCommand::Alchemy {
                leave: req.leave,
                fragment_index: req.fragment_index.unwrap_or_default(),
            })
        }
        Handler::Rlv2AlchemyReward => Rlv2Command::Sarkaz(Rlv2SarkazCommand::AlchemyReward {
            index: parse!(RL04ClaimAlchemyRewardRequest).index,
        }),
        Handler::Rlv2UpgradeNode => Rlv2Command::Sarkaz(Rlv2SarkazCommand::UpgradeNode {
            node_type: parse!(RoguelikeUpgradeNodeRequest).node_type,
        }),
        Handler::Rlv2ExpeditionChoice => {
            let req = parse!(RoguelikeExpeditionRequest);
            Rlv2Command::ExpeditionChoice { choice: req.choice, leave: req.leave.unwrap_or(false) }
        }
        Handler::Rlv2ConfirmExpeditionReturn => {
            parse!(RoguelikeExpedReturnRequest);
            Rlv2Command::ConfirmExpeditionReturn
        }
        Handler::Rlv2UnlockBuff => {
            let req = parse!(RoguelikeTopicUnlockBuffRequest);
            Rlv2Command::UnlockBuff {
                theme: req.theme,
                buff: req.buff,
            }
        }
        Handler::Rlv2RefreshMonthMission => {
            let req = parse!(RoguelikeTopicRefreshMissionRequest);
            Rlv2Command::RefreshMonthMission { theme: req.theme, index: req.index }
        }
        Handler::Rlv2ClaimSamples => {
            let req = parse!(RoguelikeTopicBpGetRewardRequest);
            Rlv2Command::ClaimSamples { theme: req.theme, rewards: req.rewards }
        }
        Handler::Rlv2PurchaseLevels => {
            let req = parse!(RoguelikeTopicBattlePassPurchaseRequest);
            Rlv2Command::PurchaseLevels { theme: req.theme, reward: req.reward, cost: req.cost }
        }
        Handler::Rlv2SacrificeChoice => {
            let req = parse!(RoguelikeSacrificeRequest);
            Rlv2Command::ScrapSacrificeChoice {
                choice: req.choice,
                leave: req.leave.unwrap_or(false),
            }
        }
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
        Handler::Rlv2ScrapChangeVehicle => {
            let req = parse!(RoguelikeChangeVehicleRequest);
            let inst_id = if req.to_walk {
                None
            } else {
                let Some(inst_id) = req.scrap_inst_id else {
                    return Ok(bad_request());
                };
                Some(inst_id)
            };
            Rlv2Command::ScrapChangeVehicle { inst_id }
        }
        Handler::Rlv2ScrapLoseScrap => Rlv2Command::ScrapDiscard {
            inst_id: parse!(RoguelikeDiscardScrapRequest).inst_id,
        },
        Handler::Rlv2ScrapIdentify => Rlv2Command::ScrapIdentify {
            count: parse!(RoguelikeSeedIdentifyRequest).count,
        },
        Handler::Rlv2SpecialZoneLeave => {
            parse!(RoguelikeSpecialZoneLeaveRequest);
            Rlv2Command::LeaveSpecialZone
        }
        Handler::Rlv2GridZoneMoveTo => {
            let req = parse!(RoguelikeStepMoveToRequest);
            Rlv2Command::GridZoneMoveTo {
                route: serde_json::json!(req.route),
            }
        }
        Handler::Rlv2GridZoneMoveAndBattleStart => {
            let req = parse!(RoguelikeStepMoveToAndStartBattleRequest);
            Rlv2Command::GridZoneMoveAndBattleStart {
                route: serde_json::json!(req.route),
                stage_id: req.stage_id,
                squad: req.squad,
            }
        }
        Handler::Rlv2GridZoneEmptyStep => {
            parse!(RoguelikeEmptyStepRequest);
            Rlv2Command::GridZoneEmptyStep
        }
        Handler::Rlv2GridZoneReadStepZero => {
            parse!(RoguelikeReadStepZeroRequest);
            Rlv2Command::GridZoneReadStepZero
        }
        Handler::Rlv2BattleFinish => {
            let req = parse!(Rlv2FinishBattleRequest);
            Rlv2Command::BattleFinish {
                data: req.data,
                sky_snapshot: req.rlv2_data["battleSnapshot"].as_str().map(str::to_owned),
            }
        }
        Handler::Rlv2ChooseBattleReward => {
            let req = parse!(Rlv2SelectRewardRequest);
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
