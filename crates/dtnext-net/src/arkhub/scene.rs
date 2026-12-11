use std::collections::BTreeMap;
use std::io;

use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};

use super::messages::*;
use super::wire::{Frame, ProtoBuilder, HEADER_LEN, MAX_FRAME_LEN};
use super::{
    command, error_packet, fields, packet, pixel, with_sequence, Context, Packet, Session,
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
const ATTR_PIXEL_SHOW_ID: u64 = 8;
const ATTR_CREATURE_FOLLOW: u64 = 1;
const ACTOR_REWARD_NOTIFY: u64 = 0x0002_c89b_3000_ee32;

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
        ENTER_SCENE_REQ => {
            let request = fields(&frame.body)?;
            let instance = request.num(2).unwrap_or_default();
            let invitation = request.string(3).unwrap_or_default();
            let creating_private = request.num(1) == Some(1)
                && instance == 0
                && invitation.is_empty();
            let room = match request.num(1).unwrap_or_default() {
                1 if instance == 0 && invitation.is_empty() => Some(Room {
                    id: OsRng.next_u32() | (1 << 31),
                    owner: session.uid.clone(),
                    code: format!("{:014x}", OsRng.next_u64() & ((1_u64 << 56) - 1)),
                    line: 0,
                    owner_name: String::new(),
                }),
                0 if instance == 0 && invitation.is_empty() => {
                    Some(context.state.arkhub().public_room(HALL_MAP_ID, None))
                }
                0 => u32::try_from(instance).ok().and_then(|id| {
                    context
                        .state
                        .arkhub()
                        .private_room((id != 0).then_some(id), invitation)
                }),
                _ => None,
            };
            if let Some(room) = room {
                enter_scene(session, context, HALL_MAP_ID, room, None, creating_private).await
            } else {
                vec![error_packet(SCENE_NOT_FOUND)]
            }
        }
        CHANGE_SCENE_REQ => {
            let request = fields(&frame.body)?;
            let area = request.num(2).unwrap_or_default();
            let instance = request.num(3).unwrap_or_default();
            let target = match (request.num(1), area as i32, instance) {
                (Some(1), 0, 0)
                    if session.map_id == HALL_MAP_ID && session.scene.room.owner.is_empty() =>
                {
                    Some((
                        HALL_MAP_ID,
                        context
                            .state
                            .arkhub()
                            .public_room(HALL_MAP_ID, Some(session.scene.room.id)),
                        10,
                    ))
                }
                (Some(2), map @ (CAPTURE_MAP_1 | CAPTURE_MAP_2 | PROTECTED_MAP), 0)
                    if area == signed(map) =>
                {
                    Some((map, context.state.arkhub().public_room(map, None), 9))
                }
                (Some(3), _, 0) if area == 0 || area == signed(HALL_MAP_ID) => Some((
                    HALL_MAP_ID,
                    context.state.arkhub().public_room(HALL_MAP_ID, None),
                    9,
                )),
                (Some(4), 0, id) if session.entered => {
                    if let Ok(room_id) = u32::try_from(id) {
                        let result = command(
                            context,
                            &session.uid,
                            "joinInvitedHall",
                            json!({"roomId": room_id}),
                        )
                        .await;
                        result
                            .filter(|result| result["accepted"] == true)
                            .and_then(|result| {
                                context
                                    .state
                                    .arkhub()
                                    .hall_room(result["fromUid"].as_str()?)
                            })
                            .filter(|room| room.id == room_id)
                            .map(|room| (HALL_MAP_ID, room, 3))
                    } else {
                        None
                    }
                }
                _ => None,
            };
            match target {
                Some((map, room, reason)) if session.entered => {
                    enter_scene(session, context, map, room, Some(reason), false).await
                }
                _ => vec![error_packet(SCENE_NOT_FOUND)],
            }
        }
        LOGOUT_SCENE_REQ => {
            let request = fields(&frame.body)?;
            if session.entered && request.num(1) == Some(1) {
                session.entered = false;
                session.map_id = HALL_MAP_ID;
                session.state_mask &= !SCENE_MASK;
                session.scene = SceneState::default();
                vec![packet(LEAVE_SCENE_NOTIFY, code(1))]
            } else {
                vec![error_packet(SCENE_NOT_FOUND)]
            }
        }
        MOVE_REQ => move_player(session, &frame.body)?,
        UPDATE_PLAYER_SETTINGS_REQ => update_settings(session, context, &frame.body).await?,
        CHANGE_OUTLOOK_REQ => change_outlook(session, context, &frame.body).await?,
        MODIFY_PLAYER_ACTION_REQ => modify_action(session, &frame.body)?,
        INTERACT_WITH_UNIT_REQ => {
            let (sequence, request) = with_sequence(&frame.body)?;
            if session.entered && session.map_id == HALL_MAP_ID && request.num(2) == Some(1) {
                return Ok(Some(
                    super::play::table_duel(
                        session,
                        context,
                        request.num(1).unwrap_or_default(),
                        request.num(3).unwrap_or_default() as i32,
                        sequence,
                    )
                    .await,
                ));
            }
            let target = request
                .num(1)
                .and_then(|id| context.state.arkhub().peer(session, id));
            let result = if session.entered && target.is_some() {
                0
            } else {
                SCENE_NOT_FOUND
            };
            vec![sequenced(INTERACT_WITH_UNIT_RESP, sequence, code(result))]
        }
        SUBMIT_ACTOR_OP_REQ => submit_actor_op(session, context, &frame.body).await?,
        GET_BUSINESS_CARD_REQ => business_card(session, context, &frame.body).await?,
        REPORT_PLAYER_ACTIVE_REQ => {
            fields(&frame.body)?;
            Vec::new()
        }
        DO_ROLE_PLAYING_REQ if session.entered => {
            let request = fields(&frame.body)?;
            let mut role = ProtoBuilder::new();
            role.varint(1, request.num(3).unwrap_or_default())
                .string(2, request.string(1).unwrap_or_default())
                .string(3, request.string(2).unwrap_or_default());
            let mut step = code(unit_id(&session.uid));
            step.bytes(7, role.as_slice());
            let mut sync = ProtoBuilder::new();
            sync.bytes(1, step.as_slice());
            for peer in context.state.arkhub().peers(session) {
                context
                    .state
                    .arkhub()
                    .notify(&peer.uid, packet(SYNC_STATE_NOTIFY, sync.clone()));
            }
            Vec::new()
        }
        _ => return Ok(None),
    };
    Ok(Some(packets))
}

