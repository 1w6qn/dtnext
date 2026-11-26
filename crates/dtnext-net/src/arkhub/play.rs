use std::io;

use serde_json::{json, Value};

use super::messages::*;
use super::wire::{Frame, ProtoBuilder};
use super::{command, error_packet, fields, packet, with_sequence, Context, Packet, Session};

const OK: u64 = 100;
const CREATURE_GONE: u64 = 201;
const DUEL_UNAVAILABLE: u64 = 204;
const DUEL_FINISHED: u64 = 205;
const TARGET_BUSY: u64 = 534;
const COIN_NOT_ENOUGH: u64 = 601;
const ITEM_INVALID: u64 = 602;
const ITEM_UNUSABLE: u64 = 603;
const ITEM_BAG_FULL: u64 = 604;
const SHOP_STOCK_NOT_ENOUGH: u64 = 605;
const SHOP_ITEM_MISSING: u64 = 606;
const SHOP_EXPIRED: u64 = 607;
const CAPTURE_AREA_REQUIRED: u64 = 609;
const CAPTURE_BATTLE: u64 = 0x400;
const DUEL_BATTLE: u64 = 0x800;

#[derive(Clone, Default)]
pub(super) struct PlayState {
    capture_id: Option<String>,
    duel: Option<Duel>,
    pub(super) multiplayer_mode: Option<u64>,
    pub(super) multiplayer_id: Option<u64>,
    pub(super) multiplayer_revision: Option<(u64, u64)>,
}

pub(super) async fn dispatch(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Option<Vec<Packet>>> {
    if frame.main_id != GAMEPLAY_MAIN_ID {
        return Ok(None);
    }
    let packets = match frame.sub_id {
        GET_CAPTURE_INFO_REQ | START_CAPTURE_REQ | END_CAPTURE_REQ => {
            capture(session, context, frame).await?
        }
        GET_SHOP_INFO_REQ | BUY_ITEM_REQ | USE_ITEM_REQ => shop(session, context, frame).await?,
        DELETE_CREATURE_REQ
        | SET_CREATURE_LIKE_REQ
        | SET_FOLLOWING_CREATURE_REQ
        | SET_CREATURE_SQUAD_REQ => creatures(session, context, frame).await?,
        JOIN_DUEL_REQ
        | START_DUEL_REQ
        | CANCEL_DUEL_REQ
        | LOADING_FINISH_REQ
        | ROUND_PREPARE_REQ
        | DUEL_ROUND_RESULT_REPORT_REQ
        | LEAVE_DUEL_REQ
        | UPLOAD_BATTLE_DATA_REQ => duel(session, context, frame).await?,
        GET_ALL_CREATURE_EXCHANGE_INFO_REQ
        | PRESET_CREATURE_EXCHANGE_REQ
        | CREATE_CREATURE_EXCHANGE_REQ
        | ANSWER_CREATURE_EXCHANGE_REQ => {
            super::exchange::dispatch(session, context, frame).await?
        }
        _ => return Ok(None),
    };
    Ok(Some(packets))
}

pub(super) fn response(sub_id: u64, sequence: &[u8], body: ProtoBuilder) -> Packet {
    let mut reply = packet(sub_id, body);
    reply.body.splice(..0, sequence.iter().copied());
    reply
}

pub(super) fn code_body(code: u64) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, code);
    body
}

pub(super) fn result_code(result: Option<&Value>, fallback: u64) -> u64 {
    result
        .and_then(|value| value["code"].as_u64())
        .unwrap_or(fallback)
}

pub(super) fn number(row: &Value, key: &str) -> u64 {
    row[key].as_u64().unwrap_or_default()
}

fn rows<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value[key].as_array().into_iter().flatten()
}

pub(super) fn now_millis(context: &Context) -> u64 {
    context
        .clock
        .server_time_seconds()
        .max(0)
        .saturating_mul(1000) as u64
}

