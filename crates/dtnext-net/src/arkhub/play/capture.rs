use super::super::{pheromone, scene};
use super::creatures::creature_data;
use super::*;
use rand::{rngs::OsRng, RngCore};
use std::time::Duration;

const TARGET_BUSY: u64 = 534;
const CAPTURE_AREA_REQUIRED: u64 = 609;
const CAPTURE_BATTLE: u64 = 0x400;

fn in_capture_area(map_id: i32) -> bool {
    matches!(map_id, -820_616_879 | -820_813_487 | -820_747_951)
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

pub(in super::super) fn encounter_packet(info: &Value) -> Packet {
    let mut body = ProtoBuilder::new();
    body.bytes(1, capture_battle_info(info).as_slice());
    packet(ENCOUNTER_CREATURE_NOTIFY, body)
}

pub(in super::super) async fn walk_for_encounter(
    session: &mut Session,
    context: &Context,
    previous: [f32; 3],
) -> Option<Packet> {
    if !session.entered
        || !in_capture_area(session.map_id)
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

fn capture_target(context: &Context, session: &Session, target: u64) -> Value {
    let mut args = json!({"mapId": session.map_id, "creatureInstId": target});
    if let Some(spawn) = pheromone::target(context, session, target) {
        args["pheromone"] = spawn;
    }
    args
}

pub(super) async fn dispatch(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(&frame.body)?;
    match frame.sub_id {
        GET_CAPTURE_INFO_REQ => Ok(vec![
            info(
                session,
                context,
                sequence,
                request.num(1).unwrap_or_default(),
            )
            .await,
        ]),
        START_CAPTURE_REQ => {
            let param = fields(request.bytes(1).unwrap_or_default())?;
            Ok(start(session, context, sequence, &param).await)
        }
        END_CAPTURE_REQ => finish(session, context, sequence, &request).await,
        _ => unreachable!(),
    }
}

async fn info(session: &Session, context: &Context, sequence: &[u8], target: u64) -> Packet {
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
    sequenced(GET_CAPTURE_INFO_RESP, sequence, body)
}

async fn start(
    session: &mut Session,
    context: &Context,
    sequence: &[u8],
    param: &Fields<'_>,
) -> Vec<Packet> {
    let target = param.num(1).unwrap_or_default();
    let fallback = if in_capture_area(session.map_id) {
        CREATURE_GONE
    } else {
        CAPTURE_AREA_REQUIRED
    };

    let reject = |code| vec![sequenced(START_CAPTURE_RESP, sequence, code_body(code))];
    if session.play.duel.is_some() || session.play.multiplayer_mode.is_some() {
        return reject(TARGET_BUSY);
    }
    let mut args = capture_target(context, session, target);
    args["troopIndex"] = json!(param.num(2).unwrap_or_default() as i32);
    args["troopInfo"] = json!(param.string(3).unwrap_or_default());
    let result = command(context, &session.uid, "startCapture", args).await;
    let code = result_code(result.as_ref(), fallback);
    let Some(result) = result
        .as_ref()
        .filter(|r| code == OK && r["battleInfo"].is_object())
    else {
        return reject(if code == OK { fallback } else { code });
    };
    let Some(id) = result["battleId"].as_str().filter(|id| !id.is_empty()) else {
        return reject(fallback);
    };
    session.play.capture_id = Some(id.to_owned());
    session.state_mask |= CAPTURE_BATTLE;
    let mut body = code_body(OK);
    body.string(2, id);
    vec![
        sequenced(START_CAPTURE_RESP, sequence, body),
        encounter_packet(&result["battleInfo"]),
        player_alter(Some(session.state_mask), None, None),
    ]
}

async fn finish(
    session: &mut Session,
    context: &Context,
    sequence: &[u8],
    request: &Fields<'_>,
) -> io::Result<Vec<Packet>> {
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
    let result = if complete == 1 || (id.is_some() && (2..=3).contains(&complete)) {
        command(
            context,
            &session.uid,
            "endCapture",
            json!({
                "battleId": id.unwrap_or_default(), "completeState": complete, "captured": slots,
            }),
        )
        .await
    } else {
        None
    };
    let mut settle = ProtoBuilder::new();
    let mut notify = Vec::new();
    if let Some(result) = result.as_ref().filter(|r| r["settleInfo"].is_object()) {
        let info = &result["settleInfo"];
        write_settlement(&mut settle, info);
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
            notify.push(scene::guide_change(
                session,
                "capture_catch_guide_02",
                status,
            ));
        }

        if info["isSuccess"] == true {
            notify.extend(captured_creatures(session, context, info).await);
        }
    } else {
        settle.varint(2, context.now_millis());
        let code = result_code(result.as_ref(), CREATURE_GONE);
        notify.push(error_packet(if code == OK { CREATURE_GONE } else { code }));
    }
    let mut body = ProtoBuilder::new();
    body.bytes(1, settle.as_slice());
    let mut packets = vec![sequenced(END_CAPTURE_RESP, sequence, body)];
    packets.extend(notify);
    Ok(packets)
}

fn write_settlement(settle: &mut ProtoBuilder, info: &Value) {
    if info["isSuccess"] == true {
        settle.varint(1, 1);
    }
    settle.varint(2, number(info, "endTime"));
    for creature in rows(info, "creatures") {
        settle.bytes(3, creature_brief(creature).as_slice());
    }
    reward_items(settle, 4, info);
}

async fn captured_creatures(session: &Session, context: &Context, info: &Value) -> Option<Packet> {
    let mut changes = ProtoBuilder::new();
    let profile = command(context, &session.uid, "profileDex", json!({})).await;
    for creature in rows(info, "creatures") {
        let id = number(creature, "uniqueId");
        let row = profile.as_ref().and_then(|profile| {
            rows(profile, "creatures").find(|row| number(row, "uniqueId") == id)
        });
        changes.bytes(1, creature_data(row.unwrap_or(creature)).as_slice());
        let collection = discovered(number(creature, "templateId"), number(creature, "persona"));
        changes.bytes(3, collection.as_slice());
    }

    (!changes.as_slice().is_empty()).then(|| packet(CREATURE_ALTER_NOTIFY, changes))
}