fn check_version(bytes: &[u8]) -> io::Result<Packet> {
    let request = fields(bytes)?;
    let mut body = code(SERVER_INTERNAL);
    // ArkHub versions are supplied by the operator for the client data and schema served.
    if let (Ok(pb), Ok(data)) = (
        std::env::var("DTNEXT_ARKHUB_PB_VERSION"),
        std::env::var("DTNEXT_ARKHUB_DATA_VERSION"),
    ) {
        if !pb.is_empty()
            && !data.is_empty()
            && request.string(1) == Some(pb.as_str())
            && request.string(2) == Some(data.as_str())
        {
            body = code(OK);
            body.string(2, &pb).string(3, &data);
        }
    }
    Ok(packet(CHECK_VERSION_RESP, body))
}

fn code(value: u64) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.varint(1, value);
    body
}

fn sequenced(sub_id: u64, sequence: &[u8], body: ProtoBuilder) -> Packet {
    let mut reply = packet(sub_id, body);
    reply.body.splice(..0, sequence.iter().copied());
    reply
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

async fn enter_scene(
    session: &mut Session,
    context: &Context,
    map: i32,
    mut room: Room,
    leave_reason: Option<u64>,
    creating_private: bool,
) -> Vec<Packet> {
    let Some(profile) = command(context, &session.uid, "profile", json!({"mapId": map})).await
    else {
        return vec![error_packet(SERVER_INTERNAL)];
    };
    let protected = profile["dex"]["protectedUnlocked"] == true;
    let glimmer = profile["dex"]["glimmerUnlocked"] == true || protected;
    let shortcut = session.entered && matches!(session.map_id, CAPTURE_MAP_2 | PROTECTED_MAP);
    if (map == PROTECTED_MAP && !protected && !shortcut) || (map == CAPTURE_MAP_2 && !glimmer) {
        return vec![error_packet(CAPTURE_AREA_REQUIRED)];
    }
    let Ok(position) = serde_json::from_value::<[f32; 3]>(profile["sceneSpawn"].clone()) else {
        return vec![error_packet(SCENE_NOT_FOUND)];
    };
    let mut guide = guide_flags(&profile);
    for (key, &status) in &session.scene.guide_flags {
        let flag = guide.entry(key.clone()).or_default();
        *flag = (*flag).max(status);
    }
    if map == HALL_MAP_ID && guide.get("arkhub_login").copied().unwrap_or_default() == 0 {
        if command(
            context,
            &session.uid,
            "advanceGuide",
            json!({"flag": "arkhub_login", "status": 1}),
        )
        .await
        .is_none()
        {
            return vec![error_packet(SERVER_INTERNAL)];
        }
        guide.insert("arkhub_login".into(), 1);
    }
    let now = context.clock.server_time_seconds();
    if room.owner == session.uid {
        room.owner_name = profile["nickname"].as_str().unwrap_or_default().to_owned();
    }
    let brief = player_brief(&session.uid, &profile);
    let body = scene_hello(session, map, &room, position, &brief, &profile, &guide, now);
    if body.as_slice().len() > MAX_FRAME_LEN - HEADER_LEN {
        return vec![error_packet(SERVER_INTERNAL)];
    }
    if creating_private {
        // The shard atomically sets protectTs only after the room response is ready.
        // Joining existing rooms and reconnecting never consume the creation interval.
        match command(context, &session.uid, "reservePrivateRoom", json!({})).await {
            Some(result) if result["reserved"] == true => {}
            Some(_) => return vec![error_packet(502)],
            None => return vec![error_packet(SERVER_INTERNAL)],
        }
    }
    session.map_id = map;
    session.entered = true;
    session.scene = SceneState {
        room,
        avatar: avatar(&profile["hub"]).into_bytes(),
        pixel: pixel::Display::profile(&profile, now),
        following_template: super::play::number(&profile["dex"], "followingCreatureTemplateId"),
        position,
        brief: brief.into_bytes(),
        guide_flags: guide,
        ..SceneState::default()
    };
    let previous_mask = session.state_mask;
    session.state_mask &= !SCENE_MASK;

    let mut output = Vec::with_capacity(3);
    if let Some(reason) = leave_reason {
        output.push(packet(LEAVE_SCENE_NOTIFY, code(reason)));
    }
    output.push(packet(SYNC_ENTER_SCENE_RESULT_NOTIFY, body));
    if previous_mask != 0 {
        output.push(packet(SYNC_ALTER_DATA_NOTIFY, code(session.state_mask)));
    }
    output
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
        code(session.state_mask),
    )])
}

