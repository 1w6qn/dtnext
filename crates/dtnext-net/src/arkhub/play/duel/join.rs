use super::*;
use serde::Deserialize;

pub(in crate::arkhub) async fn table_duel(
    session: &mut Session,
    context: &Context,
    target: u64,
    squad: i32,
    sequence: &[u8],
) -> io::Result<Vec<Packet>> {
    let mut reply = vec![sequenced(
        INTERACT_WITH_UNIT_RESP,
        sequence,
        code_body(DUEL_UNAVAILABLE),
    )];
    if !session.play.can_join_duel() {
        return Ok(reply);
    }
    let Some(info) = command(
        context,
        &session.uid,
        "joinDuel",
        json!({"tableId": target, "squadIdx": squad, "mapId": session.map_id}),
    )
    .await
    .filter(|info| info["code"] == OK && info["multiplayer"] == true) else {
        return Ok(reply);
    };
    let config = DuelConfig::deserialize(&info)?;
    if let Some(update) = multiplayer::join(session, context, config, info, target) {
        reply = vec![
            sequenced(INTERACT_WITH_UNIT_RESP, sequence, code_body(0)),
            update,
        ];
    }
    Ok(reply)
}

pub(super) async fn join_duel(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(&frame.body)?;
    let param = fields(request.bytes(1).unwrap_or_default())?;
    let mode = param.num(1).unwrap_or_default();
    let mut body = code_body(DUEL_UNAVAILABLE);
    body.varint(2, mode);
    let reject = || vec![sequenced(JOIN_DUEL_RESP, sequence, body)];
    if !session.play.can_join_duel() {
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
    let Some(info) = result.filter(|_| code == OK) else {
        let code = if code == 301 { DUEL_UNAVAILABLE } else { code };
        let mut body = code_body(code);
        body.varint(2, mode);
        return Ok(vec![sequenced(JOIN_DUEL_RESP, sequence, body)]);
    };
    let config = DuelConfig::deserialize(&info)?;
    if info["multiplayer"] == true {
        return Ok(
            match multiplayer::join(
                session,
                context,
                config,
                info,
                param.num(2).unwrap_or_default(),
            ) {
                Some(update) => {
                    let mut body = code_body(OK);
                    body.varint(2, mode);
                    vec![sequenced(JOIN_DUEL_RESP, sequence, body), update]
                }
                None => reject(),
            },
        );
    }
    let (Some(id), Some(battle_id), Some(seed)) = (
        info["duelId"].as_str(),
        info["battleId"].as_u64(),
        info["randSeed"].as_u64(),
    ) else {
        return Ok(reject());
    };
    let mode = config.mode;
    let duel = Duel {
        id: id.to_owned(),
        battle_id,
        stage: DuelStage::loading(context, seed, config.loading_ms),
        wins: 0,
        started: false,
        lineup: Lineup::from_player(&info["players"][0], config.character_limit),
        config,
        results: Vec::new(),
    };
    let joined = joined_packet(&info, id, battle_id, &duel.config, &duel.stage);
    session.play.duel = Some(duel);
    let mut body = code_body(OK);
    body.varint(2, mode);
    Ok(vec![sequenced(JOIN_DUEL_RESP, sequence, body), joined])
}

pub(in crate::arkhub) fn joined_packet(
    info: &Value,
    id: &str,
    battle_id: u64,
    config: &DuelConfig,
    stage: &DuelStage,
) -> Packet {
    let mut configuration = stage.body();
    for player in rows(info, "players") {
        configuration.bytes(5, player_entry(player).as_slice());
    }
    for npc in rows(info, "npcInfo") {
        let mut entry = ProtoBuilder::new();
        entry
            .varint(1, number(npc, "npcId"))
            .string(2, npc["strategyId"].as_str().unwrap_or_default());
        configuration.bytes(6, entry.as_slice());
    }
    let mut joined = ProtoBuilder::new();
    joined
        .string(1, id)
        .string(2, &config.stage_id)
        .varint(3, battle_id)
        .varint(4, config.mode)
        .bytes(5, configuration.as_slice());
    packet(ON_JOIN_DUEL_NOTIFY, joined)
}

fn player_entry(player: &Value) -> ProtoBuilder {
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

    entry
}
