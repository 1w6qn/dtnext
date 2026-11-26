use std::io;

use dtnext_shard::{arkhub_pixel_publish_period, ArkhubCommand, ARKHUB_PIXEL_PUBLISH_LIMIT};
use serde_json::{json, Value};

use super::messages::*;
use super::wire::{Frame, ProtoBuilder};
use super::{
    command, error_packet, fields, packet, request, with_sequence, Context, Packet, Session,
};

const OK: u64 = 100;
const FAILED: u64 = 606;

pub(super) async fn dispatch(
    session: &Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Option<Vec<Packet>>> {
    let uid = &session.uid;
    let now = context.clock.server_time_seconds();
    let mut output = Vec::new();
    let mut change = ProtoBuilder::new();
    match frame.sub_id {
        REQUEST_PIXEL_ART_UPLOAD_TOKEN_REQ => {
            let (seq, body) = with_sequence(&frame.body)?;
            let mut response = ProtoBuilder::new();
            let md5 = body.string(2).unwrap_or("");
            let id = body.num(1).unwrap_or(0);
            let shard_id = context.state.handle_for(uid).id;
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
            .and_then(|reply| serde_json::from_slice::<Value>(&reply.bytes).ok());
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
            output.push(sequenced(
                REQUEST_PIXEL_ART_UPLOAD_TOKEN_RESP,
                seq,
                response,
            ));
        }
        SAVE_PIXEL_ART_REQ => {
            let body = fields(&frame.body)?;
            let id = body.num(1).unwrap_or_default();
            if id > 0 && body.num(2) == Some(1) {
                let result = if body.num(3) == Some(1) {
                    command(context, uid, "publishPixelArt", json!({"id": id})).await
                } else {
                    super::http::pixel(&context.state, id, now, false)
                        .await
                        .ok()
                        .flatten()
                        .filter(|row| row["uid"] == *uid)
                };
                if let Some(row) = result {
                    change.bytes(1, creation(id, &row).as_slice());
                } else {
                    output.push(error_packet(FAILED));
                }
            }
        }
        PUBLISH_PIXEL_ART_REQ | DELETE_PIXEL_ART_REQ | DELETE_PIXEL_ART_COLLECTION_REQ => {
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
                json!({"id": id, "md5": body.string(2), "delete": action == "deletePixelArt"}),
            )
            .await;
            let mut response = ProtoBuilder::new();
            if let Some(row) = result {
                response.varint(1, OK);
                match frame.sub_id {
                    PUBLISH_PIXEL_ART_REQ => {
                        change
                            .bytes(1, creation(id, &row).as_slice())
                            .varint(9, num(&row, "remainingPublishCount"))
                            .varint(10, id);
                    }
                    DELETE_PIXEL_ART_REQ => {
                        change.varint(2, id);
                    }
                    _ => {
                        change.varint(4, id);
                    }
                }
            } else {
                response.varint(1, FAILED);
            }
            output.push(sequenced(response_id, seq, response));
        }
        COLLECT_PIXEL_ART_REQ => {
            let body = fields(&frame.body)?;
            let owner = body.string(1).unwrap_or("");
            let id = body.num(2).unwrap_or_default();
            let row = super::http::pixel(&context.state, id, now, true)
                .await
                .ok()
                .flatten();
            if owner != uid && row.is_some_and(|row| row["uid"] == owner) {
                if let Some(row) = command(
                    context,
                    uid,
                    "collectPixelArt",
                    json!({"id": id, "uid": owner}),
                )
                .await
                {
                    change.bytes(3, collection(id, &row).as_slice());
                } else {
                    output.push(error_packet(FAILED));
                }
            } else {
                output.push(error_packet(FAILED));
            }
        }
        SET_PIXEL_ART_DISPLAY_REQ
        | SET_PIXEL_ART_ALBUM_DISPLAY_REQ
        | SET_PIXEL_ART_NICKNAME_VISIBLE_REQ
        | SET_PIXEL_ART_SHOW_DISPLAY_REQ => {
            let body = fields(&frame.body)?;
            let id = body.num(1).unwrap_or_default();
            let (action, field) = match frame.sub_id {
                SET_PIXEL_ART_DISPLAY_REQ => ("setPixelArtDisplay", 5),
                SET_PIXEL_ART_ALBUM_DISPLAY_REQ => ("setPixelArtAlbumDisplay", 7),
                SET_PIXEL_ART_NICKNAME_VISIBLE_REQ => ("setPixelArtNicknameVisible", 6),
                _ => ("setPixelArtShowDisplay", 11),
            };
            if command(context, uid, action, json!({"id": id}))
                .await
                .is_some()
            {
                change.varint(field, id);
            } else {
                output.push(error_packet(FAILED));
            }
        }
        _ => return Ok(None),
    }
    if !change.as_slice().is_empty() {
        output.push(packet(PIXEL_ART_ALTER_NOTIFY, change));
    }
    Ok(Some(output))
}

pub(super) fn document(local: &Value, now: i64) -> ProtoBuilder {
    let mut doc = ProtoBuilder::new();
    if let Some(album) = local["album"].as_object() {
        for (key, value) in album {
            if let Ok(id) = key.parse() {
                doc.bytes(1, creation(id, value).as_slice());
            }
        }
    }
    if let Some(collections) = local["pixelCollection"].as_object() {
        for (key, value) in collections {
            if let Ok(id) = key.parse() {
                doc.bytes(2, collection(id, value).as_slice());
            }
        }
    }
    let period = arkhub_pixel_publish_period(now);
    let remaining =
        ARKHUB_PIXEL_PUBLISH_LIMIT.saturating_sub(num(&local["pixelPublishPeriod"], period));
    doc.varint(3, num(&local["setPixelArtDisplay"], "id"))
        .varint(4, num(&local["setPixelArtNicknameVisible"], "id"))
        .varint(5, num(&local["setPixelArtAlbumDisplay"], "id"))
        .varint(7, remaining)
        .varint(8, now as u64)
        .varint(10, num(&local["setPixelArtShowDisplay"], "id"));
    doc
}

fn creation(id: u64, row: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, id)
        .string(2, text(row, "md5"))
        .varint(3, if row["published"] == true { 3 } else { 0 })
        .varint(4, num(row, "created"))
        .varint(5, num(row, "updated"))
        .varint(6, num(row, "publishedAt"))
        .varint(7, num(row, "revision"));
    body
}

fn collection(id: u64, row: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, id)
        .string(2, text(row, "uid"))
        .varint(5, 1)
        .varint(6, num(row, "collectedAt"));
    body
}

fn num(row: &Value, name: &str) -> u64 {
    row[name].as_u64().unwrap_or_default()
}
fn text<'a>(row: &'a Value, name: &str) -> &'a str {
    row[name].as_str().unwrap_or_default()
}

fn sequenced(sub_id: u64, seq: &[u8], body: ProtoBuilder) -> Packet {
    let mut result = packet(sub_id, body);
    result.body.splice(..0, seq.iter().copied());
    result
}
