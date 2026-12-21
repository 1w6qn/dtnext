use dtnext_contract::request;
use dtnext_shard::player_ops::autochess::AutoChessVerify1;
use serde_json::{Value, json};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, send_to_shard, service_unavailable};
use crate::state::ServerState;

crate::bindings::player_commands! {
    battle_start(r: request::Act1VAutoChessBattleStartRequest) => AutoChessVerify1 {
        action: "battleStart",
        args: json!({"actId": r.act_id}),
    };
    battle_finish(r: request::Act1VAutoChessBattleFinishRequest) => AutoChessVerify1 {
        action: "battleFinish",
        args: json!({"actId": r.act_id, "data": r.data, "battleData": r.battle_data}),
    };
    remove_chess_pool_char(r: request::Act1VAutoChessRemoveChessPoolCharRequest) => AutoChessVerify1 {
        action: "removeChessPoolChar",
        args: json!({"actId": r.act_id, "chessId": r.chess_id}),
    };
    set_chess_pool_deploy(r: request::Act1VAutoChessSetChessPoolDeployRequest) => AutoChessVerify1 {
        action: "setChessPoolDeploy",
        args: json!({"actId": r.act_id, "chessPool": r.chess_pool}),
    };
    set_chess_pool_diy_char(r: request::Act1VAutoChessSetChessPoolDiyCharRequest) => AutoChessVerify1 {
        action: "setChessPoolDiyChar",
        args: json!({"actId": r.act_id, "diyChessPool": r.diy_chess_pool}),
    };
    choose_band(r: request::Act1VAutoChessChooseBandRequest) => AutoChessVerify1 {
        action: "chooseBand",
        args: json!({"actId": r.act_id, "bandId": r.band_id}),
    };
    settle_game(r: request::Act1VAutoChessSettleGameRequest) => AutoChessVerify1 {
        action: "settleGame",
        args: json!({"actId": r.act_id, "quiteBattle": r.quite_battle}),
    };
    start_game(r: request::Act1VAutoChessStartGameRequest) => AutoChessVerify1 {
        action: "startGame",
        args: json!({"actId": r.act_id, "modeId": r.mode_id}),
    };
    sync_chess_pool(r: request::Act1VAutoChessSyncChessPoolRequest) => AutoChessVerify1 {
        action: "syncChessPool",
        args: json!({"actId": r.act_id}),
    };
    choose_talent(r: request::AutoChessChooseTalentRequest) => AutoChessVerify1 {
        action: "chooseTalent",
        args: json!({"actId": r.act_id, "effectId": r.effect_id}),
    };
    buy(r: request::AutoChessBuyRequest) => AutoChessVerify1 {
        action: "buy",
        args: json!({
            "actId": r.act_id,
            "storeSlotType": r.store_slot_type,
            "slotId": r.slot_id,
            "gameInfo": r.game_info
        }),
    };
    sale(r: request::AutoChessSaleRequest) => AutoChessVerify1 {
        action: "sale",
        args: json!({"actId": r.act_id, "instId": r.inst_id}),
    };
    freeze_store(r: request::AutoChessFreezeStoreRequest) => AutoChessVerify1 {
        action: "freezeStore",
        args: json!({"actId": r.act_id, "opt": r.opt}),
    };
    refresh_store(r: request::AutoChessRefreshStoreRequest) => AutoChessVerify1 {
        action: "refreshStore",
        args: json!({"actId": r.act_id}),
    };
    update_store(r: request::AutoChessUpdateStoreRequest) => AutoChessVerify1 {
        action: "updateStore",
        args: json!({"actId": r.act_id}),
    };
    wear_equipment(r: request::AutoChessWearEquipmentRequest) => AutoChessVerify1 {
        action: "wearEquipment",
        args: json!({
            "actId": r.act_id,
            "charInst": r.char_inst,
            "equipInst": r.equip_inst,
            "unloadInst": r.unload_inst,
            "changeEquip": r.change_equip
        }),
    };
    use_spell(r: request::AutoChessUseSpellRequest) => AutoChessVerify1 {
        action: "useSpell",
        args: json!({
            "actId": r.act_id,
            "instId": r.inst_id,
            "charChessInsts": r.char_chess_insts,
            "gameInfo": r.game_info
        }),
    };
    round_battle_start(r: request::AutoChessRoundBattleStartRequest) => AutoChessVerify1 {
        action: "roundBattleStart",
        args: json!({
            "actId": r.act_id,
            "dispatchCharChess": r.dispatch_char_chess,
            "gameInfo": r.game_info
        }),
    };
    round_battle_finish(r: request::AutoChessRoundBattleFinishRequest) => AutoChessVerify1 {
        action: "roundBattleFinish",
        args: json!({"actId": r.act_id, "data": r.data}),
    };
}

