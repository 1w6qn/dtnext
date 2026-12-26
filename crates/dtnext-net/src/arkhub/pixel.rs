mod commands;

pub(super) use commands::dispatch;

use dtnext_shard::{arkhub_pixel_publish_period, ARKHUB_PIXEL_PUBLISH_LIMIT};
use serde_json::{json, Value};

use super::messages::PIXEL_ART_ALTER_NOTIFY;
use super::wire::ProtoBuilder;
use super::{command, packet, Context, Packet, Session};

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

async fn current_display(context: &Context, uid: &str) -> Option<Display> {
    let settings = command(context, uid, "pixelSettings", json!({})).await?;
    Some(Display::new(
        &settings,
        num(&settings, "remainingPublishCount"),
    ))
}

async fn display_delta(session: &mut Session, context: &Context, mut body: ProtoBuilder) -> Packet {
    if let Some(display) = current_display(context, &session.uid).await {
        session.scene.pixel = display;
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
    body.bytes(1, creation(id, image).as_slice())
        .packed_varints(10, [id]);
    state
        .arkhub
        .notify(uid, packet(PIXEL_ART_ALTER_NOTIFY, body));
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
