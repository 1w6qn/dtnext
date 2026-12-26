use super::documents::{avatar, card, player_brief};
use super::*;

pub(super) async fn update_settings(
    session: &Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    let mut settings = BTreeMap::new();
    for entry in request.messages(1) {
        let entry = fields(entry)?;
        settings.insert(
            entry.num(1).unwrap_or_default() as i32,
            entry.num(2).unwrap_or_default() as i32,
        );
    }
    let mut body = code_body(SCENE_NOT_FOUND);
    if session.entered {
        body = code_body(SERVER_INTERNAL);
        let args = settings
            .iter()
            .map(|(key, value)| (key.to_string(), json!(value)))
            .collect();
        if command(context, &session.uid, "updateSettings", Value::Object(args))
            .await
            .is_some()
        {
            body = code_body(OK);
            for (key, value) in settings {
                body.bytes(2, int_pair(signed(key), signed(value)).as_slice());
            }
        }
    }
    Ok(vec![packet(UPDATE_PLAYER_SETTINGS_RESP, body)])
}

pub(super) async fn change_outlook(
    session: &mut Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    let mut body = code_body(SCENE_NOT_FOUND);
    if session.entered {
        body = code_body(SERVER_INTERNAL);
        if let (Some(character), Some(skin)) = (request.string(1), request.string(2)) {
            let special = request.num(3).unwrap_or_default() != 0;
            if !character.is_empty()
                && !skin.is_empty()
                && command(
                    context,
                    &session.uid,
                    "setSecretary",
                    json!({
                        "secretary": character, "secretarySkinId": skin, "secretarySkinSp": special,
                    }),
                )
                .await
                .is_some_and(|result| result["result"] == 0)
            {
                body = code_body(OK);
                if let Some(profile) = command(context, &session.uid, "profile", json!({})).await {
                    session.scene.brief = player_brief(&session.uid, &profile).into_bytes();
                    session.scene.avatar = avatar(&profile["hub"]).into_bytes();
                }
                body.string(2, character)
                    .string(3, skin)
                    .varint(4, u64::from(special));
            }
        }
    }
    Ok(vec![packet(CHANGE_OUTLOOK_RESP, body)])
}

pub(super) async fn business_card(
    session: &Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(bytes)?;
    let mut body = ProtoBuilder::new();
    let target = request.num(1).and_then(|id| {
        if id == unit_id(&session.uid) {
            Some(session.uid.clone())
        } else {
            context.state.arkhub.peer(session, id).map(|peer| peer.uid)
        }
    });
    if let Some(uid) = target.filter(|_| session.entered) {
        if let Some(profile) = command(context, &uid, "profile", json!({})).await {
            body.bytes(1, card(&uid, &profile).as_slice());
            return Ok(vec![sequenced(GET_BUSINESS_CARD_RESP, sequence, body)]);
        }
    }
    Ok(vec![
        sequenced(GET_BUSINESS_CARD_RESP, sequence, body),
        error_packet(SCENE_NOT_FOUND),
    ])
}
