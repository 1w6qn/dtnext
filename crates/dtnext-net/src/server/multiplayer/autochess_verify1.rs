use bytes::Bytes;
use dtnext_contract::request;
use dtnext_shard::ShardResult;
use dtnext_shard::player_ops::autochess::AutoChessVerify1;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::bindings::PlayerResponse;
use crate::server::{PostContext, bad_request, send_to_shard, service_unavailable, shard_reply};
use crate::state::ServerState;

type HttpResponse = Response<Full<Bytes>>;

pub(crate) async fn battle_start(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id});
    player
        .execute(AutoChessVerify1 {
            action: "battleStart",
            args,
        })
        .await
}

pub(crate) async fn battle_finish(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessBattleFinishRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args =
        json!({"actId": request.act_id, "data": request.data, "battleData": request.battle_data});
    player
        .execute(AutoChessVerify1 {
            action: "battleFinish",
            args,
        })
        .await
}

pub(crate) async fn remove_chess_pool_char(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessRemoveChessPoolCharRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "chessId": request.chess_id});
    player
        .execute(AutoChessVerify1 {
            action: "removeChessPoolChar",
            args,
        })
        .await
}

pub(crate) async fn set_chess_pool_deploy(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessSetChessPoolDeployRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "chessPool": request.chess_pool});
    player
        .execute(AutoChessVerify1 {
            action: "setChessPoolDeploy",
            args,
        })
        .await
}

pub(crate) async fn set_chess_pool_diy_char(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessSetChessPoolDiyCharRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "diyChessPool": request.diy_chess_pool});
    player
        .execute(AutoChessVerify1 {
            action: "setChessPoolDiyChar",
            args,
        })
        .await
}

pub(crate) async fn choose_band(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessChooseBandRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "bandId": request.band_id});
    player
        .execute(AutoChessVerify1 {
            action: "chooseBand",
            args,
        })
        .await
}

pub(crate) async fn settle_game(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessSettleGameRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "quiteBattle": request.quite_battle});
    player
        .execute(AutoChessVerify1 {
            action: "settleGame",
            args,
        })
        .await
}

pub(crate) async fn start_game(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessStartGameRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "modeId": request.mode_id});
    player
        .execute(AutoChessVerify1 {
            action: "startGame",
            args,
        })
        .await
}

pub(crate) async fn sync_chess_pool(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessSyncChessPoolRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id});
    player
        .execute(AutoChessVerify1 {
            action: "syncChessPool",
            args,
        })
        .await
}

pub(crate) async fn get_friend_char_assist_list(
    ctx: PostContext<'_>,
    request: request::Act1VAutoChessGetFriendAssistListRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let now = player.now;
    let uid = ctx.uid.as_str();
    let state = ctx.state.as_ref();
    if request.char_id.is_empty() {
        return bad_request();
    }
    let mut args = json!({"actId": request.act_id, "charId": request.char_id});
    match assist_list(state, uid, now, &args).await {
        Ok(entries) => args["assistList"] = json!(entries),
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
    let Some(friend) = state.social().read(|social| {
        social
            .friends(uid)
            .into_iter()
            .find(|friend| &friend.uid == lender)
    }) else {
        return bad_request();
    };
    let lookup = json!({"actId": request.act_id, "assistChessId": request.assist_chess_id});
    let mut candidate = match assist_candidate(state, lender, now, &lookup).await {
        Ok(candidate) if candidate["slot"]["assistInfo"].is_object() => candidate,
        Ok(_) => return bad_request(),
        Err(response) => return response,
    };
    let mut slot = candidate["slot"].take();
    slot["assistInfo"]["alias"] = json!(friend.alias);
    let args = json!({"actId": request.act_id, "assistChessId": request.assist_chess_id,
            "assistUid": lender, "assistSlot": slot});
    player
        .execute(AutoChessVerify1 {
            action: "setChessPoolAssist",
            args,
        })
        .await
}

pub(crate) async fn choose_talent(
    ctx: PostContext<'_>,
    request: request::AutoChessChooseTalentRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "effectId": request.effect_id});
    player
        .execute(AutoChessVerify1 {
            action: "chooseTalent",
            args,
        })
        .await
}

pub(crate) async fn buy(
    ctx: PostContext<'_>,
    request: request::AutoChessBuyRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "storeSlotType": request.store_slot_type,
            "slotId": request.slot_id, "gameInfo": request.game_info});
    player
        .execute(AutoChessVerify1 {
            action: "buy",
            args,
        })
        .await
}

