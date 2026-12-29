use super::*;

pub(super) fn scene_notice_frame(snapshot: &Value, event: &Value, legacy: bool) -> Option<io::Result<Frame>> {
    if legacy {
        return None;
    }
    let code = i16::try_from(event["code"].as_i64()?)
        .ok()
        .filter(|code| *code > 0)?;
    let seat = u8::try_from(number(snapshot, "seat")).ok()?;
    let ints = match event["kind"].as_str()? {
        "shopLevel" => vec![i32::try_from(event["level"].as_i64()?)
            .ok()
            .filter(|lvl| *lvl > 0)?],
        "bossDamage" => vec![],
        // The native perfect-battle bubble routes by intParams[0], not just uIdx.
        "perfectBattle" => vec![i32::from(seat.checked_add(1)?)],
        _ => return None,
    };
    Some(
        battle::encode_table_scene_notice(seat, code, &ints).map(|body| Frame {
            message_id: wire::BATTLE_SCENE_BROADCAST_DN,
            body,
        }),
    )
}

pub(super) fn golden_char_frame(event: &Value) -> io::Result<Option<Frame>> {
    let Some(code) = event["code"]
        .as_i64()
        .and_then(|code| i16::try_from(code).ok())
        .filter(|&code| code > 0)
    else {
        return Ok(None);
    };
    let Some(chess_identifier) = event["chessIdentifier"]
        .as_i64()
        .and_then(|id| i32::try_from(id).ok())
        .filter(|&id| id >= 0)
    else {
        return Ok(None);
    };
    let Some(positions) = event["positions"]
        .as_array()
        .and_then(|positions| {
            positions
                .iter()
                .map(|position| i32::try_from(position.as_i64()?).ok())
                .collect::<Option<Vec<_>>>()
        })
        .filter(|positions| positions.len() >= 2)
    else {
        return Ok(None);
    };
    let Some(seat) = event["seat"]
        .as_u64()
        .and_then(|value| u8::try_from(value).ok())
    else {
        return Ok(None);
    };
    Ok(Some(Frame {
        message_id: wire::BATTLE_SCENE_BROADCAST_DN,
        body: battle::encode_golden_char(seat, code, chess_identifier, &positions)?,
    }))
}

pub(super) fn gift_key(gift: &Value) -> Option<(u8, i32)> {
    Some((
        u8::try_from(gift["sender"].as_u64()?).ok()?,
        i32::try_from(gift["sourceItem"].as_i64()?).ok()?,
    ))
}

pub(super) async fn send_beacon_gifts(
    writer: &mut (impl AsyncWrite + Unpin),
    ticket: &Ticket<'_>,
    current: &Value,
    seen: &mut BTreeSet<(u8, i32)>,
) -> io::Result<()> {
    if ticket.team
        || !ticket.cooperative
        || ticket.legacy_season
        || current["phase"] != "preparation"
    {
        return Ok(());
    }
    let seat = number(current, "seat");
    for gift in list(&current["beaconGifts"]) {
        if gift["recipient"].as_i64() != Some(seat) {
            continue;
        }
        let Some(key) = gift_key(gift) else { continue };
        let Ok(code) = i16::try_from(number(gift, "code")) else {
            continue;
        };
        if code <= 0 || !seen.insert(key) {
            continue;
        }
        send(
            writer,
            Frame {
                message_id: wire::BATTLE_SCENE_BROADCAST_DN,
                body: battle::encode_beacon_gift(
                    seat as u8,
                    code,
                    string(gift, "chessId"),
                    key.0,
                )?,
            },
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn send_chat(
    writer: &mut (impl AsyncWrite + Unpin),
    ticket: &Ticket<'_>,
    chat: &Value,
) -> io::Result<()> {
    let uid = string(chat, "uid");
    let emoji_group = string(chat, "group");
    let emoji_id = string(chat, "emoji");
    let frame = Frame {
        message_id: if ticket.team {
            team::message_id::CHAT_DN
        } else {
            wire::BATTLE_CHAT_DN
        },
        body: codec::encode_chat(uid, emoji_group, emoji_id)?,
    };
    send(writer, frame).await
}
