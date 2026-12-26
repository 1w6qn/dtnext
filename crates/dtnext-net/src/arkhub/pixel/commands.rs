use std::io;

use dtnext_shard::player_ops::arkhub::ArkhubCommand;
use serde_json::{json, Value};

use super::super::messages::*;
use super::super::wire::{Frame, ProtoBuilder};
use super::super::{
    code_body, command, error_packet, fields, http, packet, request, sequenced, with_sequence,
    Context, Packet, Session,
};
use super::{collection, creation, current_display, display_delta, num, text};

const OK: u64 = 100;
const FAILED: u64 = 606;

pub(in super::super) async fn dispatch(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Option<Vec<Packet>>> {
    let now = context.clock.server_time_seconds();
    let output = match frame.sub_id {
        REQUEST_PIXEL_ART_UPLOAD_TOKEN_REQ => {
            vec![upload_token(&session.uid, context, now, &frame.body).await?]
        }
        SAVE_PIXEL_ART_REQ => save(session, context, now, &frame.body).await?,
        PUBLISH_PIXEL_ART_REQ | DELETE_PIXEL_ART_REQ | DELETE_PIXEL_ART_COLLECTION_REQ => {
            edit(session, context, frame).await?
        }
        COLLECT_PIXEL_ART_REQ => vec![collect(session, context, now, &frame.body).await?],
        SET_PIXEL_ART_DISPLAY_REQ
        | SET_PIXEL_ART_ALBUM_DISPLAY_REQ
        | SET_PIXEL_ART_NICKNAME_VISIBLE_REQ
        | SET_PIXEL_ART_SHOW_DISPLAY_REQ => {
            vec![set_display(session, context, frame).await?]
        }
        _ => return Ok(None),
    };
    Ok(Some(output))
}

async fn upload_token(uid: &str, context: &Context, now: i64, bytes: &[u8]) -> io::Result<Packet> {
    let (seq, body) = with_sequence(bytes)?;
    let mut response = ProtoBuilder::new();
    let md5 = body.string(2).unwrap_or("");
    let id = body.num(1).unwrap_or(0);
    let shard_id = context.state.router.handle_for(uid).id;
    let result = request(
        &context.state,
        uid,
        now,
        ArkhubCommand::AllocatePixel {
            shard_id,
            id,
            md5: md5.to_owned(),
        },
    )
    .await
    .and_then(Result::ok)
    .and_then(|reply| dtnext_json::from_slice::<Value>(&reply.bytes).ok());
    if let Some(result) = result {
        let mut credential = ProtoBuilder::new();
        credential
            .varint(1, num(&result, "id"))
            .string(2, text(&result, "token"))
            .varint(3, num(&result, "expires"));
        response.varint(1, OK).bytes(2, credential.as_slice());
    } else {
        response.varint(1, FAILED);
    }
    Ok(sequenced(
        REQUEST_PIXEL_ART_UPLOAD_TOKEN_RESP,
        seq,
        response,
    ))
}

async fn save(
    session: &mut Session,
    context: &Context,
    now: i64,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let uid = &session.uid;
    let body = fields(bytes)?;
    let id = body.num(1).unwrap_or_default();
    if id == 0 || body.num(2) != Some(1) {
        return Ok(Vec::new());
    }
    let result = if body.num(3) == Some(1) {
        command(context, uid, "publishPixelArt", json!({"id": id})).await
    } else {
        http::pixel(&context.state, id, now, false)
            .await
            .ok()
            .flatten()
            .filter(|row| row["uid"] == *uid)
    };
    let Some(row) = result else {
        return Ok(vec![error_packet(FAILED)]);
    };
    let mut change = ProtoBuilder::new();
    change.bytes(1, creation(id, &row).as_slice());
    Ok(vec![display_delta(session, context, change).await])
}

async fn edit(session: &mut Session, context: &Context, frame: &Frame) -> io::Result<Vec<Packet>> {
    let uid = &session.uid;
    let (seq, body) = with_sequence(&frame.body)?;
    let id = body.num(1).unwrap_or_default();
    let (response_id, action) = match frame.sub_id {
        PUBLISH_PIXEL_ART_REQ => (PUBLISH_PIXEL_ART_RESP, "publishPixelArt"),
        DELETE_PIXEL_ART_REQ => (DELETE_PIXEL_ART_RESP, "deletePixelArt"),
        _ => (DELETE_PIXEL_ART_COLLECTION_RESP, "deletePixelArtCollection"),
    };
    let result = command(
        context,
        uid,
        action,
        json!({"id": id, "md5": body.string(2)}),
    )
    .await;
    let Some(row) = result else {
        return Ok(vec![sequenced(response_id, seq, code_body(FAILED))]);
    };
    let mut change = ProtoBuilder::new();
    match frame.sub_id {
        PUBLISH_PIXEL_ART_REQ => {
            change
                .bytes(1, creation(id, &row).as_slice())
                .packed_varints(10, [id]);
        }
        DELETE_PIXEL_ART_REQ => {
            change.packed_varints(2, [id]);
        }
        _ => {
            change.packed_varints(4, [id]);
        }
    }
    Ok(vec![
        sequenced(response_id, seq, code_body(OK)),
        display_delta(session, context, change).await,
    ])
}

async fn collect(
    session: &mut Session,
    context: &Context,
    now: i64,
    bytes: &[u8],
) -> io::Result<Packet> {
    let uid = &session.uid;
    let body = fields(bytes)?;
    let owner = body.string(1).unwrap_or("");
    let id = body.num(2).unwrap_or_default();
    let row = http::pixel(&context.state, id, now, true)
        .await
        .ok()
        .flatten();
    if owner == uid || !row.is_some_and(|row| row["uid"] == owner) {
        return Ok(error_packet(FAILED));
    }
    let creator = command(context, owner, "pixelCreator", json!({}))
        .await
        .unwrap_or_default();
    let Some(row) = command(
        context,
        uid,
        "collectPixelArt",
        json!({
            "id": id, "uid": owner, "showNickname": creator["showNickname"],
            "nickname": text(&creator, "nickname"),
            "nickNumber": text(&creator, "nickNumber"),
        }),
    )
    .await
    else {
        return Ok(error_packet(FAILED));
    };
    let mut change = ProtoBuilder::new();
    change.bytes(3, collection(id, &row).as_slice());
    notify_creator(context, owner, uid, id).await;
    Ok(display_delta(session, context, change).await)
}

async fn notify_creator(context: &Context, owner: &str, uid: &str, id: u64) {
    let Some(image) = command(
        context,
        owner,
        "recordPixelCollector",
        json!({"id": id, "collector": uid}),
    )
    .await
    else {
        return;
    };
    let Some(display) = current_display(context, owner).await else {
        return;
    };
    let mut update = ProtoBuilder::new();
    update.bytes(1, creation(id, &image).as_slice());
    display.write_delta(&mut update);
    context
        .state
        .arkhub
        .notify(owner, packet(PIXEL_ART_ALTER_NOTIFY, update));
}

async fn set_display(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Packet> {
    let body = fields(&frame.body)?;
    let id = body.num(1).unwrap_or_default();
    let action = match frame.sub_id {
        SET_PIXEL_ART_DISPLAY_REQ => "setPixelArtDisplay",
        SET_PIXEL_ART_ALBUM_DISPLAY_REQ => "setPixelArtAlbumDisplay",
        SET_PIXEL_ART_NICKNAME_VISIBLE_REQ => "setPixelArtNicknameVisible",
        _ => "setPixelArtShowDisplay",
    };
    if command(context, &session.uid, action, json!({"id": id}))
        .await
        .is_none()
    {
        return Ok(error_packet(FAILED));
    }
    Ok(display_delta(session, context, ProtoBuilder::new()).await)
}