pub(super) fn creature_brief(row: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, number(row, "uniqueId"))
        .varint(2, number(row, "templateId"))
        .varint(3, number(row, "persona"));
    body
}

fn creature_data(row: &Value) -> ProtoBuilder {
    let mut body = creature_brief(row);
    body.varint(4, u64::from(row["liked"] == true));
    if let Some(gain_time) = row["gainTime"].as_u64() {
        body.varint(5, gain_time);
    }
    if let Some(source) = row["source"].as_str().or_else(|| row["sourceUid"].as_str()) {
        body.string(6, source);
    }
    body
}

fn capture_battle_info(info: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    for creature in rows(info, "creatures") {
        body.bytes(1, creature_brief(creature).as_slice());
    }
    body.string(2, info["stageId"].as_str().unwrap_or_default())
        .varint(3, number(info, "captureType"));
    body
}

fn encounter_packet(info: &Value) -> Packet {
    let mut body = ProtoBuilder::new();
    body.bytes(1, capture_battle_info(info).as_slice());
    packet(ENCOUNTER_CREATURE_NOTIFY, body)
}

pub(super) fn reward_items(body: &mut ProtoBuilder, field: u32, info: &Value) {
    for reward in rows(info, "rewards") {
        let mut item = ProtoBuilder::new();
        item.varint(1, number(reward, "id"))
            .varint(2, number(reward, "count"));
        body.bytes(field, item.as_slice());
    }
}

pub(super) fn player_alter(
    mask: Option<u64>,
    coin: Option<u64>,
    item: Option<(u64, u64)>,
) -> Packet {
    let mut body = ProtoBuilder::new();
    if let Some(mask) = mask {
        body.varint(1, mask);
    }
    if coin.is_some() || item.is_some() {
        let mut changes = ProtoBuilder::new();
        if let Some(coin) = coin {
            changes.varint(1, coin);
        }
        match item {
            Some((id, 0)) => {
                changes.varint(3, id);
            }
            Some((id, count)) => {
                let mut item = ProtoBuilder::new();
                item.varint(1, id).varint(2, count);
                changes.bytes(2, item.as_slice());
            }
            None => {}
        }
        body.bytes(2, changes.as_slice());
    }
    packet(SYNC_ALTER_DATA_NOTIFY, body)
}

