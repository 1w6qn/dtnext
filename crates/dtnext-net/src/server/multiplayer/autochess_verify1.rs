use std::convert::Infallible;

use bytes::Bytes;
use dtnext_contract::{Handler, request};
use dtnext_clock::Clock;
use dtnext_shard::{ShardRequest, ShardResult};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::server::{bad_request, send_to_shard, service_unavailable, shard_reply};
use crate::state::ServerState;

type HttpResponse = Response<Full<Bytes>>;

pub(in crate::server) async fn dispatch(
    handler: Handler,
    state: &ServerState,
    uid: &str,
    body: &[u8],
    clock: Clock,
) -> Result<HttpResponse, Infallible> {
    macro_rules! parse {
        ($name:ident) => {{
            let Ok(request) = request::$name::parse(body) else {
                return Ok(bad_request());
            };
            request
        }};
    }
    let now = clock.server_time_seconds();
    let (action, args) = match handler {
        Handler::AutoChessVerify1BattleStart => {
            let request = parse!(Act1VAutoChessBattleStartRequest);
            ("battleStart", json!({"actId": request.act_id}))
        }
        Handler::AutoChessVerify1BattleFinish => {
            let request = parse!(Act1VAutoChessBattleFinishRequest);
            (
                "battleFinish",
                json!({"actId": request.act_id, "data": request.data, "battleData": request.battle_data}),
            )
        }
        Handler::AutoChessVerify1RemoveChessPoolChar => {
            let request = parse!(Act1VAutoChessRemoveChessPoolCharRequest);
            (
                "removeChessPoolChar",
                json!({"actId": request.act_id, "chessId": request.chess_id}),
            )
        }
        Handler::AutoChessVerify1SetChessPoolDeploy => {
            let request = parse!(Act1VAutoChessSetChessPoolDeployRequest);
            (
                "setChessPoolDeploy",
                json!({"actId": request.act_id, "chessPool": request.chess_pool}),
            )
        }
        Handler::AutoChessVerify1SetChessPoolDiyChar => {
            let request = parse!(Act1VAutoChessSetChessPoolDiyCharRequest);
            (
                "setChessPoolDiyChar",
                json!({"actId": request.act_id, "diyChessPool": request.diy_chess_pool}),
            )
        }
        Handler::AutoChessVerify1ChooseBand => {
            let request = parse!(Act1VAutoChessChooseBandRequest);
            (
                "chooseBand",
                json!({"actId": request.act_id, "bandId": request.band_id}),
            )
        }
        Handler::AutoChessVerify1SettleGame => {
            let request = parse!(Act1VAutoChessSettleGameRequest);
            (
                "settleGame",
                json!({"actId": request.act_id, "quiteBattle": request.quite_battle}),
            )
        }
        Handler::AutoChessVerify1StartGame => {
            let request = parse!(Act1VAutoChessStartGameRequest);
            (
                "startGame",
                json!({"actId": request.act_id, "modeId": request.mode_id}),
            )
        }
        Handler::AutoChessVerify1SyncChessPool => {
            let request = parse!(Act1VAutoChessSyncChessPoolRequest);
            ("syncChessPool", json!({"actId": request.act_id}))
        }
        Handler::AutoChessVerify1GetFriendCharAssistList => {
            let request = parse!(Act1VAutoChessGetFriendAssistListRequest);
            if request.char_id.is_empty() {
                return Ok(bad_request());
            }
            let mut args = json!({"actId": request.act_id, "charId": request.char_id});
            match assist_list(state, uid, now, &args).await {
                Ok(entries) => args["assistList"] = json!(entries),
                Err(response) => return Ok(response),
            }
            ("getFriendCharAssistList", args)
        }
        Handler::AutoChessVerify1SetChessPoolAssist => {
            let request = parse!(Act1VAutoChessSetFriendAssistRequest);
            let lender = &request.assist_uid;
            if lender == uid
                || !state.autochess_uid_is_valid(lender)
                || request.assist_chess_id.is_empty()
            {
                return Ok(bad_request());
            }
            let Some(friend) = state.social().read(|social| {
                social
                    .friends(uid)
                    .into_iter()
                    .find(|friend| &friend.uid == lender)
            }) else {
                return Ok(bad_request());
            };
            let lookup = json!({"actId": request.act_id, "assistChessId": request.assist_chess_id});
            let mut candidate = match assist_candidate(state, lender, now, &lookup).await {
                Ok(candidate) if candidate["slot"]["assistInfo"].is_object() => candidate,
                Ok(_) => return Ok(bad_request()),
                Err(response) => return Ok(response),
            };
            let mut slot = candidate["slot"].take();
            slot["assistInfo"]["alias"] = json!(friend.alias);
            (
                "setChessPoolAssist",
                json!({"actId": request.act_id, "assistChessId": request.assist_chess_id,
                    "assistUid": lender, "assistSlot": slot}),
            )
        }
        Handler::AutoChessVerify1ChooseTalent => {
            let request = parse!(AutoChessChooseTalentRequest);
            (
                "chooseTalent",
                json!({"actId": request.act_id, "effectId": request.effect_id}),
            )
        }
        Handler::AutoChessVerify1Buy => {
            let request = parse!(AutoChessBuyRequest);
            (
                "buy",
                json!({"actId": request.act_id, "storeSlotType": request.store_slot_type,
                    "slotId": request.slot_id, "gameInfo": request.game_info}),
            )
        }
        Handler::AutoChessVerify1Sale => {
            let request = parse!(AutoChessSaleRequest);
            (
                "sale",
                json!({"actId": request.act_id, "instId": request.inst_id}),
            )
        }
        Handler::AutoChessVerify1FreezeStore => {
            let request = parse!(AutoChessFreezeStoreRequest);
            (
                "freezeStore",
                json!({"actId": request.act_id, "opt": request.opt}),
            )
        }
        Handler::AutoChessVerify1RefreshStore => {
            let request = parse!(AutoChessRefreshStoreRequest);
            ("refreshStore", json!({"actId": request.act_id}))
        }
        Handler::AutoChessVerify1UpdateStore => {
            let request = parse!(AutoChessUpdateStoreRequest);
            ("updateStore", json!({"actId": request.act_id}))
        }
        Handler::AutoChessVerify1WearEquipment => {
            let request = parse!(AutoChessWearEquipmentRequest);
            (
                "wearEquipment",
                json!({"actId": request.act_id, "charInst": request.char_inst, "equipInst": request.equip_inst,
                    "unloadInst": request.unload_inst, "changeEquip": request.change_equip}),
            )
        }
        Handler::AutoChessVerify1UseSpell => {
            let request = parse!(AutoChessUseSpellRequest);
            (
                "useSpell",
                json!({"actId": request.act_id, "instId": request.inst_id,
                    "charChessInsts": request.char_chess_insts, "gameInfo": request.game_info}),
            )
        }
        Handler::AutoChessVerify1RoundBattleStart => {
            let request = parse!(AutoChessRoundBattleStartRequest);
            (
                "roundBattleStart",
                json!({"actId": request.act_id, "dispatchCharChess": request.dispatch_char_chess,
                    "gameInfo": request.game_info}),
            )
        }
        Handler::AutoChessVerify1RoundBattleFinish => {
            let request = parse!(AutoChessRoundBattleFinishRequest);
            (
                "roundBattleFinish",
                json!({"actId": request.act_id, "data": request.data}),
            )
        }
        _ => return Ok(bad_request()),
    };
    Ok(shard_reply(send(state, uid, now, action, args).await, 200))
}

async fn send(
    state: &ServerState,
    uid: &str,
    now: i64,
    action: &'static str,
    args: Value,
) -> Option<ShardResult> {
    send_to_shard(state, uid, |reply| ShardRequest::AutoChessVerify1 {
        uid: uid.to_owned(),
        now,
        action,
        args,
        reply,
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
