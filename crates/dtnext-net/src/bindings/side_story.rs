pub(crate) mod act17side;
pub(crate) mod act25side;
pub(crate) mod act38side;
pub(crate) mod firework_workshop;

use dtnext_contract::request;
use dtnext_shard::player_ops::side_story::{
    Act35SideCommand, Act42SideCommand, Act44SideCommand,
    Act54SideCommand,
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

        act54side => Act54Side { activity_id: req.activity_id, command } {
            reading: Act54SideDivineRequest =>
                Act54SideCommand::Reading { spread_id: req.spread_id };
            get_final_reward: Act54SideGetCollectionRewardRequest =>
                Act54SideCommand::GetFinalReward;
        }
    }
