use dtnext_contract::request;
use dtnext_rules::sandbox_v2::Action;
use dtnext_shard::player_ops::sandbox::SandboxV2;
use serde_json::json;

use crate::bindings::PlayerResponse;
use crate::server::PostContext;

macro_rules! command {
    ($name:ident, $request:ident, $action:ident $(, $wire:literal => $field:ident)* $(,)?) => {
        pub(crate) async fn $name(ctx: PostContext<'_>, req: request::$request) -> PlayerResponse {
            let args = json!({"topicId": req.topic_id $(, $wire: req.$field)*});
            ctx.player()
                .execute(SandboxV2 { action: Action::$action, args })
                .await
        }
    };
}

command!(change_topic, SandboxPermChangeTopicRequest, ChangeTopic);
command!(pin_topic, SandboxPermPinTopicRequest, PinTopic);
command!(alchemy, SandboxV2AlchemyRequest, Alchemy, "recipeId" => recipe_id, "count" => count);
command!(base_upgrade, SandboxV2BasementUpgradeRequest, BaseUpgrade);
command!(battle_finish, SandboxV2BattleFinishRequest, BattleFinish,
    "sandboxV2Data" => sandbox_v2_data, "data" => data, "battleData" => battle_data
);
command!(battle_start, SandboxV2BattleStartRequest, BattleStart, "nodeId" => node_id, "squadIdx" => squad_idx);
command!(build, SandboxV2CraftRequest, Build, "itemId" => item_id, "count" => count, "autoSquad" => auto_squad);
command!(cook, SandboxV2CookFoodRequest, Cook, "main" => main, "sub" => sub, "count" => count);
command!(create_game, SandboxV2CreateGameRequest, CreateGame);
command!(discard_ap, SandboxV2DiscardApRequest, DiscardAp);
command!(eat_food, SandboxV2DineRequest, EatFood, "charInstId" => char_inst_id, "foodInstId" => food_inst_id);
command!(enter_challenge, SandboxV2StartChallengeRequest, EnterChallenge);
command!(event_choice, SandboxV2EventChoiceRequest, EventChoice,
    "nodeId" => node_id, "eventId" => event_id, "choiceId" => choice_id
);
command!(exit_challenge, SandboxV2ChallengeExitRequest, ExitChallenge);
command!(extract, SandboxV2CookDrinkRequest, Extract, "material" => material, "food" => food);
command!(get_challenge_reward, SandboxV2GetChallengeRewardRequest, GetChallengeReward, "rewardIds" => reward_ids);
command!(guide_load, SandboxV2GuideLoadRequest, GuideLoad);
command!(home_build_save, SandboxV2ConstructOperationRequest, HomeBuildSave,
    "nodeId" => node_id, "operation" => operation, "catchedAnimals" => catched_animals
);
command!(load, SandboxV2ReadArchiveRequest, Load, "day" => day);
command!(month_battle_finish, SandboxV2BattleFinishRequest, MonthBattleFinish,
    "sandboxV2Data" => sandbox_v2_data, "data" => data, "battleData" => battle_data
);
command!(month_battle_start, SandboxV2MonthBattleStartRequest, MonthBattleStart,
    "squadIdx" => squad_idx, "monthRushId" => month_rush_id
);
command!(next_day, SandboxV2NextDayRequest, NextDay);
command!(racing_battle_finish, SandboxV2RacingBattleFinishRequest, RacingBattleFinish,
    "racingData" => racing_data, "data" => data, "battleData" => battle_data
);
command!(racing_battle_start, SandboxV2RacingBattleStartRequest, RacingBattleStart,
    "nodeId" => node_id, "instId" => inst_id
);
command!(racing_learn_talent, SandboxV2RacingLearnTalentRequest, RacingLearnTalent, "instId" => inst_id);
command!(racing_register, SandboxV2RacingRegisterRequest, RacingRegister, "instId" => inst_id);
command!(racing_release, SandboxV2RacingReleaseRequest, RacingRelease, "instIds" => inst_ids, "tmp" => tmp);
command!(racing_save_mark, SandboxV2RacingSaveMarkRequest, RacingSaveMark, "instId" => inst_id, "mark" => mark);
command!(remove_supply, SandboxV2RemoveSupplyRequest, RemoveSupply, "charInstId" => char_inst_id);
command!(rift_close, SandboxV2RiftCloseRequest, RiftClose);
command!(rift_create, SandboxV2RiftCreateRequest, RiftCreate);
command!(rift_set_difficulty, SandboxV2RiftSetDifficultyRequest, RiftSetDifficulty, "difficulty" => difficulty);
command!(rift_set_team, SandboxV2RiftSetTeamRequest, RiftSetTeam, "team" => team);
command!(rift_settle, SandboxV2RiftSettleRequest, RiftSettle);
command!(set_squad, SandboxV2SetSquadRequest, SetSquad, "index" => index, "slots" => slots, "tools" => tools);
command!(set_supply, SandboxV2SetSupplyRequest, SetSupply, "charList" => char_list);
command!(settle_challenge, SandboxV2ChallengeSettleRequest, SettleChallenge);
command!(settle_day, SandboxV2SettleDayRequest, SettleDay);
command!(settle_game, SandboxV2SettleGameRequest, SettleGame);
command!(shop_buy, SandboxV2ShopBuyRequest, ShopBuy, "index" => index, "count" => count);
command!(start_mission, SandboxV2ExpeditionRequest, StartMission,
    "nodeId" => node_id, "eventId" => event_id, "choiceId" => choice_id, "charList" => char_list
);
command!(switch_mode, SandboxV2ExploreModeRequest, SwitchMode, "mode" => mode);
command!(to_load, SandboxV2LoadArchiveRequest, ToLoad);
command!(unlock_tech, SandboxV2ScienceUnlockRequest, UnlockTech, "techId" => tech_id);
