use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{Handler, request};
use dtnext_clock::Clock;
use dtnext_rules::sandbox_v2::Action;
use dtnext_shard::ShardRequest;
use http_body_util::Full;
use hyper::Response;
use serde_json::json;

use crate::server::{bad_request, send_to_shard, shard_reply};
use crate::state::ServerState;

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
    status: u16,
) -> Result<Response<Full<Bytes>>, Infallible> {
    macro_rules! command {
        ($action:ident, $request:ident $(, $wire:literal => $field:ident)* $(,)?) => {{
            let Ok(req) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            (Action::$action, json!({$($wire: req.$field),*}))
        }};
    }

    let (action, args) = match handler {
        Handler::SandboxV2ChangeTopic => {
            command!(ChangeTopic, SandboxPermChangeTopicRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2PinTopic => {
            command!(PinTopic, SandboxPermPinTopicRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2Alchemy => {
            command!(Alchemy, SandboxV2AlchemyRequest, "topicId" => topic_id, "recipeId" => recipe_id, "count" => count)
        }
        Handler::SandboxV2BaseUpgrade => {
            command!(BaseUpgrade, SandboxV2BasementUpgradeRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2BattleFinish => {
            command!(BattleFinish, SandboxV2BattleFinishRequest, "topicId" => topic_id, "sandboxV2Data" => sandbox_v2_data, "data" => data, "battleData" => battle_data)
        }
        Handler::SandboxV2BattleStart => {
            command!(BattleStart, SandboxV2BattleStartRequest, "topicId" => topic_id, "nodeId" => node_id, "squadIdx" => squad_idx)
        }
        Handler::SandboxV2Build => {
            command!(Build, SandboxV2CraftRequest, "topicId" => topic_id, "itemId" => item_id, "count" => count, "autoSquad" => auto_squad)
        }
        Handler::SandboxV2Cook => {
            command!(Cook, SandboxV2CookFoodRequest, "topicId" => topic_id, "main" => main, "sub" => sub, "count" => count)
        }
        Handler::SandboxV2CreateGame => {
            command!(CreateGame, SandboxV2CreateGameRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2DiscardAp => {
            command!(DiscardAp, SandboxV2DiscardApRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2EatFood => {
            command!(EatFood, SandboxV2DineRequest, "topicId" => topic_id, "charInstId" => char_inst_id, "foodInstId" => food_inst_id)
        }
        Handler::SandboxV2EnterChallenge => {
            command!(EnterChallenge, SandboxV2StartChallengeRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2EventChoice => {
            command!(EventChoice, SandboxV2EventChoiceRequest, "topicId" => topic_id, "nodeId" => node_id, "eventId" => event_id, "choiceId" => choice_id)
        }
        Handler::SandboxV2ExitChallenge => {
            command!(ExitChallenge, SandboxV2ChallengeExitRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2Extract => {
            command!(Extract, SandboxV2CookDrinkRequest, "topicId" => topic_id, "material" => material, "food" => food)
        }
        Handler::SandboxV2GetChallengeReward => {
            command!(GetChallengeReward, SandboxV2GetChallengeRewardRequest, "topicId" => topic_id, "rewardIds" => reward_ids)
        }
        Handler::SandboxV2GuideLoad => {
            command!(GuideLoad, SandboxV2GuideLoadRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2HomeBuildSave => {
            command!(HomeBuildSave, SandboxV2ConstructOperationRequest, "topicId" => topic_id, "nodeId" => node_id, "operation" => operation, "catchedAnimals" => catched_animals)
        }
        Handler::SandboxV2Load => {
            command!(Load, SandboxV2ReadArchiveRequest, "topicId" => topic_id, "day" => day)
        }
        Handler::SandboxV2MonthBattleFinish => {
            command!(MonthBattleFinish, SandboxV2BattleFinishRequest, "topicId" => topic_id, "sandboxV2Data" => sandbox_v2_data, "data" => data, "battleData" => battle_data)
        }
        Handler::SandboxV2MonthBattleStart => {
            command!(MonthBattleStart, SandboxV2MonthBattleStartRequest, "topicId" => topic_id, "squadIdx" => squad_idx, "monthRushId" => month_rush_id)
        }
        Handler::SandboxV2NextDay => {
            command!(NextDay, SandboxV2NextDayRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2RacingBattleFinish => {
            command!(RacingBattleFinish, SandboxV2RacingBattleFinishRequest, "topicId" => topic_id, "racingData" => racing_data, "data" => data, "battleData" => battle_data)
        }
        Handler::SandboxV2RacingBattleStart => {
            command!(RacingBattleStart, SandboxV2RacingBattleStartRequest, "topicId" => topic_id, "nodeId" => node_id, "instId" => inst_id)
        }
        Handler::SandboxV2RacingLearnTalent => {
            command!(RacingLearnTalent, SandboxV2RacingLearnTalentRequest, "topicId" => topic_id, "instId" => inst_id)
        }
        Handler::SandboxV2RacingRegister => {
            command!(RacingRegister, SandboxV2RacingRegisterRequest, "topicId" => topic_id, "instId" => inst_id)
        }
        Handler::SandboxV2RacingRelease => {
            command!(RacingRelease, SandboxV2RacingReleaseRequest, "topicId" => topic_id, "instIds" => inst_ids, "tmp" => tmp)
        }
        Handler::SandboxV2RacingSaveMark => {
            command!(RacingSaveMark, SandboxV2RacingSaveMarkRequest, "topicId" => topic_id, "instId" => inst_id, "mark" => mark)
        }
        Handler::SandboxV2RemoveSupply => {
            command!(RemoveSupply, SandboxV2RemoveSupplyRequest, "topicId" => topic_id, "charInstId" => char_inst_id)
        }
        Handler::SandboxV2RiftClose => {
            command!(RiftClose, SandboxV2RiftCloseRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2RiftCreate => {
            command!(RiftCreate, SandboxV2RiftCreateRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2RiftSetDifficulty => {
            command!(RiftSetDifficulty, SandboxV2RiftSetDifficultyRequest, "topicId" => topic_id, "difficulty" => difficulty)
        }
        Handler::SandboxV2RiftSetTeam => {
            command!(RiftSetTeam, SandboxV2RiftSetTeamRequest, "topicId" => topic_id, "team" => team)
        }
        Handler::SandboxV2RiftSettle => {
            command!(RiftSettle, SandboxV2RiftSettleRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2SetSquad => {
            command!(SetSquad, SandboxV2SetSquadRequest, "topicId" => topic_id, "index" => index, "slots" => slots, "tools" => tools)
        }
        Handler::SandboxV2SetSupply => {
            command!(SetSupply, SandboxV2SetSupplyRequest, "topicId" => topic_id, "charList" => char_list)
        }
        Handler::SandboxV2SettleChallenge => {
            command!(SettleChallenge, SandboxV2ChallengeSettleRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2SettleDay => {
            command!(SettleDay, SandboxV2SettleDayRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2SettleGame => {
            command!(SettleGame, SandboxV2SettleGameRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2ShopBuy => {
            command!(ShopBuy, SandboxV2ShopBuyRequest, "topicId" => topic_id, "index" => index, "count" => count)
        }
        Handler::SandboxV2StartMission => {
            command!(StartMission, SandboxV2ExpeditionRequest, "topicId" => topic_id, "nodeId" => node_id, "eventId" => event_id, "choiceId" => choice_id, "charList" => char_list)
        }
        Handler::SandboxV2SwitchMode => {
            command!(SwitchMode, SandboxV2ExploreModeRequest, "topicId" => topic_id, "mode" => mode)
        }
        Handler::SandboxV2ToLoad => {
            command!(ToLoad, SandboxV2LoadArchiveRequest, "topicId" => topic_id)
        }
        Handler::SandboxV2UnlockTech => {
            command!(UnlockTech, SandboxV2ScienceUnlockRequest, "topicId" => topic_id, "techId" => tech_id)
        }
        _ => unreachable!("sandboxV2 handler"),
    };
    let result = send_to_shard(state, uid, |reply| ShardRequest::SandboxV2 {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        action,
        args,
        reply,
    })
    .await;
    Ok(shard_reply(result, status))
}
