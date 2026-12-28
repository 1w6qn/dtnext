use super::*;

const ACTOR_REWARD_NOTIFY: u64 = 0x0002_c89b_3000_ee32;

enum Operation {
    Capture,
    Reward {
        action: &'static str,
        args: Value,
        task: Option<(&'static str, u64)>,
    },
    Advance(&'static str, u64),
}

fn resolve(session: &Session, actor: &str, option: &str) -> Option<Operation> {
    let operation = match (session.map_id, actor, option) {
        (CAPTURE_MAP_1, "arkhub_capture1_mmkabi_auto", "capture") => Operation::Capture,
        (HALL_MAP_ID, "arkhub_main_daily_task_02a", "get_reward") => Operation::Reward {
            action: "claimDailySupply",
            args: json!({}),
            task: None,
        },
        (CAPTURE_MAP_1, "arkhub_capture1_mmkabi_01b", "get_reward") => Operation::Reward {
            action: "claimGuideReward",
            args: json!({"rewardId": "reward_guide_01"}),
            task: Some(("capture_catch_guide_02", 2)),
        },
        (HALL_MAP_ID, "arkhub_main_shiane_02b", "get_reward") => Operation::Reward {
            action: "claimGuideReward",
            args: json!({"rewardId": "reward_guide_02"}),
            task: Some(("capture_update_guide", 1)),
        },
        (HALL_MAP_ID, "arkhub_main_shiane_01" | "arkhub_main_shiane_01b", "capture_guide") => {
            Operation::Advance("capture_catch_guide_01", 1)
        }
        (HALL_MAP_ID, "arkhub_main_terminal_auto", "guide_shiane")
        | (HALL_MAP_ID, "arkhub_main_terminal_01b", "submit_avg") => {
            Operation::Advance("terminal_guide", 1)
        }
        (HALL_MAP_ID, "arkhub_main_terminal_02a", "submit") => {
            Operation::Advance("pixel_unlock", 1)
        }
        (HALL_MAP_ID, "arkhub_main_terminal_02b", "submit") => {
            Operation::Advance("terminal_guide_arkdex", 1)
        }
        (HALL_MAP_ID, "arkhub_main_bryota_01c", "open_guide") => {
            Operation::Advance("arkdex_battle_guide", 2)
        }
        (_, "pixel_unlock", "pixel_unlock")
            if session.scene.guide_flags.get("capture_catch_guide_02") == Some(&2) =>
        {
            Operation::Advance("pixel_unlock_system", 1)
        }
        _ => return None,
    };
    Some(operation)
}

pub(super) async fn submit(
    session: &mut Session,
    context: &Context,
    bytes: &[u8],
) -> io::Result<Vec<Packet>> {
    let (sequence, request) = with_sequence(bytes)?;
    let actor = request.string(1).unwrap_or_default();
    let option = request.string(2).unwrap_or_default();
    let response = |result| sequenced(SUBMIT_ACTOR_OP_RESP, sequence, code_body(result));
    if !session.entered {
        return Ok(vec![response(SCENE_NOT_FOUND)]);
    }
    let Some(operation) = resolve(session, actor, option) else {
        return Ok(vec![response(SERVER_INTERNAL)]);
    };
    let mut alter = code_body(session.state_mask);
    let mut output = vec![response(OK)];
    let mut tasks = ProtoBuilder::new();
    match operation {
        Operation::Capture => {
            let encounter = command(
                context,
                &session.uid,
                "prepareGuideCapture",
                json!({"mapId": session.map_id}),
            )
            .await;
            let result = play::result_code(encounter.as_ref(), SERVER_INTERNAL);
            if let Some(info) = encounter
                .as_ref()
                .map(|value| &value["battleInfo"])
                .filter(|info| result == OK && info.is_object())
            {
                return Ok(vec![response(OK), play::encounter_packet(info)]);
            }
            return Ok(vec![response(result)]);
        }
        Operation::Reward { action, args, task } => {
            let Some(result) = command(context, &session.uid, action, args).await else {
                return Ok(vec![response(SERVER_INTERNAL)]);
            };
            if let Some(result_code) = result["code"].as_u64().filter(|&code| code != OK) {
                return Ok(vec![response(result_code)]);
            }
            let Some(coin) = result["coin"].as_u64() else {
                return Ok(vec![response(SERVER_INTERNAL)]);
            };
            if let Some(rewards) =
                apply_reward(session, &result, coin, task, &mut alter, &mut tasks)
            {
                output.push(rewards);
            }
        }
        Operation::Advance(flag, status) => {
            if !advance_guide(context, &session.uid, flag, status).await {
                return Ok(vec![response(SERVER_INTERNAL)]);
            }
            write_guide_change(session, &mut tasks, flag, status);
            if flag == "pixel_unlock_system" {
                alter.bytes(6, feature_flags([7], true).as_slice());
            }
        }
    }
    if !tasks.as_slice().is_empty() {
        alter.bytes(5, tasks.as_slice());
    }
    output.push(packet(SYNC_ALTER_DATA_NOTIFY, alter));
    Ok(output)
}

pub(super) async fn advance_guide(context: &Context, uid: &str, flag: &str, status: u64) -> bool {
    command(context, uid, "advanceGuide", json!({"flag": flag, "status": status}))
        .await
        .is_some()
}

fn apply_reward(
    session: &mut Session,
    result: &Value,
    coin: u64,
    task: Option<(&str, u64)>,
    alter: &mut ProtoBuilder,
    tasks: &mut ProtoBuilder,
) -> Option<Packet> {
    let mut items = code_body(coin);
    for (id, count) in play::item_counts(result, "itemChanges") {
        items.bytes(2, int_pair(id, count).as_slice());
    }
    alter.bytes(2, items.as_slice());
    if let Some(reset_time) = result["dailyTaskTs"].as_u64() {
        tasks.bytes(3, int_pair(reset_time, 1).as_slice());
    }
    if let Some((flag, status)) = task {
        write_guide_change(session, tasks, flag, status);
        if flag == "capture_catch_guide_02" {
            if session.scene.guide_flags.get("capture_catch_guide_01") == Some(&1) {
                write_guide_change(session, tasks, "capture_catch_guide_01", 2);
            }
            alter.bytes(6, feature_flags([4, 5, 6, 8], true).as_slice());
        }
    }
    let mut rewards = code_body(1);
    play::reward_items(&mut rewards, 2, result);
    result["rewards"]
        .as_array()
        .is_some_and(|items| !items.is_empty())
        .then(|| packet(ACTOR_REWARD_NOTIFY, rewards))
}

pub(in super::super) fn guide_change(session: &mut Session, flag: &str, status: u64) -> Packet {
    let mut alter = code_body(session.state_mask);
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

pub(super) fn guide_flags(profile: &Value) -> BTreeMap<String, u64> {
    // 引导标记持久化之前已有图鉴进度的玩家已解锁对应功能。
    let saved = &profile["local"]["guideFlags"];
    let legacy_progress = profile["dex"]["creatureCollected"]
        .as_u64()
        .unwrap_or_default()
        > 0
        && saved["capture_catch_guide_02"].is_null();
    let legacy_guide = if legacy_progress { 2 } else { 0 };
    let npc_pixels = &profile["local"]["npcPixelArts"];
    let mut flags = [
        ("arkdex_battle_guide", legacy_guide),
        ("area_2_guard", flag(&profile["dex"]["glimmerUnlocked"])),
        ("area_3_guard", flag(&profile["dex"]["protectedUnlocked"])),
        ("terminal_guide", u64::from(legacy_progress)),
        ("area_3_blcok", flag(&npc_pixels["npcPixel_npc_4"])),
        ("terminal_guide_arkdex", u64::from(legacy_progress)),
        ("arkhub_login", u64::from(legacy_progress)),
        ("arkdex_mmkabi1", flag(&npc_pixels["npcPixel_npc_1"])),
        ("capture_catch_guide_02", legacy_guide),
        ("pixel_unlock", u64::from(legacy_progress)),
        ("pixel_unlock_system", u64::from(legacy_progress)),
        ("area_2_block", flag(&npc_pixels["npcPixel_npc_3"])),
        ("area_1_block", flag(&npc_pixels["npcPixel_npc_2"])),
        ("capture_catch_guide_01", legacy_guide),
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

pub(super) fn task(key: &str, status: u64) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    body.string(1, key).varint(2, status);
    body
}

pub(super) fn feature_flags(ids: impl IntoIterator<Item = u64>, enabled: bool) -> ProtoBuilder {
    let mut body = ProtoBuilder::new();
    for id in ids {
        body.bytes(1, int_pair(id, u64::from(enabled)).as_slice());
    }
    body
}
