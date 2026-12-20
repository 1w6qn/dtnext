use std::io;

use dtnext_shard::{ARKHUB_PIXEL_PUBLISH_LIMIT, arkhub_pixel_publish_period};
use dtnext_shard::player_ops::arkhub::ArkhubCommand;
use serde_json::{json, Value};

use super::messages::*;
use super::wire::{Frame, ProtoBuilder};
use super::{
    command, error_packet, fields, packet, request, with_sequence, Context, Packet, Session,
};

const OK: u64 = 100;
const FAILED: u64 = 606;

#[derive(Clone, Default)]
pub(super) struct Display {
    pub(super) visible_id: u64,
    selected_id: u64,
    album_id: u64,
    show_nickname: bool,
    hidden: bool,
    remaining: u64,
}

impl Display {
    fn new(settings: &Value, remaining: u64) -> Self {
        Self {
            visible_id: num(settings, "visiblePixelArtId"),
            selected_id: num(settings, "displayPixelArtId"),
            album_id: num(settings, "albumDisplayId"),
            show_nickname: settings["showNickname"] == true,
            hidden: settings["hideDisplay"] == true,
            remaining,
        }
    }

    pub(super) fn profile(profile: &Value, now: i64) -> Self {
        let period = arkhub_pixel_publish_period(now);
        let remaining = ARKHUB_PIXEL_PUBLISH_LIMIT
            .saturating_sub(num(&profile["local"]["pixelPublishPeriod"], period));
        Self::new(&profile["pixelDisplay"], remaining)
    }

    fn write_delta(&self, body: &mut ProtoBuilder) {
        body.varint(5, self.selected_id)
            .varint(6, u64::from(self.show_nickname))
            .varint(7, self.album_id)
            .varint(9, self.remaining)
            .varint(11, u64::from(self.hidden));
    }
}

pub(super) async fn dispatch(
    session: &mut Session,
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
                            .packed_varints(10, [id]);
                    }
                    DELETE_PIXEL_ART_REQ => {
                        change.packed_varints(2, [id]);
                    }
                    _ => {
                        change.packed_varints(4, [id]);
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
                let creator = command(context, owner, "pixelCreator", json!({}))
                    .await
                    .unwrap_or_default();
                if let Some(row) = command(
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
                {
                    change.bytes(3, collection(id, &row).as_slice());
                    if let Some(image) = command(
                        context,
                        owner,
                        "recordPixelCollector",
                        json!({"id": id, "collector": uid}),
                    )
                    .await
                    {
                        if let Some(settings) =
                            command(context, owner, "pixelSettings", json!({})).await
                        {
                            let display =
                                Display::new(&settings, num(&settings, "remainingPublishCount"));
                            let mut update = ProtoBuilder::new();
                            update.bytes(1, creation(id, &image).as_slice());
                            display.write_delta(&mut update);
                            context
                                .state
                                .arkhub
                                .notify(owner, packet(PIXEL_ART_ALTER_NOTIFY, update));
                        }
                    }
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
            let action = match frame.sub_id {
                SET_PIXEL_ART_DISPLAY_REQ => "setPixelArtDisplay",
                SET_PIXEL_ART_ALBUM_DISPLAY_REQ => "setPixelArtAlbumDisplay",
                SET_PIXEL_ART_NICKNAME_VISIBLE_REQ => "setPixelArtNicknameVisible",
                _ => "setPixelArtShowDisplay",
            };
            if command(context, uid, action, json!({"id": id}))
                .await
                .is_some()
            {
                output.push(display_delta(session, context, change).await);
                return Ok(Some(output));
            } else {
                output.push(error_packet(FAILED));
            }
        }
        _ => return Ok(None),
    }
    if !change.as_slice().is_empty() {
        output.push(display_delta(session, context, change).await);
    }
    Ok(Some(output))
}

async fn display_delta(session: &mut Session, context: &Context, mut body: ProtoBuilder) -> Packet {
    if let Some(settings) = command(context, &session.uid, "pixelSettings", json!({})).await {
        session.scene.pixel = Display::new(&settings, num(&settings, "remainingPublishCount"));
    }
    session.scene.pixel.write_delta(&mut body);
    packet(PIXEL_ART_ALTER_NOTIFY, body)
}

pub(super) async fn npc_reward(session: &mut Session, context: &Context, id: &str) -> Packet {
    let mut body = ProtoBuilder::new();
    body.string(8, id);
    display_delta(session, context, body).await
}

pub(super) fn notify_review(state: &crate::ServerState, uid: &str, id: u64, image: &Value) {
    let mut body = ProtoBuilder::new();
    body.bytes(1, creation(id, image).as_slice()).packed_varints(10, [id]);
    state.arkhub.notify(uid, packet(PIXEL_ART_ALTER_NOTIFY, body));
}

pub(super) fn document(profile: &Value, now: i64) -> ProtoBuilder {
    let local = &profile["local"];
    let display = Display::profile(profile, now);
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
    doc.varint(3, display.selected_id)
        .varint(4, u64::from(display.show_nickname))
        .varint(5, display.album_id)
        .varint(7, display.remaining)
        .varint(8, now as u64)
        .varint(10, u64::from(display.hidden));
    if let Some(obtained) = local["npcPixelArts"].as_object() {
        for (id, value) in obtained {
            if value == true {
                doc.string(6, id);
            }
        }
    }
    doc
}

fn creation(id: u64, row: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, id)
        .string(2, text(row, "md5"))
        .varint(3, dtnext_rules::arkhub::pixel_status(row))
        .varint(4, num(row, "created"))
        .varint(5, num(row, "updated"))
        .varint(6, num(row, "publishedAt"))
        .varint(7, num(row, "revision"))
        .varint(8, num(row, "collectedCount"));
    body
}

fn collection(id: u64, row: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, id)
        .string(2, text(row, "uid"))
        .string(3, text(row, "nickname"))
        .string(4, text(row, "nickNumber"))
        .varint(5, u64::from(row["anonymous"] != false))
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