pub(crate) async fn get_friend_char_assist_list(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessGetFriendAssistListRequest,
) -> PlayerResponse {
    let player = ctx.player();
    if request.char_id.is_empty() {
        return bad_request();
    }
    let mut args = json!({"actId": request.act_id, "charId": request.char_id});
    match assist_list(&ctx.state, player.uid, player.now, &args).await {
        Ok(entries) => args["assistList"] = Value::Array(entries),
        Err(response) => return response,
    }
    player
        .execute(AutoChessVerify1 {
            action: "getFriendCharAssistList",
            args,
        })
        .await
}

pub(crate) async fn set_chess_pool_assist(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessSetFriendAssistRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let now = player.now;
    let uid = ctx.uid.as_str();
    let state = ctx.state.as_ref();
    let lender = &request.assist_uid;
    if lender == uid || !state.autochess_uid_is_valid(lender) || request.assist_chess_id.is_empty()
    {
        return bad_request();
    }
    let Some(alias) = state.social.read(|social| {
        social
            .friends(uid)
            .iter()
            .find(|friend| &friend.uid == lender)
            .map(|friend| friend.alias.clone())
    }) else {
        return bad_request();
    };
    let mut args = json!({"actId": request.act_id, "assistChessId": request.assist_chess_id});
    let mut candidate = match assist_candidate(state, lender, now, &args).await {
        Ok(candidate) if candidate["slot"]["assistInfo"].is_object() => candidate,
        Ok(_) => return bad_request(),
        Err(response) => return response,
    };
    let mut slot = candidate["slot"].take();
    slot["assistInfo"]["alias"] = Value::String(alias);
    args["assistUid"] = Value::String(request.assist_uid);
    args["assistSlot"] = slot;
    player
        .execute(AutoChessVerify1 {
            action: "setChessPoolAssist",
            args,
        })
        .await
}

async fn assist_candidate(
    state: &ServerState,
    uid: &str,
    now: i64,
    args: &Value,
) -> Result<Value, PlayerResponse> {
    let result = send_to_shard(state, uid, now, AutoChessVerify1 {
        action: "assistCandidate",
        args: args.clone(),
    }).await;
    super::decode_reply(result, None)
}

async fn assist_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    query: &Value,
) -> Result<Vec<Value>, PlayerResponse> {
    let friends = state.social.read(|social| {
        social.friends(uid).iter().filter(|friend| friend.uid != uid)
            .map(|friend| (friend.uid.clone(), friend.alias.clone()))
            .collect::<Vec<_>>()
    });
    let mut entries = Vec::new();
    for (friend, alias) in friends {
        if !state.autochess_uid_is_valid(&friend) {
            continue;
        }
        let mut candidate = assist_candidate(state, &friend, now, query).await?;
        if candidate.is_null() {
            continue;
        }
        let Some(rank) = candidate["rank"].as_i64() else {
            return Err(service_unavailable());
        };
        let Some(entry) = candidate.get_mut("entry").filter(|entry| entry.is_object()) else {
            return Err(service_unavailable());
        };
        entry["aliasName"] = Value::String(alias);
        entry["isFriend"] = json!(true);
        entry["canRequestFriend"] = json!(false);
        entries.push((rank, friend, entry.take()));
    }
    entries.sort_unstable_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    Ok(entries
        .into_iter()
        .take(10)
        .map(|(_, _, entry)| entry)
        .collect())
}