pub(crate) async fn sale(
    ctx: PostContext<'_>,
    request: request::AutoChessSaleRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "instId": request.inst_id});
    player
        .execute(AutoChessVerify1 {
            action: "sale",
            args,
        })
        .await
}

pub(crate) async fn freeze_store(
    ctx: PostContext<'_>,
    request: request::AutoChessFreezeStoreRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "opt": request.opt});
    player
        .execute(AutoChessVerify1 {
            action: "freezeStore",
            args,
        })
        .await
}

pub(crate) async fn refresh_store(
    ctx: PostContext<'_>,
    request: request::AutoChessRefreshStoreRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id});
    player
        .execute(AutoChessVerify1 {
            action: "refreshStore",
            args,
        })
        .await
}

pub(crate) async fn update_store(
    ctx: PostContext<'_>,
    request: request::AutoChessUpdateStoreRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id});
    player
        .execute(AutoChessVerify1 {
            action: "updateStore",
            args,
        })
        .await
}

pub(crate) async fn wear_equipment(
    ctx: PostContext<'_>,
    request: request::AutoChessWearEquipmentRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "charInst": request.char_inst, "equipInst": request.equip_inst,
            "unloadInst": request.unload_inst, "changeEquip": request.change_equip});
    player
        .execute(AutoChessVerify1 {
            action: "wearEquipment",
            args,
        })
        .await
}

pub(crate) async fn use_spell(
    ctx: PostContext<'_>,
    request: request::AutoChessUseSpellRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "instId": request.inst_id,
            "charChessInsts": request.char_chess_insts, "gameInfo": request.game_info});
    player
        .execute(AutoChessVerify1 {
            action: "useSpell",
            args,
        })
        .await
}

pub(crate) async fn round_battle_start(
    ctx: PostContext<'_>,
    request: request::AutoChessRoundBattleStartRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "dispatchCharChess": request.dispatch_char_chess,
            "gameInfo": request.game_info});
    player
        .execute(AutoChessVerify1 {
            action: "roundBattleStart",
            args,
        })
        .await
}

pub(crate) async fn round_battle_finish(
    ctx: PostContext<'_>,
    request: request::AutoChessRoundBattleFinishRequest,
) -> PlayerResponse {
    let player = ctx.player();
    let args = json!({"actId": request.act_id, "data": request.data});
    player
        .execute(AutoChessVerify1 {
            action: "roundBattleFinish",
            args,
        })
        .await
}

async fn send(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: &'static str,
    args: Value,
) -> Option<ShardResult> {
    send_to_shard(state, uid, now, AutoChessVerify1 {
        action,
        args,
    })
    .await
}

async fn assist_candidate(
    state: &ServerState,
    uid: &str,
    now: i64,
    args: &Value,
) -> Result<Value, HttpResponse> {
    match send(state, uid, now, "assistCandidate", args.clone()).await {
        Some(Ok(reply)) => dtnext_json::from_slice(&reply.bytes).map_err(|_| service_unavailable()),
        other => Err(shard_reply(other, 200)),
    }
}

async fn assist_list(
    state: &ServerState,
    uid: &str,
    now: i64,
    query: &Value,
) -> Result<Vec<Value>, HttpResponse> {
    let friends = state.social().read(|social| social.friends(uid));
    let mut entries = Vec::new();
    for friend in friends {
        if friend.uid == uid || !state.autochess_uid_is_valid(&friend.uid) {
            continue;
        }
        let mut candidate = assist_candidate(state, &friend.uid, now, query).await?;
        if candidate.is_null() {
            continue;
        }
        let Some(rank) = candidate["rank"].as_i64() else {
            return Err(service_unavailable());
        };
        let Some(entry) = candidate.get_mut("entry").filter(|entry| entry.is_object()) else {
            return Err(service_unavailable());
        };
        entry["aliasName"] = json!(friend.alias);
        entry["isFriend"] = json!(true);
        entry["canRequestFriend"] = json!(false);
        entries.push((rank, friend.uid, entry.take()));
    }
    entries.sort_unstable_by(|left, right| right.0.cmp(&left.0).then(left.1.cmp(&right.1)));
    Ok(entries
        .into_iter()
        .take(10)
        .map(|(_, _, entry)| entry)
        .collect())
}
