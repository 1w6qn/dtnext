mod actor;
mod documents;
mod entry;
mod peers;
mod player;

pub(super) use actor::guide_change;
pub(super) use peers::{reconnect, sync_peers};

use std::collections::BTreeMap;
use std::io;

use serde_json::{json, Value};

use super::messages::*;
use super::wire::{Frame, ProtoBuilder, HEADER_LEN, MAX_FRAME_LEN};
use super::{
    code_body, command, error_packet, fields, packet, pixel, play, sequenced, with_sequence,
    Context, Packet, Session,
};

pub(super) const HALL_MAP_ID: i32 = -1_520_665_757;
const CAPTURE_MAP_1: i32 = -820_616_879;
const CAPTURE_MAP_2: i32 = -820_813_487;
const PROTECTED_MAP: i32 = -820_747_951;
const OK: u64 = 100;
const SERVER_INTERNAL: u64 = 105;
const SCENE_NOT_FOUND: u64 = 501;
const CAPTURE_AREA_REQUIRED: u64 = 609;
const MOVE_MASK: u64 = 0x3;
const INTERACT_MASK: u64 = 0x100;
const PIXEL_CREATE_MASK: u64 = 0x1000;
const SCENE_MASK: u64 = MOVE_MASK | INTERACT_MASK | PIXEL_CREATE_MASK;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Room {
    pub(super) id: u32,
    pub(super) owner: String,
    pub(super) code: String,
    line: u32,
    owner_name: String,
}

impl Default for Room {
    fn default() -> Self {
        Self::public(1)
    }
}

impl Room {
    pub(super) fn public(line: u32) -> Self {
        Self {
            id: line,
            owner: String::new(),
            code: String::new(),
            line,
            owner_name: String::new(),
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct SceneState {
    pub(super) room: Room,
    pub(super) avatar: Vec<u8>,
    pub(super) pixel: pixel::Display,
    pub(super) following_template: u64,
    pub(super) position: [f32; 3],
    shrink: u64,
    move_time: u64,
    brief: Vec<u8>,
    pub(super) guide_flags: BTreeMap<String, u64>,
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
        CHECK_VERSION_REQ => vec![check_version(&frame.body)?],
        ENTER_SCENE_REQ => entry::enter(session, context, &frame.body).await?,
        CHANGE_SCENE_REQ => entry::change(session, context, &frame.body).await?,
        LOGOUT_SCENE_REQ => entry::logout(session, &frame.body)?,
        MOVE_REQ => move_player(session, &frame.body)?,
        UPDATE_PLAYER_SETTINGS_REQ => {
            player::update_settings(session, context, &frame.body).await?
        }
        CHANGE_OUTLOOK_REQ => player::change_outlook(session, context, &frame.body).await?,
        MODIFY_PLAYER_ACTION_REQ => modify_action(session, &frame.body)?,
        INTERACT_WITH_UNIT_REQ => peers::interact(session, context, &frame.body).await?,
        SUBMIT_ACTOR_OP_REQ => actor::submit(session, context, &frame.body).await?,
        GET_BUSINESS_CARD_REQ => player::business_card(session, context, &frame.body).await?,
        REPORT_PLAYER_ACTIVE_REQ => {
            fields(&frame.body)?;
            Vec::new()
        }
        DO_ROLE_PLAYING_REQ if session.entered => peers::role_play(session, context, &frame.body)?,
        _ => return Ok(None),
    };
    Ok(Some(packets))
}

fn check_version(bytes: &[u8]) -> io::Result<Packet> {
    let request = fields(bytes)?;
    let mut body = code_body(SERVER_INTERNAL);
    // 版本由运营方按本次使用的客户端数据和协议配置。
    if let (Ok(pb), Ok(data)) = (
        std::env::var("DTNEXT_ARKHUB_PB_VERSION"),
        std::env::var("DTNEXT_ARKHUB_DATA_VERSION"),
    ) {
        if !pb.is_empty()
            && !data.is_empty()
            && request.string(1) == Some(pb.as_str())
            && request.string(2) == Some(data.as_str())
        {
            body = code_body(OK);
            body.string(2, &pb).string(3, &data);
        }
    }
    Ok(packet(CHECK_VERSION_RESP, body))
}

fn signed(value: i32) -> u64 {
    i64::from(value) as u64
}

pub(super) fn unit_id(uid: &str) -> u64 {
    let id = uid.parse::<u64>().unwrap_or_else(|_| {
        uid.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        })
    });
    id | (1 << 40)
}

pub(super) fn vector(position: [f32; 3]) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    for (field, coordinate) in (1..=3).zip(position) {
        body.fixed32(field, coordinate.to_bits());
    }
    body
}

fn move_player(session: &mut Session, bytes: &[u8]) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    if !session.entered {
        return Ok(vec![error_packet(SCENE_NOT_FOUND)]);
    }
    let status = request.num(1).unwrap_or_default();
    if status & !MOVE_MASK != 0 {
        return Ok(vec![error_packet(SERVER_INTERNAL)]);
    }
    if let Some(position) = request.bytes(3) {
        let position = fields(position)?;
        let xyz =
            [1, 2, 3].map(|field| f32::from_bits(position.fixed32(field).unwrap_or_default()));
        if xyz.iter().any(|coordinate| !coordinate.is_finite()) {
            let mut correction = ProtoBuilder::new();
            correction.bytes(1, vector(session.scene.position).as_slice());
            return Ok(vec![packet(FORCE_SET_POSITION_NOTIFY, correction)]);
        }
        session.scene.position = xyz;
    }
    session.state_mask = (session.state_mask & !MOVE_MASK) | status;
    session.scene.shrink = request.num(2).unwrap_or_default();
    session.scene.move_time = request.num(4).unwrap_or_default();
    Ok(Vec::new())
}

fn modify_action(session: &mut Session, bytes: &[u8]) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    let mask = request.num(2).unwrap_or_default();
    if !session.entered || mask == 0 || mask & !(INTERACT_MASK | PIXEL_CREATE_MASK) != 0 {
        return Ok(vec![error_packet(SERVER_INTERNAL)]);
    }
    match request.num(1) {
        Some(1) => session.state_mask |= mask,
        Some(2) => session.state_mask &= !mask,
        _ => return Ok(vec![error_packet(SERVER_INTERNAL)]),
    }
    Ok(vec![packet(
        SYNC_ALTER_DATA_NOTIFY,
        code_body(session.state_mask),
    )])
}

pub(super) fn int_pair(key: u64, value: u64) -> ProtoBuilder {
    let mut body = code_body(key);
    body.varint(2, value);
    body
}

pub(super) fn lure_buff(lure: &Value) -> ProtoBuilder {
    int_pair(
        lure["itemId"].as_u64().unwrap_or_default(),
        lure["uses"].as_u64().unwrap_or_default(),
    )
}

fn flag(value: &Value) -> u64 {
    u64::from(value == true)
}