async fn update_settings(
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
    let mut body = code(SCENE_NOT_FOUND);
    if session.entered {
        body = code(SERVER_INTERNAL);
        if settings.len() <= 64 {
            let args = settings
                .iter()
                .map(|(key, value)| (key.to_string(), json!(value)))
                .collect();
            if command(context, &session.uid, "updateSettings", Value::Object(args))
                .await
                .is_some()
            {
                body = code(OK);
                for (key, value) in settings {
                    body.bytes(2, int_pair(signed(key), signed(value)).as_slice());
                }
            }
        }
    }
    Ok(vec![packet(UPDATE_PLAYER_SETTINGS_RESP, body)])
}

async fn change_outlook(
    session: &mut Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    let mut body = code(SCENE_NOT_FOUND);
    if session.entered {
        body = code(SERVER_INTERNAL);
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
                body = code(OK);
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

async fn business_card(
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
            context
                .state
                .arkhub()
                .peer(session, id)
                .map(|peer| peer.uid)
        }
    });
    if let Some(uid) = target.filter(|_| session.entered) {
        if let Some(profile) = command(context, &uid, "profile", json!({})).await {
            let mut name = ProtoBuilder::new();
            name.string(1, &uid);
            put_text(&mut name, 3, &profile["nickname"]);
            put_text(&mut name, 4, &profile["nickNumber"]);
            name.bytes(11, avatar(&profile["hub"]).as_slice());
            let mut card = ProtoBuilder::new();
            card.bytes(1, name.as_slice());
            let dex = &profile["dex"];
            let mut creatures = ProtoBuilder::new();
            put_number(&mut creatures, 1, &dex["creatureCollected"]);
            for row in rows(&dex["creatures"]) {
                if row["uniqueId"] == dex["followingCreatureUniqueId"] {
                    creatures.bytes(2, super::play::creature_brief(row).as_slice());
                }
                if row["uniqueId"] == dex["trade"]["giving"] {
                    let mut trade = ProtoBuilder::new();
                    put_number(&mut trade, 1, &dex["trade"]["wanting"]);
                    trade.bytes(2, super::play::creature_brief(row).as_slice());
                    creatures.bytes(3, trade.as_slice());
                }
            }
            card.bytes(2, creatures.as_slice());
            if let Some(settings) = profile["local"]["settings"].as_object() {
                for (key, value) in settings {
                    if let (Ok(key), Some(value)) = (key.parse::<u32>(), value.as_i64()) {
                        card.bytes(3, int_pair(u64::from(key), value as u64).as_slice());
                    }
                }
            }
            body.bytes(1, card.as_slice());
            return Ok(vec![sequenced(GET_BUSINESS_CARD_RESP, sequence, body)]);
        }
    }
    Ok(vec![
        sequenced(GET_BUSINESS_CARD_RESP, sequence, body),
        error_packet(SCENE_NOT_FOUND),
    ])
}

