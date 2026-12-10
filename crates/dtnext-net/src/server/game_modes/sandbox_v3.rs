use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{Handler, request};
use dtnext_clock::Clock;
use dtnext_rules::sandbox_v3::Action;
use dtnext_shard::ShardRequest;
use http_body_util::Full;
use hyper::Response;
use serde_json::json;

use crate::server::{bad_request, resolve_assist_snapshot, send_to_shard, shard_reply};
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
            let Ok(body) = request::$request::parse(body) else {
                return Ok(bad_request());
            };
            (Action::$action, json!({"topicId": body.topic_id $(, $wire: body.$field)*}))
        }};
    }

    let (action, mut args) = match handler {
        Handler::SandboxV3BattleFinish => {
            command!(BattleFinish, SandboxV3BattleFinishRequest, "sandboxV3Data" => sandbox_v3_data, "data" => data, "battleData" => battle_data)
        }
        Handler::SandboxV3BattleStart => {
            command!(BattleStart, SandboxV3BattleStartRequest)
        }
        Handler::SandboxV3ChangeDefend => {
            command!(ChangeDefend, SandboxV3ChangeDefendRequest, "zoneId" => zone_id, "operate" => operate, "chars" => chars)
        }
        Handler::SandboxV3ChooseBand => {
            command!(ChooseBand, SandboxV3ChooseBandRequest, "bandId" => band_id)
        }
        Handler::SandboxV3CreateGame => {
            command!(CreateGame, SandboxV3CreateGameRequest, "nodeId" => node_id, "difficultyId" => difficulty_id)
        }
        Handler::SandboxV3DailyRecruit => {
            command!(DailyRecruit, SandboxV3DayPassRecruitRequest, "ownChar" => own_char, "thirdChar" => third_char)
        }
        Handler::SandboxV3EatFood => {
            command!(EatFood, SandboxV3EatFoodRequest, "charInstId" => char_inst_id, "cookbook" => cookbook, "sub" => sub)
        }
        Handler::SandboxV3EventChoice => {
            command!(EventChoice, SandboxV3EventChoiceRequest, "choiceId" => choice_id, "charList" => char_list)
        }
        Handler::SandboxV3GetDailyRecruitList => {
            command!(GetDailyRecruitList, SandboxV3GetDayPassRecruitListRequest, "refresh" => refresh)
        }
        Handler::SandboxV3GiveUpGame => {
            command!(GiveUpGame, SandboxV3GiveUpGameRequest)
        }
        Handler::SandboxV3HomeEnter => {
            command!(HomeEnter, SandboxV3EnterBaseRequest)
        }
        Handler::SandboxV3HomeSave => {
            command!(HomeSave, SandboxV3BuildOut, "operation" => operation, "catchedAnimals" => catched_animals, "derivedItem" => derived_item, "placeScore" => place_score, "npcOutput" => npc_output)
        }
        Handler::SandboxV3HomeShopBuy => {
            command!(HomeShopBuy, SandboxV3BaseShopBuyRequest, "goodId" => good_id, "count" => count)
        }
        Handler::SandboxV3HomeShopSell => {
            command!(HomeShopSell, SandboxV3BaseShopSellRequest, "itemId" => item_id, "count" => count)
        }
        Handler::SandboxV3HomeUpgrade => {
            command!(HomeUpgrade, SandboxV3HomeUpgradeRequest)
        }
        Handler::SandboxV3InitRecruit => {
            command!(InitRecruit, SandboxV3InitRecruitRequest, "ownChars" => own_chars, "assistFriend" => assist_friend)
        }
        Handler::SandboxV3NextDay => {
            command!(NextDay, SandboxV3NextDayRequest)
        }
        Handler::SandboxV3ProductionHarvest => {
            command!(ProductionHarvest, SandboxV3HarvestRequest)
        }
        Handler::SandboxV3ProductionRefresh => {
            command!(ProductionRefresh, SandboxV3RefreshHarvestRequest)
        }
        Handler::SandboxV3SettleGame => {
            command!(SettleGame, SandboxV3SettleGameRequest)
        }
        Handler::SandboxV3ShopBuy => {
            command!(ShopBuy, SandboxV3ShopBuyRequest, "index" => index, "count" => count)
        }
        Handler::SandboxV3ShopBuyRecruit => {
            command!(ShopBuyRecruit, SandboxV3ShopBuyRecruitRequest)
        }
        Handler::SandboxV3ShopRefresh => {
            command!(ShopRefresh, SandboxV3ShopRefreshRequest)
        }
        Handler::SandboxV3ShopSell => {
            command!(ShopSell, SandboxV3ShopSellRequest, "itemId" => item_id, "count" => count)
        }
        Handler::SandboxV3SwitchMode => {
            command!(SwitchMode, SandboxV3SwitchModeRequest, "modeId" => mode_id)
        }
        Handler::SandboxV3UnlockTech => {
            command!(UnlockTech, SandboxV3UnlockTechRequest, "techId" => tech_id)
        }
        _ => unreachable!("sandboxV3 handler"),
    };
    if action == Action::InitRecruit && !args["assistFriend"].is_null() {
        let friend = &args["assistFriend"];
        let assist = match resolve_assist_snapshot(state, uid, friend).await {
            Ok(assist) => assist,
            Err(response) => return Ok(response),
        };
        args["assistFriend"] = json!({
            "uid": friend["uid"],
            "assistSlotIndex": friend["assistSlotIndex"],
            "charId": assist["charId"],
        });
        args["assistSnapshot"] = assist;
    }
    let result = send_to_shard(state, uid, |reply| ShardRequest::SandboxV3 {
        uid: uid.to_owned(),
        now: clock.server_time_seconds(),
        action,
        args,
        reply,
    })
    .await;
    Ok(shard_reply(result, status))
}