async fn capture(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(&frame.body)?;
    match frame.sub_id {
        GET_CAPTURE_INFO_REQ => {
            let result = command(
                context,
                &session.uid,
                "getCaptureInfo",
                json!({
                    "creatureInstId": request.num(1).unwrap_or_default(),
                }),
            )
            .await;
            let info = result
                .as_ref()
                .map(|value| &value["battleInfo"])
                .filter(|v| v.is_object());
            let mut body = code_body(result_code(result.as_ref(), CREATURE_GONE));
            if let Some(info) = info {
                body.bytes(2, capture_battle_info(info).as_slice());
            }
            Ok(vec![response(GET_CAPTURE_INFO_RESP, sequence, body)])
        }
        START_CAPTURE_REQ => {
            let param = fields(request.bytes(1).unwrap_or_default())?;
            let target = param.num(1).unwrap_or_default();
            let fallback = if matches!(session.map_id, -820616879 | -820813487 | -820747951) {
                CREATURE_GONE
            } else {
                CAPTURE_AREA_REQUIRED
            };
            if session.play.duel.is_some() || session.play.multiplayer_mode.is_some() {
                return Ok(vec![response(
                    START_CAPTURE_RESP,
                    sequence,
                    code_body(TARGET_BUSY),
                )]);
            }
            let result = command(
                context,
                &session.uid,
                "startCapture",
                json!({
                    "mapId": session.map_id,
                    "creatureInstId": target,
                    "troopIndex": param.num(2).unwrap_or_default() as i32,
                    "troopInfo": param.string(3).unwrap_or_default(),
                }),
            )
            .await;
            let code = result_code(result.as_ref(), fallback);
            if let Some(result) = result
                .as_ref()
                .filter(|r| code == OK && r["battleInfo"].is_object())
            {
                if let Some(id) = result["battleId"].as_str().filter(|id| !id.is_empty()) {
                    session.play.capture_id = Some(id.to_owned());
                    session.state_mask |= CAPTURE_BATTLE;
                    let mut body = code_body(OK);
                    body.string(2, id);
                    return Ok(vec![
                        response(START_CAPTURE_RESP, sequence, body),
                        encounter_packet(&result["battleInfo"]),
                        player_alter(Some(session.state_mask), None, None),
                    ]);
                }
            }
            Ok(vec![response(
                START_CAPTURE_RESP,
                sequence,
                code_body(if code == OK { fallback } else { code }),
            )])
        }
        END_CAPTURE_REQ => {
            let param = fields(request.bytes(2).unwrap_or_default())?;
            let complete = param.num(1).unwrap_or_default();
            let slots = param.numbers(2)?;
            let mut id = request
                .string(1)
                .filter(|id| !id.is_empty())
                .or(session.play.capture_id.as_deref())
                .map(str::to_owned);
            // 成功抓包省略 battle_id。重连后从分片恢复本轮 ID。
            if id.is_none() && (1..=3).contains(&complete) {
                id = command(context, &session.uid, "getCaptureInfo", json!({}))
                    .await
                    .and_then(|result| result["battleId"].as_str().map(str::to_owned));
            }
            let result = match id {
                Some(id) if (1..=3).contains(&complete) => {
                    command(
                        context,
                        &session.uid,
                        "endCapture",
                        json!({
                            "battleId": id, "completeState": complete, "captured": slots,
                        }),
                    )
                    .await
                }
                _ => None,
            };
            let mut settle = ProtoBuilder::new();
            let mut notify = Vec::new();
            if let Some(result) = result.as_ref().filter(|r| r["settleInfo"].is_object()) {
                let info = &result["settleInfo"];
                if info["isSuccess"] == true {
                    settle.varint(1, 1);
                }
                settle.varint(2, number(info, "endTime"));
                for creature in rows(info, "creatures") {
                    settle.bytes(3, creature_brief(creature).as_slice());
                }
                reward_items(&mut settle, 4, info);
                session.play.capture_id = None;
                session.state_mask &= !CAPTURE_BATTLE;
                notify.push(player_alter(
                    Some(session.state_mask),
                    result["coin"].as_u64(),
                    None,
                ));
                let mut changes = ProtoBuilder::new();
                if info["isSuccess"] == true {
                    let profile = command(context, &session.uid, "profileDex", json!({})).await;
                    for creature in rows(info, "creatures") {
                        let id = number(creature, "uniqueId");
                        let row = profile.as_ref().and_then(|profile| {
                            rows(profile, "creatures").find(|row| number(row, "uniqueId") == id)
                        });
                        changes.bytes(1, creature_data(row.unwrap_or(creature)).as_slice());
                        let mut collection = ProtoBuilder::new();
                        collection
                            .varint(1, number(creature, "templateId"))
                            .varint(2, number(creature, "persona"))
                            .varint(3, 1);
                        changes.bytes(3, collection.as_slice());
                    }
                }
                if !changes.as_slice().is_empty() {
                    notify.push(packet(CREATURE_ALTER_NOTIFY, changes));
                }
            } else {
                settle.varint(2, now_millis(context));
                let code = result_code(result.as_ref(), CREATURE_GONE);
                notify.push(error_packet(if code == OK { CREATURE_GONE } else { code }));
            }
            let mut body = ProtoBuilder::new();
            body.bytes(1, settle.as_slice());
            let mut packets = vec![response(END_CAPTURE_RESP, sequence, body)];
            packets.extend(notify);
            Ok(packets)
        }
        _ => unreachable!(),
    }
}