async fn submit_actor_op(
    session: &mut Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(bytes)?;
    let actor = request.string(1).unwrap_or_default();
    let option = request.string(2).unwrap_or_default();
    let response = |result| sequenced(SUBMIT_ACTOR_OP_RESP, sequence, code(result));
    if !session.entered {
        return Ok(vec![response(SCENE_NOT_FOUND)]);
    }
    if (session.map_id, actor, option) == (CAPTURE_MAP_1, "arkhub_capture1_mmkabi_auto", "capture")
    {
        let encounter = command(
            context,
            &session.uid,
            "prepareGuideCapture",
            json!({"mapId": session.map_id}),
        )
        .await;
        let result = super::play::result_code(encounter.as_ref(), SERVER_INTERNAL);
        if let Some(info) = encounter
            .as_ref()
            .map(|value| &value["battleInfo"])
            .filter(|info| result == OK && info.is_object())
        {
            return Ok(vec![response(OK), super::play::encounter_packet(info)]);
        }
        return Ok(vec![response(result)]);
    }
    let mut alter = code(session.state_mask);
    let mut output = vec![response(OK)];
    let mut tasks = ProtoBuilder::new();
    let reward = match (session.map_id, actor, option) {
        (HALL_MAP_ID, "arkhub_main_daily_task_02a", "get_reward") => {
            Some(("claimDailySupply", json!({}), None))
        }
        (CAPTURE_MAP_1, "arkhub_capture1_mmkabi_01b", "get_reward") => Some((
            "claimGuideReward",
            json!({"rewardId": "reward_guide_01"}),
            Some(("capture_catch_guide_02", 2)),
        )),
        (HALL_MAP_ID, "arkhub_main_shiane_02b", "get_reward") => Some((
            "claimGuideReward",
            json!({"rewardId": "reward_guide_02"}),
            Some(("capture_update_guide", 1)),
        )),
        _ => None,
    };
    if let Some((action, args, task)) = reward {
        let Some(result) = command(context, &session.uid, action, args).await else {
            return Ok(vec![response(SERVER_INTERNAL)]);
        };
        if let Some(result_code) = result["code"].as_u64().filter(|&code| code != OK) {
            return Ok(vec![response(result_code)]);
        }
        let Some(coin) = result["coin"].as_u64() else {
            return Ok(vec![response(SERVER_INTERNAL)]);
        };
        let mut items = code(coin);
        for row in rows(&result["itemChanges"]) {
            if let (Some(id), Some(count)) = (row["itemId"].as_u64(), row["count"].as_u64()) {
                items.bytes(2, int_pair(id, count).as_slice());
            }
        }
        alter.bytes(2, items.as_slice());
        if let Some(reset_time) = result["dailyTaskTs"].as_u64() {
            let mut daily = code(reset_time);
            daily.varint(2, 1);
            tasks.bytes(3, daily.as_slice());
        }
        if let Some((flag, status)) = task {
            write_guide_change(session, &mut tasks, flag, status);
            if flag == "capture_catch_guide_02" {
                if session.scene.guide_flags.get("capture_catch_guide_01") == Some(&1) {
                    write_guide_change(session, &mut tasks, "capture_catch_guide_01", 2);
                }
                alter.bytes(6, feature_flags([4, 5, 6, 8], true).as_slice());
            }
        }
        let mut rewards = code(1);
        super::play::reward_items(&mut rewards, 2, &result);
        if result["rewards"]
            .as_array()
            .is_some_and(|items| !items.is_empty())
        {
            output.push(packet(ACTOR_REWARD_NOTIFY, rewards));
        }
    } else {
        let (flag, status) = match (session.map_id, actor, option) {
            (HALL_MAP_ID, "arkhub_main_shiane_01", "capture_guide") => {
                ("capture_catch_guide_01", 1)
            }
            (HALL_MAP_ID, "arkhub_main_terminal_auto", "guide_shiane") => ("terminal_guide", 1),
            (HALL_MAP_ID, "arkhub_main_terminal_01b", "submit_avg") => ("terminal_guide", 1),
            (HALL_MAP_ID, "arkhub_main_terminal_02a", "submit") => ("pixel_unlock", 1),
            (HALL_MAP_ID, "arkhub_main_bryota_01c", "open_guide") => ("arkdex_battle_guide", 2),
            (_, "pixel_unlock", "pixel_unlock")
                if session.scene.guide_flags.get("capture_catch_guide_02") == Some(&2) =>
            {
                ("pixel_unlock_system", 1)
            }
            _ => return Ok(vec![response(SERVER_INTERNAL)]),
        };
        if command(
            context,
            &session.uid,
            "advanceGuide",
            json!({"flag": flag, "status": status}),
        )
        .await
        .is_none()
        {
            return Ok(vec![response(SERVER_INTERNAL)]);
        }
        write_guide_change(session, &mut tasks, flag, status);
        if flag == "pixel_unlock_system" {
            alter.bytes(6, feature_flags([7], true).as_slice());
        }
    }
    if !tasks.as_slice().is_empty() {
        alter.bytes(5, tasks.as_slice());
    }
    output.push(packet(SYNC_ALTER_DATA_NOTIFY, alter));
    Ok(output)
}

