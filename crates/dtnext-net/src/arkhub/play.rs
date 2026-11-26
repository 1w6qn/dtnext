use std::io;
use std::time::{Duration, Instant};

use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};

use super::duel_round::{Lineup, RoundResult, BATTLE, LOADING, PREPARE, SETTLE};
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
    walk_distance: f32,
    next_encounter: Option<Instant>,
    offered_creature: Option<u64>,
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

pub(super) fn encounter_packet(info: &Value) -> Packet {
    let mut body = ProtoBuilder::new();
    body.bytes(1, capture_battle_info(info).as_slice());
    packet(ENCOUNTER_CREATURE_NOTIFY, body)
}

pub(super) async fn walk_for_encounter(
    session: &mut Session,
    context: &Context,
    previous: [f32; 3],
) -> Option<Packet> {
    if !session.entered
        || !matches!(session.map_id, -820_616_879 | -820_813_487 | -820_747_951)
        || session.state_mask & 3 == 0
        || session.play.capture_id.is_some()
        || session.play.battle_id().is_some()
        || session.scene.guide_flags.get("capture_catch_guide_02") != Some(&2)
        || session
            .play
            .next_encounter
            .is_some_and(|next| next > Instant::now())
    {
        return None;
    }
    let position = session.scene.position;
    session.play.walk_distance += (position[0] - previous[0])
        .hypot(position[2] - previous[2])
        .min(2.0);
    if session.play.walk_distance < 6.0 {
        return None;
    }
    session.play.walk_distance = 0.0;
    // 当前内容包只有栖息地 ID。野外移动按本地距离和节流参数触发。
    session.play.next_encounter = Some(Instant::now() + Duration::from_secs(5));
    if OsRng.next_u32() % 4 != 0 {
        return None;
    }
    let result = command(
        context,
        &session.uid,
        "prepareCapture",
        json!({"mapId": session.map_id}),
    )
    .await?;
    let info = &result["battleInfo"];
    let id = info["creatures"][0]["uniqueId"].as_u64()?;
    if session.play.offered_creature.replace(id) == Some(id) {
        return None;
    }
    Some(encounter_packet(info))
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
    items: impl IntoIterator<Item = (u64, u64)>,
) -> Packet {
    let mut body = ProtoBuilder::new();
    if let Some(mask) = mask {
        body.varint(1, mask);
    }
    let mut changes = ProtoBuilder::new();
    if let Some(coin) = coin {
        changes.varint(1, coin);
    }
    for (id, count) in items {
        if count == 0 {
            changes.varint(3, id);
        } else {
            let mut item = ProtoBuilder::new();
            item.varint(1, id).varint(2, count);
            changes.bytes(2, item.as_slice());
        }
    }
    if !changes.as_slice().is_empty() {
        body.bytes(2, changes.as_slice());
    }
    packet(SYNC_ALTER_DATA_NOTIFY, body)
}

pub(super) fn settlement_items(result: &Value) -> impl Iterator<Item = (u64, u64)> + '_ {
    rows(result, "itemChanges")
        .filter_map(|item| Some((item["itemId"].as_u64()?, item["count"].as_u64()?)))
}

fn lure_alter(result: &Value) -> Option<Packet> {
    let mut buffs = ProtoBuilder::new();
    if let Some(old) = result["removedLureId"].as_u64() {
        buffs.packed_varints(2, std::iter::once(old));
    }
    if result["activeLure"].is_object() {
        buffs.bytes(1, super::scene::lure_buff(&result["activeLure"]).as_slice());
    }
    if buffs.as_slice().is_empty() {
        return None;
    }
    let mut body = ProtoBuilder::new();
    body.bytes(3, buffs.as_slice());
    Some(packet(SYNC_ALTER_DATA_NOTIFY, body))
}