async fn shop(session: &Session, context: &Context, frame: &Frame) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(&frame.body)?;
    let (action, response_id, args, fallback) = match frame.sub_id {
        GET_SHOP_INFO_REQ => (
            "getShopInfo",
            GET_SHOP_INFO_RESP,
            json!({"shopId": request.string(1).unwrap_or_default()}),
            SHOP_EXPIRED,
        ),
        // BuyShopItemReq and the official 08 03 10 01 sample both encode index=3, count=1.
        BUY_ITEM_REQ => (
            "buyItem",
            BUY_ITEM_RESP,
            json!({"index": request.num(1).unwrap_or_default(), "count": request.num(2).unwrap_or(1)}),
            SHOP_ITEM_MISSING,
        ),
        USE_ITEM_REQ => (
            "useItem",
            USE_ITEM_RESP,
            json!({"itemId": request.num(1).unwrap_or_default(), "count": request.num(2).unwrap_or(1), "mapId": session.map_id}),
            if request.num(1).unwrap_or_default() == 0 {
                ITEM_INVALID
            } else {
                ITEM_UNUSABLE
            },
        ),
        _ => unreachable!(),
    };
    let result = command(context, &session.uid, action, args).await;
    let mut code = result_code(result.as_ref(), fallback);
    let valid = result.as_ref().is_some_and(|info| match frame.sub_id {
        GET_SHOP_INFO_REQ => info.get("shopInfo").unwrap_or(info)["items"].is_array(),
        BUY_ITEM_REQ => info["itemId"].as_u64().is_some() && info["count"].as_u64().is_some(),
        USE_ITEM_REQ => true,
        _ => unreachable!(),
    });
    if code == OK && !valid {
        code = fallback;
    }
    // ArkDex's rule codes for these failures differ from ActArkhubErrorCode on the wire.
    let code = match (frame.sub_id, code) {
        (BUY_ITEM_REQ, 602) => SHOP_ITEM_MISSING,
        (BUY_ITEM_REQ, 603) => COIN_NOT_ENOUGH,
        (BUY_ITEM_REQ, 604) => SHOP_STOCK_NOT_ENOUGH,
        (BUY_ITEM_REQ, 605) => ITEM_BAG_FULL,
        (USE_ITEM_REQ, 606) if request.num(1).unwrap_or_default() == 0 => ITEM_INVALID,
        (USE_ITEM_REQ, 606) => ITEM_UNUSABLE,
        _ => code,
    };
    let Some(info) = result.as_ref().filter(|_| code == OK) else {
        return Ok(vec![
            response(response_id, sequence, code_body(code)),
            error_packet(code),
        ]);
    };
    let mut body = code_body(OK);
    let mut notifications = Vec::new();
    match frame.sub_id {
        GET_SHOP_INFO_REQ => {
            let shop = info.get("shopInfo").unwrap_or(info);
            let mut stock = ProtoBuilder::new();
            stock.varint(1, number(shop, "nextRefreshTs"));
            for item in rows(shop, "items") {
                let mut entry = ProtoBuilder::new();
                entry
                    .varint(1, number(item, "index"))
                    .varint(2, number(item, "itemId"))
                    .varint(3, number(item, "price"))
                    .varint(4, number(item, "count"));
                stock.bytes(2, entry.as_slice());
            }
            if let Some(id) = info["shopId"].as_str().filter(|id| !id.is_empty()) {
                body.string(2, id);
            }
            body.bytes(3, stock.as_slice());
        }
        BUY_ITEM_REQ => {
            let item_id = number(info, "itemId");
            let count = number(info, "count");
            let coin = info["currentCoin"]
                .as_u64()
                .or_else(|| info["coin"].as_u64());
            body.varint(2, number(info, "index"))
                .varint(3, item_id)
                .varint(4, count)
                .varint(5, number(info, "price"))
                .varint(6, coin.unwrap_or_default());
            let owned = info["itemCount"].as_u64();
            notifications.push(player_alter(
                None,
                coin,
                owned.map(|count| (item_id, count)),
            ));
        }
        USE_ITEM_REQ => {
            let id = number(info, "itemId");
            if let Some(count) = info["itemCount"].as_u64() {
                notifications.push(player_alter(None, info["coin"].as_u64(), Some((id, count))));
            }
            if info["battleInfo"].is_object() {
                notifications.push(encounter_packet(&info["battleInfo"]));
            }
        }
        _ => unreachable!(),
    }
    let mut packets = vec![response(response_id, sequence, body)];
    packets.extend(notifications);
    Ok(packets)
}

