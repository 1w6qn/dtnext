use dtnext_contract::request;
use dtnext_rules::sandbox_v3::Action;
use dtnext_shard::player_ops::sandbox::SandboxV3;
use serde_json::json;

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, resolve_assist_snapshot};

macro_rules! command {
    ($name:ident, $request:ident, $action:ident $(, $wire:literal => $field:ident)* $(,)?) => {
        pub(crate) async fn $name(ctx: PostContext<'_>, req: request::$request) -> PlayerResponse {
            let args = json!({"topicId": req.topic_id $(, $wire: req.$field)*});
            ctx.player()
                .execute(SandboxV3 { action: Action::$action, args })
                .await
        }
    };
}

command!(battle_finish, SandboxV3BattleFinishRequest, BattleFinish,
    "sandboxV3Data" => sandbox_v3_data, "data" => data, "battleData" => battle_data
);
command!(battle_start, SandboxV3BattleStartRequest, BattleStart);
command!(change_defend, SandboxV3ChangeDefendRequest, ChangeDefend,
    "zoneId" => zone_id, "operate" => operate, "chars" => chars
);
command!(choose_band, SandboxV3ChooseBandRequest, ChooseBand, "bandId" => band_id);
command!(create_game, SandboxV3CreateGameRequest, CreateGame,
    "nodeId" => node_id, "difficultyId" => difficulty_id
);
command!(daily_recruit, SandboxV3DayPassRecruitRequest, DailyRecruit,
    "ownChar" => own_char, "thirdChar" => third_char
);
command!(eat_food, SandboxV3EatFoodRequest, EatFood,
    "charInstId" => char_inst_id, "cookbook" => cookbook, "sub" => sub
);
command!(event_choice, SandboxV3EventChoiceRequest, EventChoice, "choiceId" => choice_id, "charList" => char_list);
command!(get_daily_recruit_list, SandboxV3GetDayPassRecruitListRequest, GetDailyRecruitList, "refresh" => refresh);
command!(give_up_game, SandboxV3GiveUpGameRequest, GiveUpGame);
command!(home_enter, SandboxV3EnterBaseRequest, HomeEnter);
command!(home_save, SandboxV3BuildOut, HomeSave,
    "operation" => operation, "catchedAnimals" => catched_animals, "derivedItem" => derived_item, "placeScore" => place_score, "npcOutput" => npc_output
);
command!(home_shop_buy, SandboxV3BaseShopBuyRequest, HomeShopBuy, "goodId" => good_id, "count" => count);
command!(home_shop_sell, SandboxV3BaseShopSellRequest, HomeShopSell, "itemId" => item_id, "count" => count);
command!(home_upgrade, SandboxV3HomeUpgradeRequest, HomeUpgrade);

pub(crate) async fn init_recruit(
    ctx: PostContext<'_>,
    req: request::SandboxV3InitRecruitRequest,
) -> PlayerResponse {
    let mut args = json!({"topicId": req.topic_id, "ownChars": req.own_chars, "assistFriend": req.assist_friend});
    if !args["assistFriend"].is_null() {
        let friend = &args["assistFriend"];
        let assist = match resolve_assist_snapshot(
            ctx.state.as_ref(),
            ctx.uid.as_str(),
            ctx.clock.server_time_seconds(),
            friend,
        )
        .await
        {
            Ok(assist) => assist,
            Err(response) => return response,
        };
        args["assistFriend"] = json!({
            "uid": friend["uid"],
            "assistSlotIndex": friend["assistSlotIndex"],
            "charId": assist["charId"],
        });
        args["assistSnapshot"] = assist;
    }
    ctx.player()
        .execute(SandboxV3 {
            action: Action::InitRecruit,
            args,
        })
        .await
}

command!(next_day, SandboxV3NextDayRequest, NextDay);
command!(
    production_harvest,
    SandboxV3HarvestRequest,
    ProductionHarvest
);
command!(
    production_refresh,
    SandboxV3RefreshHarvestRequest,
    ProductionRefresh
);
command!(settle_game, SandboxV3SettleGameRequest, SettleGame);
command!(shop_buy, SandboxV3ShopBuyRequest, ShopBuy, "index" => index, "count" => count);
command!(
    shop_buy_recruit,
    SandboxV3ShopBuyRecruitRequest,
    ShopBuyRecruit
);
command!(shop_refresh, SandboxV3ShopRefreshRequest, ShopRefresh);
command!(shop_sell, SandboxV3ShopSellRequest, ShopSell, "itemId" => item_id, "count" => count);
command!(switch_mode, SandboxV3SwitchModeRequest, SwitchMode, "modeId" => mode_id);
command!(unlock_tech, SandboxV3UnlockTechRequest, UnlockTech, "techId" => tech_id);
