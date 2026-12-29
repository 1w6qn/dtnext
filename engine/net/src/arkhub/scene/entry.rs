use super::actor::{advance_guide, guide_flags};
use super::documents::scene_hello;
use super::*;
use rand::{rngs::OsRng, RngCore};

enum Arrival {
    Join,
    CreatePrivate,
    Change(u64),
}

pub(super) async fn enter(
    session: &mut Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    let instance = request.num(2).unwrap_or_default();
    let invitation = request.string(3).unwrap_or_default();
    let empty = instance == 0 && invitation.is_empty();
    let (room, arrival) = match request.num(1).unwrap_or_default() {
        1 if empty => (
            Some(Room {
                id: OsRng.next_u32() | (1 << 31),
                owner: session.uid.clone(),
                code: format!("{:014x}", OsRng.next_u64() & ((1_u64 << 56) - 1)),
                line: 0,
                owner_name: String::new(),
            }),
            Arrival::CreatePrivate,
        ),
        0 if empty => (None, Arrival::Join),
        0 => {
            let room = u32::try_from(instance).ok().and_then(|id| {
                context
                    .state
                    .arkhub
                    .private_room((id != 0).then_some(id), invitation)
            });
            let Some(room) = room else {
                return Ok(vec![error_packet(SCENE_NOT_FOUND)]);
            };
            (Some(room), Arrival::Join)
        }
        _ => return Ok(vec![error_packet(SCENE_NOT_FOUND)]),
    };
    Ok(enter_scene(session, context, HALL_MAP_ID, room, arrival).await)
}

pub(super) async fn change(
    session: &mut Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    let area = request.num(2).unwrap_or_default();
    let instance = request.num(3).unwrap_or_default();
    let target = match (request.num(1), area as i32, instance) {
        (Some(1), 0, 0) if session.map_id == HALL_MAP_ID && session.scene.room.owner.is_empty() => {
            Some((HALL_MAP_ID, None, 10))
        }
        (Some(2), map, 0) if in_capture_area(map) && area == signed(map) => Some((map, None, 9)),
        (Some(3), _, 0) if area == 0 || area == signed(HALL_MAP_ID) => {
            Some((HALL_MAP_ID, None, 9))
        }
        (Some(4), 0, id) if session.entered => invited_hall(session, context, id)
            .await
            .map(|room| (HALL_MAP_ID, Some(room), 3)),
        _ => None,
    };
    Ok(match target {
        Some((map, room, reason)) if session.entered => {
            enter_scene(session, context, map, room, Arrival::Change(reason)).await
        }
        _ => vec![error_packet(SCENE_NOT_FOUND)],
    })
}

async fn invited_hall(session: &Session, context: &Context, id: u64) -> Option<Room> {
    let room_id = u32::try_from(id).ok()?;
    let result = command(
        context,
        &session.uid,
        "joinInvitedHall",
        json!({"roomId": room_id}),
    )
    .await;
    result
        .filter(|result| result["accepted"] == true)
        .and_then(|result| context.state.arkhub.hall_room(result["fromUid"].as_str()?))
        .filter(|room| room.id == room_id)
}

pub(super) fn logout(session: &mut Session, bytes: &[u8]) -> io::Result<Vec<Packet>> {
    let request = fields(bytes)?;
    if !session.entered || request.num(1) != Some(1) {
        return Ok(vec![error_packet(SCENE_NOT_FOUND)]);
    }
    session.entered = false;
    session.map_id = HALL_MAP_ID;
    session.state_mask &= !SCENE_MASK;
    session.scene = SceneState::default();
    Ok(vec![packet(LEAVE_SCENE_NOTIFY, code_body(1))])
}

async fn enter_scene(
    session: &mut Session,
    context: &Context,
    map: i32,
    requested: Option<Room>,
    arrival: Arrival,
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
    let Some(limit) = profile["channelLimit"].as_u64() else {
        return vec![error_packet(SERVER_INTERNAL)];
    };
    let exclude = matches!(arrival, Arrival::Change(10)).then_some(session.scene.room.id);
    let mut room = match context
        .state
        .arkhub
        .select_room(&session.uid, map, requested, exclude, limit as usize)
    {
        Ok(room) => room,
        Err(code) => return vec![error_packet(code)],
    };
    let mut guide = guide_flags(&profile);
    for (key, &status) in &session.scene.guide_flags {
        let flag = guide.entry(key.clone()).or_default();
        *flag = (*flag).max(status);
    }
    let now = context.clock.server_time_seconds();
    if room.owner == session.uid {
        room.owner_name = profile["nickname"].as_str().unwrap_or_default().to_owned();
    }
    let mut scene = SceneState {
        room,
        pixel: pixel::Display::profile(&profile, now),
        following_template: play::number(&profile["dex"], "followingCreatureTemplateId"),
        position,
        guide_flags: guide,
        ..SceneState::default()
    };
    scene.set_outlook(&session.uid, &profile);
    let body = scene_hello(&session.uid, map, &scene, &profile, now);
    if body.as_slice().len() > MAX_FRAME_LEN - HEADER_LEN {
        return vec![error_packet(SERVER_INTERNAL)];
    }
    // 首次入场的快照保留 0 触发自动引导，下次入场才切换为手动交互。
    if matches!(arrival, Arrival::CreatePrivate) {
        // 回包就绪后才由分片原子更新 protectTs，加入已有房间和重连不消耗建房间隔。
        match command(context, &session.uid, "reservePrivateRoom", json!({})).await {
            Some(result) if result["reserved"] == true => {}
            Some(_) => return vec![error_packet(502)],
            None => return vec![error_packet(SERVER_INTERNAL)],
        }
    } else if map == HALL_MAP_ID
        && scene.guide_flags.get("arkhub_login") == Some(&0)
        && !advance_guide(context, &session.uid, "arkhub_login", 1).await
    {
        return vec![error_packet(SERVER_INTERNAL)];
    }
    session.map_id = map;
    session.entered = true;
    session.scene = scene;
    let previous_mask = session.state_mask;
    session.state_mask &= !SCENE_MASK;

    let mut output = Vec::with_capacity(3);
    if let Arrival::Change(reason) = arrival {
        output.push(packet(LEAVE_SCENE_NOTIFY, code_body(reason)));
    }
    output.push(packet(SYNC_ENTER_SCENE_RESULT_NOTIFY, body));
    if previous_mask != 0 {
        output.push(session.mask_packet());
    }
    output
}