pub(super) fn guide_change(session: &mut Session, flag: &str, status: u64) -> Packet {
    let mut alter = code(session.state_mask);
    let mut tasks = ProtoBuilder::new();
    write_guide_change(session, &mut tasks, flag, status);
    alter.bytes(5, tasks.as_slice());
    packet(SYNC_ALTER_DATA_NOTIFY, alter)
}

fn write_guide_change(session: &mut Session, tasks: &mut ProtoBuilder, flag: &str, status: u64) {
    let flag_status = session.scene.guide_flags.entry(flag.into()).or_default();
    *flag_status = (*flag_status).max(status);
    tasks.bytes(1, task(flag, *flag_status).as_slice());
}

fn guide_flags(profile: &Value) -> BTreeMap<String, u64> {
    // Players who collected data before the guide was persisted already have its features.
    let saved = &profile["local"]["guideFlags"];
    let legacy_progress = profile["dex"]["creatureCollected"]
        .as_u64()
        .unwrap_or_default()
        > 0
        && saved["capture_catch_guide_02"].is_null();
    let mut flags = [
        ("arkdex_battle_guide", if legacy_progress { 2 } else { 0 }),
        ("area_2_guard", flag(&profile["dex"]["glimmerUnlocked"])),
        ("area_3_guard", flag(&profile["dex"]["protectedUnlocked"])),
        ("terminal_guide", u64::from(legacy_progress)),
        ("area_3_blcok", 1),
        ("terminal_guide_arkdex", 1),
        ("arkhub_login", 1),
        ("arkdex_mmkabi1", 1),
        (
            "capture_catch_guide_02",
            if legacy_progress { 2 } else { 0 },
        ),
        ("pixel_unlock", u64::from(legacy_progress)),
        ("pixel_unlock_system", u64::from(legacy_progress)),
        ("area_2_block", 1),
        ("area_1_block", 1),
        (
            "capture_catch_guide_01",
            if legacy_progress { 2 } else { 0 },
        ),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect::<BTreeMap<_, _>>();
    if let Some(saved) = saved.as_object() {
        flags.extend(
            saved
                .iter()
                .filter_map(|(key, value)| Some((key.clone(), value.as_u64()?))),
        );
    }
    flags
}

fn task(key: &str, status: u64) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.string(1, key).varint(2, status);
    body
}