fn write_squads(body: &mut ProtoBuilder, data: &Value) {
    for squad in rows(data, "squads") {
        let mut squad_body = ProtoBuilder::new();
        squad_body.varint(1, number(squad, "squadIdx"));
        for slot in rows(squad, "slot") {
            let mut slot_body = ProtoBuilder::new();
            slot_body
                .varint(1, number(slot, "slotIdx"))
                .varint(2, number(slot, "creatureUniqueId"));
            squad_body.bytes(2, slot_body.as_slice());
        }
        body.bytes(4, squad_body.as_slice());
    }
}

async fn creatures(session: &Session, context: &Context, frame: &Frame) -> io::Result<Vec<Packet>> {
    let request = fields(&frame.body)?;
    let unique_id = request.num(1).unwrap_or_default();
    let (action, args) = match frame.sub_id {
        DELETE_CREATURE_REQ => ("deleteCreature", json!({"uniqueIds": request.numbers(1)?})),
        SET_CREATURE_LIKE_REQ => (
            "setCreatureLike",
            json!({
                "uniqueId": unique_id, "liked": request.num(2).unwrap_or_default() != 0,
            }),
        ),
        SET_FOLLOWING_CREATURE_REQ => ("setFollowingCreature", json!({"uniqueId": unique_id})),
        SET_CREATURE_SQUAD_REQ => {
            let mut squads = Vec::new();
            for squad in request.messages(1) {
                let squad = fields(squad)?;
                let mut slots = Vec::new();
                for slot in squad.messages(2) {
                    let slot = fields(slot)?;
                    slots.push(json!({
                        "slotIdx": slot.num(1).unwrap_or_default() as i32,
                        "creatureUniqueId": slot.num(2).unwrap_or_default(),
                    }));
                }
                squads.push(
                    json!({"squadIdx": squad.num(1).unwrap_or_default() as i32, "slot": slots}),
                );
            }
            ("setCreatureSquad", json!({"squads": squads}))
        }
        _ => unreachable!(),
    };
    let result = command(context, &session.uid, action, args).await;
    let code = result_code(result.as_ref(), CREATURE_GONE);
    let Some(result) = result.as_ref().filter(|_| code == OK) else {
        return Ok(vec![error_packet(code)]);
    };
    let body = creature_change(result);
    Ok(if body.as_slice().is_empty() {
        Vec::new()
    } else {
        vec![packet(CREATURE_ALTER_NOTIFY, body)]
    })
}

pub(super) fn creature_change(result: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    for creature in rows(result, "alteredCreatures") {
        body.bytes(1, creature_data(creature).as_slice());
    }
    for id in rows(result, "deletedCreatureIds").filter_map(Value::as_u64) {
        body.varint(2, id);
    }
    write_squads(&mut body, result);
    if let Some(id) = result["followingCreatureUniqueId"].as_u64() {
        body.varint(5, id);
    }
    if let Some(trade) = result.get("trade") {
        body.varint(6, number(trade, "wanting"))
            .varint(7, number(trade, "giving"));
    }
    body
}

const LOADING: u64 = 1;
const PREPARE: u64 = 2;
const BATTLE: u64 = 3;
const SETTLE: u64 = 5;

impl PlayState {
    pub(super) fn battle_id(&self) -> Option<u64> {
        self.duel
            .as_ref()
            .map(|duel| duel.battle_id)
            .or(self.multiplayer_id)
    }
}

