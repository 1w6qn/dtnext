pub(crate) mod act38side {
    use dtnext_contract::{request, response};
    use dtnext_rules::act38side::{self, CompletePuzzle, GetInfo, PlateSlot, PuzzleInfo, UseHint};
    use dtnext_rules::GrantedItem;
    use dtnext_shard::{PlayerUpdate, UpdatePolicy, OP_ACT38SIDE};
    use serde_json::{to_vec, Value};

    use super::PlayerResponse;
    use crate::server::bad_request;
    use crate::server::PostContext;

    const FIREWORK_UPDATE: UpdatePolicy =
        UpdatePolicy::ordinary(OP_ACT38SIDE, "烟花筹委会内容包不可用");

    crate::bindings::player_commands! {
        get_info(request: request::FireworkPuzzleGetInfoRequest) =>
            PlayerUpdate::new(FIREWORK_UPDATE, act38side::get_info, encode_info).bind(GetInfo { activity_id: request.activity_id });
        complete_puzzle(request: request::FireworkCompletePuzzleRequest) prepare {
            let Ok(solution) = serde_json::from_value(request.solution_list) else {
                return bad_request();
            };
        } => PlayerUpdate::new(FIREWORK_UPDATE, act38side::complete_puzzle, encode_completed).bind(CompletePuzzle {
            activity_id: request.activity_id,
            puzzle_id: request.puzzle_id,
            solution,
        });
        use_hint(request: request::FireworkUseHintRequest) prepare {
            let Ok(solution) = serde_json::from_value(request.solution_list) else {
                return bad_request();
            };
        } => PlayerUpdate::new(FIREWORK_UPDATE, act38side::use_hint, encode_hint).bind(UseHint {
            activity_id: request.activity_id,
            puzzle_id: request.puzzle_id,
            solution,
        });
    }

    fn encode_info(info: PuzzleInfo, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
        Ok(response::act38side_get_info_body(
            &to_vec(&info.puzzle_data)?,
            &to_vec(&info.puzzle_info_map)?,
            delta,
        ))
    }

    fn encode_completed(items: Vec<GrantedItem>, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
        let rewards: Vec<_> = items
            .into_iter()
            .map(|item| {
                let mut reward = item.to_json();
                reward["charGet"] = Value::Null;
                reward
            })
            .collect();
        Ok(response::act38side_complete_puzzle_body(
            &to_vec(&rewards)?,
            delta,
        ))
    }

    fn encode_hint(slot: PlateSlot, delta: &[u8]) -> serde_json::Result<Vec<u8>> {
        Ok(response::act38side_use_hint_body(&to_vec(&slot)?, delta))
    }
}

mod side_story {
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
}