fn int_pair(key: u64, value: u64) -> ProtoBuilder {
    let mut body = code(key);
    body.varint(2, value);
    body
}

fn feature_flags(ids: impl IntoIterator<Item = u64>, enabled: bool) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    for id in ids {
        body.bytes(1, int_pair(id, u64::from(enabled)).as_slice());
    }
    body
}

pub(super) fn lure_buff(lure: &Value) -> ProtoBuilder {
    int_pair(
        lure["itemId"].as_u64().unwrap_or_default(),
        lure["uses"].as_u64().unwrap_or_default(),
    )
}

fn avatar(hub: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.string(1, "ICON").string(2, "avatar_dyn_04");
    put_text(&mut body, 3, &hub["secretary"]);
    put_text(&mut body, 4, &hub["secretarySkinId"]);
    body.varint(5, flag(&hub["secretarySkinSp"]));
    body
}

fn player_brief(uid: &str, profile: &Value) -> ProtoBuilder {
    let hub = &profile["hub"];
    let mut brief = ProtoBuilder::new();
    brief.string(1, uid);
    put_text(&mut brief, 2, &profile["nickname"]);
    put_text(&mut brief, 3, &profile["nickNumber"]);
    brief
        .varint(4, profile["level"].as_u64().unwrap_or(1))
        .varint(5, 1);
    put_text(&mut brief, 6, &hub["secretary"]);
    put_text(&mut brief, 7, &hub["secretarySkinId"]);
    brief.varint(8, flag(&hub["secretarySkinSp"]));
    brief
}

fn scene_hello(
    session: &Session,
    map: i32,
    room: &Room,
    position: [f32; 3],
    brief: &ProtoBuilder,
    profile: &Value,
    guide: &BTreeMap<String, u64>,
    now: i64,
) -> ProtoBuilder {
    let hub = &profile["hub"];
    let mut hall = ProtoBuilder::new();
    hall.varint(1, u64::from(room.id))
        .varint(2, signed(map))
        .varint(3, 200)
        .varint(4, u64::from(room.line))
        .varint(5, 1)
        .varint(6, 200);
    if !room.owner.is_empty() {
        let mut options = ProtoBuilder::new();
        options
            .string(1, &room.code)
            .varint(2, u64::from(room.owner == session.uid))
            .string(3, &room.owner)
            .string(4, &room.owner_name);
        hall.bytes(7, options.as_slice());
    }

    let mut player = ProtoBuilder::new();
    player
        .bytes(1, brief.as_slice())
        .bytes(2, avatar(hub).as_slice());
    player_documents(&mut player, [3, 4, 5, 6, 7, 8, 9], profile, guide, now);
    let mut location = code(unit_id(&session.uid));
    location.bytes(2, vector(position).as_slice());
    let mut result = ProtoBuilder::new();
    result
        .bytes(1, hall.as_slice())
        .bytes(2, player.as_slice())
        .bytes(3, location.as_slice());
    result
}

pub(super) async fn reconnect(session: &Session, context: &Context) -> Packet {
    let Some(profile) = command(context, &session.uid, "profile", json!({})).await else {
        return error_packet(SERVER_INTERNAL);
    };
    let mut data = code(session.state_mask);
    player_documents(
        &mut data,
        [2, 3, 4, 5, 6, 7, 8],
        &profile,
        &session.scene.guide_flags,
        context.clock.server_time_seconds(),
    );
    let mut body = ProtoBuilder::new();
    body.bytes(1, data.as_slice());
    for peer in context.state.arkhub().peers(session).iter().take(64) {
        body.bytes(2, appearance(peer).as_slice());
    }
    if let Some(battle_id) = session.play.battle_id() {
        body.varint(3, battle_id);
    }
    if body.as_slice().len() > MAX_FRAME_LEN - HEADER_LEN {
        return error_packet(SERVER_INTERNAL);
    }
    packet(ON_RECONNECT_NOTIFY, body)
}