#[derive(Clone)]
struct Duel {
    id: String,
    battle_id: u64,
    mode: u64,
    round: u64,
    max_rounds: u64,
    wins: u64,
    loading_ms: u64,
    prepare_ms: u64,
    battle_ms: u64,
    seed: u64,
    stage: u64,
    started: bool,
}

impl Duel {
    fn matches(&self, duel_id: Option<&str>, battle_id: Option<u64>) -> bool {
        duel_id == Some(self.id.as_str()) && battle_id == Some(self.battle_id)
    }

    fn stage_body(&self, context: &Context, duration: u64) -> ProtoBuilder {
        let mut body = ProtoBuilder::new();
        body.varint(1, self.stage)
            .varint(2, self.round)
            .varint(3, now_millis(context).saturating_add(duration))
            .varint(4, self.seed);
        body
    }
}

async fn duel(session: &mut Session, context: &Context, frame: &Frame) -> io::Result<Vec<Packet>> {
    if frame.sub_id != JOIN_DUEL_REQ && session.play.multiplayer_mode.is_some() {
        return super::multiplayer::dispatch(session, context, frame).await;
    }
    match frame.sub_id {
        JOIN_DUEL_REQ => join_duel(session, context, frame).await,
        START_DUEL_REQ => {
            let (sequence, request) = with_sequence(&frame.body)?;
            let Some(duel) = session
                .play
                .duel
                .as_mut()
                .filter(|d| d.matches(request.string(1), request.num(2)))
            else {
                return Ok(vec![response(
                    START_DUEL_RESP,
                    sequence,
                    code_body(DUEL_FINISHED),
                )]);
            };
            duel.started = true;
            session.state_mask |= DUEL_BATTLE;
            Ok(vec![
                response(START_DUEL_RESP, sequence, code_body(OK)),
                player_alter(Some(session.state_mask), None, None),
            ])
        }
        _ => {
            let request = fields(&frame.body)?;
            let Some(duel) = session.play.duel.as_mut() else {
                return Ok(match frame.sub_id {
                    CANCEL_DUEL_REQ | LEAVE_DUEL_REQ | UPLOAD_BATTLE_DATA_REQ => Vec::new(),
                    _ => vec![error_packet(DUEL_FINISHED)],
                });
            };
            match frame.sub_id {
                CANCEL_DUEL_REQ if request.num(1) == Some(duel.mode) && !duel.started => {
                    if !cancel_duel(context, &session.uid, duel.battle_id).await {
                        return Ok(vec![error_packet(DUEL_FINISHED)]);
                    }
                    session.play.duel = None;
                    Ok(Vec::new())
                }
                LEAVE_DUEL_REQ if duel.matches(request.string(1), request.num(2)) => {
                    if !cancel_duel(context, &session.uid, duel.battle_id).await {
                        return Ok(vec![error_packet(DUEL_FINISHED)]);
                    }
                    session.play.duel = None;
                    session.state_mask &= !DUEL_BATTLE;
                    Ok(vec![player_alter(Some(session.state_mask), None, None)])
                }
                LOADING_FINISH_REQ
                    if duel.matches(request.string(1), request.num(2)) && duel.started =>
                {
                    if duel.stage != LOADING {
                        return Ok(Vec::new());
                    }
                    duel.stage = PREPARE;
                    Ok(vec![packet(
                        DUEL_STAGE_CHANGE_NOTIFY,
                        duel.stage_body(context, duel.prepare_ms),
                    )])
                }
                ROUND_PREPARE_REQ
                    if request.num(1) == Some(duel.battle_id) && duel.stage == PREPARE =>
                {
                    if request.num(2).unwrap_or_default() == 0 {
                        return Ok(Vec::new());
                    }
                    let mut battle_info = ProtoBuilder::new();
                    for slot in request.messages(3) {
                        fields(slot)?;
                        battle_info.bytes(1, slot);
                    }
                    let mut player = ProtoBuilder::new();
                    player
                        .string(1, &session.uid)
                        .bytes(2, battle_info.as_slice());
                    duel.stage = BATTLE;
                    let mut body = duel.stage_body(context, duel.battle_ms);
                    body.bytes(5, player.as_slice());
                    Ok(vec![packet(DUEL_STAGE_CHANGE_NOTIFY, body)])
                }
                DUEL_ROUND_RESULT_REPORT_REQ if request.num(1) == Some(duel.battle_id) => {
                    let round = request.num(2).unwrap_or_default();
                    let winner = request.string(3).filter(|winner| !winner.is_empty());
                    let final_report = winner.is_none() && request.bytes(4).is_some();
                    if duel.stage != BATTLE || (round != 0 && round != duel.round) {
                        return Ok(vec![error_packet(DUEL_FINISHED)]);
                    }
                    if winner.is_none() && !final_report {
                        return Ok(vec![error_packet(DUEL_FINISHED)]);
                    }
                    let wins = duel.wins + u64::from(winner == Some(session.uid.as_str()));
                    let win = wins > duel.max_rounds / 2;
                    let can_win =
                        wins + duel.max_rounds.saturating_sub(duel.round) > duel.max_rounds / 2;
                    if !final_report && !win && can_win && duel.round < duel.max_rounds {
                        duel.wins = wins;
                        duel.round += 1;
                        duel.stage = PREPARE;
                        return Ok(vec![packet(
                            DUEL_STAGE_CHANGE_NOTIFY,
                            duel.stage_body(context, duel.prepare_ms),
                        )]);
                    }
                    let result = command(
                        context,
                        &session.uid,
                        "settleDuel",
                        json!({
                            "battleId": duel.battle_id, "modeType": duel.mode, "win": win,
                        }),
                    )
                    .await;
                    let code = result_code(result.as_ref(), DUEL_FINISHED);
                    let Some(result) = result.as_ref().filter(|_| code == OK) else {
                        return Ok(vec![error_packet(if code == 305 {
                            DUEL_FINISHED
                        } else {
                            code
                        })]);
                    };
                    duel.stage = SETTLE;
                    let mut settlement = ProtoBuilder::new();
                    settlement.varint(1, u64::from(win));
                    if win {
                        settlement.string(2, &session.uid);
                    }
                    reward_items(&mut settlement, 3, result);
                    let mut body = duel.stage_body(context, 0);
                    body.bytes(6, settlement.as_slice());
                    session.play.duel = None;
                    session.state_mask &= !DUEL_BATTLE;
                    Ok(vec![
                        packet(DUEL_STAGE_CHANGE_NOTIFY, body),
                        player_alter(Some(session.state_mask), result["coin"].as_u64(), None),
                    ])
                }
                UPLOAD_BATTLE_DATA_REQ if request.num(1) == Some(duel.battle_id) => Ok(Vec::new()),
                _ => Ok(vec![error_packet(DUEL_FINISHED)]),
            }
        }
    }
}

