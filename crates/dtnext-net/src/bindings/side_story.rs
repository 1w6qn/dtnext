    use dtnext_contract::request;
    use dtnext_shard::player_ops::side_story::{
        Act25SideCommand, Act27SideCommand, Act29SideCommand, Act35SideCommand, Act42SideCommand,
        Act44SideCommand, Act45SideAction, Act54SideCommand,
    };

    use super::PlayerResponse;
    use crate::server::PostContext;

    macro_rules! side_story_bindings {
    ($(
        $module:ident => $family:ident { $id:ident: $req:ident.$wire_id:ident, $op:ident } {
            $( $action:ident: $parser:ident => $command:expr; )+
        }
    )+) => {
        $(pub(crate) mod $module {
            use super::*;

            use dtnext_shard::player_ops::side_story::$family;

            crate::bindings::scoped_commands! {
                $family($req) { $id: $req.$wire_id, $op } {
                    $($action: $parser => $command;)+
                }
            }
        })+
    };
}

    side_story_bindings! {
        act25side => Act25Side { edition: req.act_id, command } {
            daily_refresh: Act25sideDailyRefreshRequest => Act25SideCommand::DailyRefresh;
            harvest: Act25sideDailyHarvestRequest => Act25SideCommand::Harvest;
            investigate: Act25sideResearchRequest =>
                Act25SideCommand::Investigate(req.area_id);
            finish_investigation: Act25sideFinishInvestigationRequest =>
                Act25SideCommand::FinishInvestigation(req.area_id);
        }

        act27side => Act27Side { activity_id: req.activity_id, command } {
            next_day: GroceryNextDayRequest => Act27SideCommand::NextDay;
            sale_start: GroceryStartSaleRequest => Act27SideCommand::Start;
            inquire_purchase: GroceryOrderInquireRequest =>
                Act27SideCommand::InquirePurchase { good_id: req.good_id, shop_id: req.shop_id };
            purchase: GroceryOrderPurchaseRequest =>
                Act27SideCommand::Purchase { strategy_ids: req.strategy_ids };
            inquire_sell: GrocerySellInquireRequest => Act27SideCommand::InquireSell;
            sell: GrocerySellRequest => Act27SideCommand::Sell { price: req.price };
            sale_settle: GrocerySaleSettleRequest => Act27SideCommand::Settle;
        }

        act29side => Act29Side { act_id: req.act_id, command } {
            start_major_invest: TuningStartMajorInvestRequest =>
                Act29SideCommand::StartMajorInvest;
            syncthesize: TuningProductMusicRequest =>
                Act29SideCommand::Synthesise { fragments: req.fragments, orche_id: req.orche_id };
            commit_melody: TuningChatCommitRequest =>
                Act29SideCommand::CommitMelody { melody_id: req.melody_id, npc: req.npc };
        }

        act35side => Act35Side { activity_id: req.activity_id, command } {
            create: CarvingCreateGameRequest =>
                Act35SideCommand::Create { challenge_id: req.challenge_id };
            to_buy: CarvingShopToBuyRequest => Act35SideCommand::ToBuy;
            refresh_shop: CarvingRefreshShopRequest => Act35SideCommand::RefreshShop;
            buy_card: CarvingShopBuyCardRequest =>
                Act35SideCommand::BuyCard { slot: req.slot };
            buy_slot: CarvingShopBuySlotRequest => Act35SideCommand::BuySlot;
            to_process: CarvingShopToProcessRequest => Act35SideCommand::ToProcess;
            process: CarvingProcessRequest =>
                Act35SideCommand::Process { cards: req.cards };
            next_round: CarvingNextRoundRequest => Act35SideCommand::NextRound;
            settle: CarvingSettleRequest => Act35SideCommand::Settle;
        }

        act42side => Act42Side { activity_id: req.activity_id, command } {
            get_daily_rewards: Act42sideDailyRewardRequest =>
                Act42SideCommand::GetDailyRewards;
            get_daily_trusted_item: Act42sideTrustTokenRequest =>
                Act42SideCommand::GetDailyTrustedItem;
            accept_task: Act42sideAcceptTaskRequest =>
                Act42SideCommand::AcceptTask { task_id: req.task_id };
            confirm_task: Act42sideSubmitTaskRequest =>
                Act42SideCommand::ConfirmTask { task_id: req.task_id };
        }

        act44side => Act44Side { activity_id: req.activity_id, command } {
            start_game: InformantStartGameRequest => Act44SideCommand::StartGame;
            next_state: InformantNextStateRequest =>
                Act44SideCommand::NextState { state: req.state };
            select_choice: InformantSelectChoiceRequest =>
                Act44SideCommand::SelectChoice { index: req.index };
            use_insight: InformantUseInsightRequest => Act44SideCommand::UseInsight;
        }

        act45side => Act45Side { activity_id: req.activity_id, action } {
            confirm_char: Act45SideConfirmCharRequest => Act45SideAction::ConfirmChar;
            confirm_mail: Act45SideConfirmMailRequest => Act45SideAction::ConfirmMail;
        }

        act54side => Act54Side { activity_id: req.activity_id, command } {
            reading: Act54SideDivineRequest =>
                Act54SideCommand::Reading { spread_id: req.spread_id };
            get_final_reward: Act54SideGetCollectionRewardRequest =>
                Act54SideCommand::GetFinalReward;
        }
    }