async fn capture(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(&frame.body)?;
    match frame.sub_id {
        GET_CAPTURE_INFO_REQ => {
            let target = request.num(1).unwrap_or_default();
            let args = capture_target(context, session, target);
            let result = command(context, &session.uid, "getCaptureInfo", args).await;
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
            let mut args = capture_target(context, session, target);
            args["troopIndex"] = json!(param.num(2).unwrap_or_default() as i32);
            args["troopInfo"] = json!(param.string(3).unwrap_or_default());
            let result = command(context, &session.uid, "startCapture", args).await;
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
                None if complete == 1 => {
                    command(
                        context,
                        &session.uid,
                        "endCapture",
                        json!({"battleId": "", "completeState": 1, "captured": slots}),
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
                session.play.offered_creature = None;
                session.state_mask &= !CAPTURE_BATTLE;
                notify.push(player_alter(
                    Some(session.state_mask),
                    result["coin"].as_u64(),
                    settlement_items(result),
                ));
                notify.extend(lure_alter(result));
                if let Some(status) = result["captureGuide"].as_u64() {
                    notify.push(super::scene::guide_change(
                        session,
                        "capture_catch_guide_02",
                        status,
                    ));
                }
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

fn capture_target(context: &Context, session: &Session, target: u64) -> Value {
    let mut args = json!({"mapId": session.map_id, "creatureInstId": target});
    if let Some(spawn) = super::pheromone::target(context, session, target) {
        args["pheromone"] = spawn;
    }
    args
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
            json!({
                "itemId": request.num(1).unwrap_or_default(),
                "count": request.num(2).unwrap_or(1), "mapId": session.map_id,
                "spawnId": super::pheromone::new_id(),
                "expiresAt": context.clock.server_time_seconds().saturating_add(super::pheromone::LIFETIME.as_secs() as i64),
            }),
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
            notifications.extend(lure_alter(info));
            super::pheromone::publish(context, session, &info["pheromone"]);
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

async fn creatures(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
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
    if let Some(template) = result["followingCreatureTemplateId"].as_u64() {
        session.scene.following_template = template;
    }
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
    deadline: Instant,
    end_time: u64,
    started: bool,
    lineup: Lineup,
    results: Vec<RoundResult>,
}

impl Duel {
    fn matches(&self, duel_id: Option<&str>, battle_id: Option<u64>) -> bool {
        duel_id == Some(self.id.as_str()) && battle_id == Some(self.battle_id)
    }

    fn set_stage(&mut self, context: &Context, stage: u64, duration: u64) {
        self.stage = stage;
        self.deadline = Instant::now() + Duration::from_millis(duration);
        self.end_time = now_millis(context).saturating_add(duration);
    }

    fn stage_body(&self) -> ProtoBuilder {
        let mut body = ProtoBuilder::new();
        body.varint(1, self.stage)
            .varint(2, self.round)
            .varint(3, self.end_time)
            .varint(4, self.seed);
        body
    }

    fn stage_packet(&self, uid: &str) -> Packet {
        let mut body = self.stage_body();
        if self.stage == BATTLE {
            body.bytes(5, self.lineup.battle_entry(uid).as_slice());
        }
        packet(DUEL_STAGE_CHANGE_NOTIFY, body)
    }
}

pub(super) async fn poll_duel(session: &mut Session, context: &Context) -> Vec<Packet> {
    let Some(duel) = session.play.duel.as_mut() else {
        return super::multiplayer::poll(session, context).await;
    };
    if Instant::now() < duel.deadline {
        return Vec::new();
    }
    if duel.stage == PREPARE {
        duel.set_stage(context, BATTLE, duel.battle_ms);
        return vec![duel.stage_packet(&session.uid)];
    }
    if !cancel_duel(context, &session.uid, duel.battle_id).await {
        return Vec::new();
    }
    duel.set_stage(context, SETTLE, 0);
    let mut body = duel.stage_body();
    body.bytes(6, code_body(2).as_slice());
    session.play.duel = None;
    session.state_mask &= !DUEL_BATTLE;
    vec![
        packet(DUEL_STAGE_CHANGE_NOTIFY, body),
        player_alter(Some(session.state_mask), None, None),
    ]
}

pub(super) async fn resume_duel(session: &mut Session, context: &Context) -> Vec<Packet> {
    if let Some(duel) = &session.play.duel {
        return vec![duel.stage_packet(&session.uid)];
    }
    session.play.multiplayer_revision = None;
    super::multiplayer::poll(session, context).await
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
                .filter(|d| d.stage == LOADING && d.matches(request.string(1), request.num(2)))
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
                    duel.set_stage(context, PREPARE, duel.prepare_ms);
                    Ok(vec![duel.stage_packet(&session.uid)])
                }
                ROUND_PREPARE_REQ
                    if request.num(1) == Some(duel.battle_id) && duel.stage == PREPARE =>
                {
                    if !duel.lineup.prepare(&request)? {
                        return Ok(vec![error_packet(DUEL_UNAVAILABLE)]);
                    }
                    if request.num(2) != Some(1) {
                        return Ok(Vec::new());
                    }
                    duel.set_stage(context, BATTLE, duel.battle_ms);
                    Ok(vec![duel.stage_packet(&session.uid)])
                }
                DUEL_ROUND_RESULT_REPORT_REQ if request.num(1) == Some(duel.battle_id) => {
                    let round = request.num(2).unwrap_or_default();
                    let winner = request.string(3).filter(|winner| !winner.is_empty());
                    let final_report = winner.is_none() && request.bytes(4).is_some();
                    if duel.stage != BATTLE || (round != 0 && round != duel.round) {
                        return Ok(vec![error_packet(DUEL_FINISHED)]);
                    }
                    if (winner.is_none() && !final_report)
                        || winner.is_some_and(|winner| winner.len() > 64)
                    {
                        return Ok(vec![error_packet(DUEL_FINISHED)]);
                    }
                    let round_result = RoundResult::new(
                        winner.map(str::to_owned),
                        std::iter::once((session.uid.as_str(), &duel.lineup)),
                    );
                    let wins = duel.wins + u64::from(winner == Some(session.uid.as_str()));
                    let win = wins > duel.max_rounds / 2;
                    let can_win =
                        wins + duel.max_rounds.saturating_sub(duel.round) > duel.max_rounds / 2;
                    if !final_report && !win && can_win && duel.round < duel.max_rounds {
                        duel.wins = wins;
                        duel.round += 1;
                        duel.results.push(round_result);
                        duel.lineup.next_round();
                        duel.set_stage(context, PREPARE, duel.prepare_ms);
                        return Ok(vec![duel.stage_packet(&session.uid)]);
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
                    duel.results.push(round_result);
                    duel.set_stage(context, SETTLE, 0);
                    let mut settlement = ProtoBuilder::new();
                    settlement.varint(1, u64::from(win));
                    if win {
                        settlement.string(2, &session.uid);
                    } else if let Some(winner) =
                        duel.results.last().and_then(|row| row.winner.as_ref())
                    {
                        settlement.string(2, winner);
                    }
                    reward_items(&mut settlement, 3, result);
                    for round in &duel.results {
                        settlement.bytes(4, round.packet_body().as_slice());
                    }
                    let mut body = duel.stage_body();
                    body.bytes(6, settlement.as_slice());
                    session.play.duel = None;
                    session.state_mask &= !DUEL_BATTLE;
                    let mut output = vec![
                        packet(DUEL_STAGE_CHANGE_NOTIFY, body),
                        player_alter(
                            Some(session.state_mask),
                            result["coin"].as_u64(),
                            settlement_items(result),
                        ),
                    ];
                    if let Some(flag) = result["unlockedGuide"].as_str() {
                        output.push(super::scene::guide_change(session, flag, 1));
                    }
                    if let Some(id) = result["npcPixelArt"].as_str() {
                        output.push(super::pixel::npc_reward(session, context, id).await);
                    }
                    Ok(output)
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

pub(super) async fn table_duel(
    session: &mut Session,
    context: &Context,
    target: u64,
    squad: i32,
    sequence: &[u8],
) -> Vec<Packet> {
    let mut reply = vec![response(
        INTERACT_WITH_UNIT_RESP,
        sequence,
        code_body(DUEL_UNAVAILABLE),
    )];
    if session.play.battle_id().is_some()
        || session.play.capture_id.is_some()
        || session.play.multiplayer_mode.is_some()
    {
        return reply;
    }
    let Some(info) = command(
        context,
        &session.uid,
        "joinDuel",
        json!({"tableId": target, "squadIdx": squad, "mapId": session.map_id}),
    )
    .await
    .filter(|info| info["code"] == OK && info["multiplayer"] == true) else {
        return reply;
    };
    if let Some(update) = super::multiplayer::join(session, context, info, target) {
        reply = vec![
            response(INTERACT_WITH_UNIT_RESP, sequence, code_body(0)),
            update,
        ];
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
            "mapId": session.map_id,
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
        return Ok(
            match super::multiplayer::join(
                session,
                context,
                info.clone(),
                param.num(2).unwrap_or_default(),
            ) {
                Some(update) => {
                    let mut body = code_body(OK);
                    body.varint(2, mode);
                    vec![response(JOIN_DUEL_RESP, sequence, body), update]
                }
                None => reject(),
            },
        );
    }
    let (Some(id), Some(_), Some(battle_id)) = (
        info["duelId"].as_str(),
        info["stageId"].as_str(),
        info["battleId"].as_u64(),
    ) else {
        return Ok(reject());
    };
    let mode = info["modeType"].as_u64().unwrap_or(mode);
    let mut duel = Duel {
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
        deadline: Instant::now(),
        end_time: 0,
        started: false,
        lineup: Lineup::new(
            rows(&info["players"][0], "creatures").filter_map(|row| row["uniqueId"].as_u64()),
            number(info, "characterLimit") as usize,
        ),
        results: Vec::new(),
    };
    duel.set_stage(context, LOADING, duel.loading_ms);
    let joined = joined_packet(info, &duel.id, duel.battle_id, duel.mode, duel.stage_body());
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
        if let Some(number) = player["nickNumber"].as_str() {
            entry.string(3, number);
        } else if let Some(number) = player["nickNumber"].as_u64() {
            entry.string(3, &number.to_string());
        }
        let outlook = &player["outlook"];
        let secretary = outlook["secretary"].as_str().unwrap_or_default();
        let skin = outlook["secretarySkinId"].as_str().unwrap_or_default();
        let special = u64::from(outlook["secretarySkinSp"] == true);
        let mut avatar = ProtoBuilder::new();
        avatar
            .string(1, player["avatar"]["type"].as_str().unwrap_or("DEFAULT"))
            .string(2, player["avatar"]["id"].as_str().unwrap_or_default())
            .string(3, secretary)
            .string(4, skin)
            .varint(5, special);
        entry
            .bytes(4, avatar.as_slice())
            .varint(8, number(player, "level"));
        for creature in rows(player, "creatures") {
            entry.bytes(9, creature_brief(creature).as_slice());
        }
        let mut appearance = ProtoBuilder::new();
        appearance
            .string(1, secretary)
            .string(2, skin)
            .varint(3, special);
        entry.bytes(10, appearance.as_slice());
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