async fn cancel_duel(context: &Context, uid: &str, battle_id: u64) -> bool {
    let result = command(context, uid, "cancelDuel", json!({"battleId": battle_id})).await;
    result_code(result.as_ref(), DUEL_FINISHED) == OK
}

pub(super) async fn table_duel(session: &mut Session, context: &Context, target: u64, squad: i32, sequence: &[u8]) -> Vec<Packet> {
    let mut reply = vec![response(INTERACT_WITH_UNIT_RESP, sequence, code_body(DUEL_UNAVAILABLE))];
    if session.play.battle_id().is_some() || session.play.capture_id.is_some() || session.play.multiplayer_mode.is_some() {
        return reply;
    }
    let Some(info) = command(context, &session.uid, "joinDuel", json!({"tableId": target, "squadIdx": squad})).await.filter(|info| info["code"] == OK && info["multiplayer"] == true) else {
        return reply;
    };
    if let Some(update) = super::multiplayer::join(session, context, info, target) {
        reply = vec![response(INTERACT_WITH_UNIT_RESP, sequence, code_body(0)), update];
    }
    reply
}

async fn join_duel(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(&frame.body)?;
    let param = fields(request.bytes(1).unwrap_or_default())?;
    let mode = param.num(1).unwrap_or_default();
    let mut body = code_body(DUEL_UNAVAILABLE);
    body.varint(2, mode);
    let reject = || vec![response(JOIN_DUEL_RESP, sequence, body)];
    if session.play.duel.is_some()
        || session.play.capture_id.is_some()
        || session.play.multiplayer_mode.is_some()
    {
        return Ok(reject());
    }
    let result = command(
        context,
        &session.uid,
        "joinDuel",
        json!({
            "modeType": mode,
            "targetId": param.num(2).unwrap_or_default(),
            "optionId": param.num(3).unwrap_or_default(),
            "squadIdx": param.num(4).unwrap_or_default() as i32,
        }),
    )
    .await;
    let code = result_code(result.as_ref(), DUEL_UNAVAILABLE);
    let Some(info) = result.as_ref().filter(|_| code == OK) else {
        let code = if code == 301 { DUEL_UNAVAILABLE } else { code };
        let mut body = code_body(code);
        body.varint(2, mode);
        return Ok(vec![response(JOIN_DUEL_RESP, sequence, body)]);
    };
    if info["multiplayer"] == true {
        return Ok(match super::multiplayer::join(session, context, info.clone(), param.num(2).unwrap_or_default()) {
            Some(update) => {
                let mut body = code_body(OK);
                body.varint(2, mode);
                vec![response(JOIN_DUEL_RESP, sequence, body), update]
            }
            None => reject(),
        });
    }
    let (Some(id), Some(_), Some(battle_id)) = (
        info["duelId"].as_str(),
        info["stageId"].as_str(),
        info["battleId"].as_u64(),
    ) else {
        return Ok(reject());
    };
    let mode = info["modeType"].as_u64().unwrap_or(mode);
    let duel = Duel {
        id: id.to_owned(),
        battle_id,
        mode,
        round: 1,
        max_rounds: info["maxRounds"].as_u64().unwrap_or(1),
        wins: 0,
        loading_ms: number(info, "loadingMs"),
        prepare_ms: number(info, "prepareMs"),
        battle_ms: number(info, "battleMs"),
        seed: number(info, "randSeed"),
        stage: LOADING,
        started: false,
    };
    let joined = joined_packet(
        info,
        &duel.id,
        duel.battle_id,
        duel.mode,
        duel.stage_body(context, duel.loading_ms),
    );
    session.play.duel = Some(duel);
    let mut body = code_body(OK);
    body.varint(2, mode);
    Ok(vec![response(JOIN_DUEL_RESP, sequence, body), joined])
}