fn appearance(peer: &Session) -> ProtoBuilder {
    let mut body = code(unit_id(&peer.uid));
    body.varint(2, 0)
        .varint(4, peer.state_mask)
        .bytes(6, vector(peer.scene.position).as_slice())
        .bytes(7, &peer.scene.brief)
        .bytes(
            8,
            int_pair(ATTR_CREATURE_FOLLOW, peer.scene.following_template).as_slice(),
        )
        .bytes(
            8,
            int_pair(ATTR_PIXEL_SHOW_ID, peer.scene.pixel.visible_id).as_slice(),
        );
    body
}

#[derive(PartialEq)]
pub(super) struct PeerState {
    brief: Vec<u8>,
    position: [f32; 3],
    mask: u64,
    shrink: u64,
    move_time: u64,
    pixel_id: u64,
    following_template: u64,
}

pub(super) fn sync_peers(
    session: &Session,
    context: &Context,
    known: &mut BTreeMap<u64, PeerState>,
) -> Vec<Packet> {
    let mut peers = context.state.arkhub().peers(session);
    peers.sort_unstable_by(|a, b| a.uid.cmp(&b.uid));
    let mut next = BTreeMap::new();
    let mut scene = ProtoBuilder::new();
    let mut movement = ProtoBuilder::new();
    for peer in peers.into_iter().take(64) {
        let id = unit_id(&peer.uid);
        let previous = known.get(&id);
        if previous.is_none_or(|entry| entry.brief != peer.scene.brief) {
            scene.bytes(1, appearance(&peer).as_slice());
        }
        let current = PeerState {
            brief: peer.scene.brief,
            position: peer.scene.position,
            mask: peer.state_mask,
            shrink: peer.scene.shrink,
            move_time: peer.scene.move_time,
            pixel_id: peer.scene.pixel.visible_id,
            following_template: peer.scene.following_template,
        };
        if previous.is_some_and(|entry| *entry != current) {
            let mut step = code(id);
            step.varint(2, current.mask)
                .varint(3, current.shrink)
                .bytes(4, vector(current.position).as_slice())
                .varint(5, current.move_time);
            if previous.is_some_and(|entry| entry.pixel_id != current.pixel_id) {
                step.bytes(6, int_pair(ATTR_PIXEL_SHOW_ID, current.pixel_id).as_slice());
            }
            if previous.is_some_and(|entry| entry.following_template != current.following_template)
            {
                step.bytes(
                    6,
                    int_pair(ATTR_CREATURE_FOLLOW, current.following_template).as_slice(),
                );
            }
            movement.bytes(1, step.as_slice());
        }
        next.insert(id, current);
    }
    scene.packed_varints(2, known.keys().filter(|id| !next.contains_key(id)).copied());
    *known = next;
    let mut output = Vec::new();
    if !scene.as_slice().is_empty() {
        output.push(packet(SYNC_SCENE_NOTIFY, scene));
    }
    if !movement.as_slice().is_empty() {
        output.push(packet(SYNC_STATE_NOTIFY, movement));
    }
    output
}