pub(super) fn joined_packet(
    info: &Value,
    id: &str,
    battle_id: u64,
    mode: u64,
    mut configuration: ProtoBuilder,
) -> Packet {
    let duel_info = info.get("duelInfo").unwrap_or(info);
    for player in rows(duel_info, "players") {
        let mut entry = ProtoBuilder::new();
        entry.string(1, player["uid"].as_str().unwrap_or_default());
        if let Some(nickname) = player["nickname"].as_str() {
            entry.string(2, nickname);
        }
        for creature in rows(player, "creatures") {
            entry.bytes(9, creature_brief(creature).as_slice());
        }
        configuration.bytes(5, entry.as_slice());
    }
    for npc in rows(duel_info, "npcInfo") {
        let mut entry = ProtoBuilder::new();
        entry
            .varint(1, number(npc, "npcId"))
            .string(2, npc["strategyId"].as_str().unwrap_or_default());
        configuration.bytes(6, entry.as_slice());
    }
    let mut joined = ProtoBuilder::new();
    joined
        .string(1, id)
        .string(2, info["stageId"].as_str().unwrap_or_default())
        .varint(3, battle_id)
        .varint(4, mode)
        .bytes(5, configuration.as_slice());
    packet(ON_JOIN_DUEL_NOTIFY, joined)
}