fn player_documents(
    body: &mut ProtoBuilder,
    [task_id, attr_id, creature_id, item_id, pixel_id, buff_id, feature_id]: [u32; 7],
    profile: &Value,
    guide: &BTreeMap<String, u64>,
    now: i64,
) {
    let hub = &profile["hub"];
    let local = &profile["local"];
    let dex = &profile["dex"];
    let mut tasks = ProtoBuilder::new();
    for (key, &value) in guide {
        tasks.bytes(1, task(key, value).as_slice());
    }
    put_number(&mut tasks, 2, &dex["dailyTaskTs"]);
    put_number(&mut tasks, 3, &hub["pixelArtBanUntil"]);

    let mut attrs = ProtoBuilder::new();
    let settings = &local["settings"];
    for (id, default) in [(4, 1), (5, 1), (9, flag(&hub["globalBan"]))] {
        let key = id.to_string();
        let value = settings[key.as_str()]
            .as_i64()
            .map_or(default, |value| value as u64);
        attrs.bytes(1, int_pair(id, value).as_slice());
    }
    if let Some(settings) = settings.as_object() {
        for (id, value) in settings {
            if let (Ok(id), Some(value)) = (id.parse::<u32>(), value.as_i64()) {
                if !matches!(id, 4 | 5 | 9) {
                    attrs.bytes(1, int_pair(u64::from(id), value as u64).as_slice());
                }
            }
        }
    }

    let mut items = code(dex["coin"].as_u64().unwrap_or_default());
    for row in rows(&dex["items"]) {
        if let (Some(id), Some(count)) = (row["itemId"].as_u64(), row["count"].as_u64()) {
            items.bytes(2, int_pair(id, count).as_slice());
        }
    }
    let dex_open = guide
        .get("capture_catch_guide_02")
        .copied()
        .unwrap_or_default()
        >= 2;
    let mut features = feature_flags([4, 5, 6, 8], dex_open);
    let pixel_open = guide
        .get("pixel_unlock_system")
        .copied()
        .unwrap_or_default()
        > 0;
    features.bytes(1, int_pair(7, u64::from(pixel_open)).as_slice());

    let mut buffs = ProtoBuilder::new();
    if dex["activeLure"]["uses"]
        .as_u64()
        .is_some_and(|uses| uses > 0)
    {
        buffs.bytes(1, lure_buff(&dex["activeLure"]).as_slice());
    }

    body.bytes(task_id, tasks.as_slice())
        .bytes(attr_id, attrs.as_slice())
        .bytes(creature_id, creature_doc(dex).as_slice())
        .bytes(item_id, items.as_slice())
        .bytes(pixel_id, pixel::document(profile, now).as_slice())
        .bytes(buff_id, buffs.as_slice())
        .bytes(feature_id, features.as_slice());
}

fn creature_doc(dex: &Value) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    for row in rows(&dex["creatures"]) {
        let Some(id) = row["uniqueId"].as_u64() else {
            continue;
        };
        let mut creature = code(id);
        put_number(&mut creature, 2, &row["templateId"]);
        put_number(&mut creature, 3, &row["persona"]);
        creature.varint(4, flag(&row["liked"]));
        put_number(&mut creature, 5, &row["gainTime"]);
        put_text(
            &mut creature,
            6,
            row.get("source").unwrap_or(&row["sourceUid"]),
        );
        body.bytes(1, creature.as_slice());
    }
    for species in rows(&dex["collection"]) {
        let Some(template) = species["templateId"].as_u64() else {
            continue;
        };
        for persona in rows(&species["personas"]).filter_map(Value::as_u64) {
            let mut collection = int_pair(template, persona);
            // The saved persona set records discovery, independent of current ownership.
            collection.varint(3, 1);
            body.bytes(2, collection.as_slice());
        }
    }
    for row in rows(&dex["squads"]) {
        let mut squad = code(row["squadIdx"].as_u64().unwrap_or_default());
        for slot in rows(&row["slot"]) {
            if let (Some(index), Some(id)) =
                (slot["slotIdx"].as_u64(), slot["creatureUniqueId"].as_u64())
            {
                squad.bytes(2, int_pair(index, id).as_slice());
            }
        }
        body.bytes(3, squad.as_slice());
    }
    put_number(&mut body, 4, &dex["followingCreatureUniqueId"]);
    put_number(&mut body, 5, &dex["trade"]["wanting"]);
    put_number(&mut body, 6, &dex["trade"]["giving"]);
    body
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn flag(value: &Value) -> u64 {
    u64::from(value == true)
}

fn put_number(body: &mut ProtoBuilder, field: u32, value: &Value) {
    if let Some(value) = value.as_u64().or_else(|| value.as_i64().map(|n| n as u64)) {
        body.varint(field, value);
    }
}

fn put_text(body: &mut ProtoBuilder, field: u32, value: &Value) {
    if let Some(value) = value.as_str() {
        body.string(field, value);
    }
}
