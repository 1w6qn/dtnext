use serde_json::to_vec as encode;
use rand::RngCore;
use serde_json::{json, Value};

use super::*;
use dtnext_rules::autochess::{self, data::is_legacy_activity};

#[path = "autochess/rooms.rs"]
pub(super) mod rooms;

#[path = "autochess/round_editor.rs"]
mod round_editor;

impl ShardWorker {
    pub(super) fn control_stronghold_save(
        &mut self, uid: &str, now: i64, phase_now: i64, edit: Option<dtnext_ops::stronghold::SaveEdit>,
        request_id: &str,
    ) -> dtnext_ops::stronghold::SaveResult {
        use dtnext_ops::stronghold::{SaveError, valid_key};
        use autochess::save_inspection;

        if crate::validate_control_token(uid, "uid").is_err() {
            return Err(SaveError::Invalid);
        }
        if !self.known_player(uid).map_err(|_| SaveError::Unavailable)? {
            return Err(SaveError::Missing);
        }
        if edit.is_some() && self.resources.autochess_rooms_unavailable {
            return Err(SaveError::Unavailable);
        }
        if let Some(edit) = edit.as_ref().filter(|edit| edit.edits_round()) {
            self.edit_paused_stronghold_round(uid, now, phase_now, edit, request_id)?;
            let mut view = self.control_stronghold_save(uid, now, phase_now, None, request_id)?;
            view["saved"] = json!(true);
            return Ok(view);
        }
        let data = self.resources.autochess.clone();
        let package = self.resources.package.clone();
        let co_op = self.resources.autochess_rooms.as_ref()
            .map(|rooms| if rooms.has_pending_commit(uid) { Ok(true) } else { rooms.has_active_member(uid, phase_now) }).transpose()
            .map_err(|_| SaveError::Unavailable)?.unwrap_or(false);
        let room = if edit.is_none() && co_op {
            self.resources.autochess_rooms.as_ref().and_then(|rooms| {
                if rooms.has_pending_commit(uid) { return None; }
                rooms.player_diagnostics(uid, phase_now, self.resources.package.as_deref(),
                    data.as_deref(), self.resources.autochess_season.as_deref()).ok().flatten()
            })
        } else { None };
        let room_unavailable = self.resources.autochess_rooms_unavailable;
        let persistent = self.store.is_some();
        let player = &mut self.player_mut(uid).map_err(|_| SaveError::Unavailable)?.player;
        let root = player.get(&["autochessPerm"]).unwrap_or_default();
        let runs = player.get(&["dnExt", "autochess", "runs"]).unwrap_or_default();
        let Some(edit) = edit else {
            let mut view = save_inspection::view(&root, data.as_deref(), now, &runs, Some(co_op));
            view["room"] = json!(room);
            view["roomUnavailable"] = json!(room_unavailable);
            if room_unavailable {
                view["roomActive"] = Value::Null;
                view["busy"] = Value::Null;
            }
            if let Some(seasons) = view["seasons"].as_array_mut() {
                for season in seasons {
                    let Some(id) = season["id"].as_str() else { continue; };
                    if season["solo"].is_object() { continue; }
                    let Some(receipt) = player.get(&["dnExt", "autochess", "settlements", id]) else { continue; };
                    if receipt.get("roomId").is_none() && receipt["version"] == season["version"]
                        && receipt["response"]["result"] == 0 && receipt["resumeRound"].is_u64()
                    {
                        season["lastResume"] = json!({
                            "round":receipt["resumeRound"].as_u64(),
                            "matched":receipt["resumeMatched"].as_bool(),
                            "settledAt":receipt["settledAt"].as_i64(),
                        });
                    }
                }
            }
            view["persistent"] = json!(persistent);
            view["uid"] = json!(uid);
            if uid == "1" && persistent && !co_op && !room_unavailable {
                if let (Some(data), Some(package)) = (data.as_deref(), package.as_deref()) {
                    if let Some((activity, version)) = data.active_version(now) {
                        if let Ok(values) = autochess::simulation::solo_coin_preview::paused_round_values(
                            player, package, data, uid, activity, now,
                        ) {
                            view["roundEditor"] = json!({
                                "activity": activity, "version": version, "round": values.round,
                                "revision": values.revision, "coin": values.coin, "hp": values.hp,
                                "maxHp": values.max_hp, "lineup": values.lineup,
                                "aiPlan": values.ai_plan, "companion": values.companion,
                                "companionAvailable": values.companion_available,
                            });
                        }
                    }
                }
            }
            return Ok(view);
        };
        if !persistent {
            return Err(SaveError::Unavailable);
        }
        let Some(data) = data else { return Err(SaveError::Unavailable); };
        if !valid_key(&edit.activity) || !valid_key(&edit.version)
            || edit.round_revision.is_some()
            || !(matches!(edit.field.as_str(), "balance" | "trophies")
                || edit.field.strip_prefix("strategy:").is_some_and(valid_key))
            || !(0..=save_inspection::MAX_VALUE).contains(&edit.value)
            || !(0..=save_inspection::MAX_VALUE).contains(&edit.expected)
        {
            return Err(SaveError::Invalid);
        }
        if co_op || save_inspection::has_solo_run(&root, &runs) { return Err(SaveError::Busy); }
        let applied = self.commit_user_request_checked(uid, now, persist::OP_OPERATOR_STRONGHOLD_SAVE, |staged, _| {
            Ok(save_inspection::set_value(&mut staged.player, &data, now,
                &edit.activity, &edit.version, &edit.field, edit.expected, edit.value)?)
        }).map_err(|_| SaveError::Unavailable)?;
        if !applied { return Err(SaveError::Stale); }
        tracing::info!(uid, request_id, activity=%edit.activity, field=%edit.field,
            old=edit.expected, new=edit.value, "local operator edited Stronghold save");
        let player = &mut self.player_mut(uid).map_err(|_| SaveError::Unavailable)?.player;
        let root = player.get(&["autochessPerm"]).unwrap_or_default();
        let mut view = save_inspection::view(&root, Some(&data), now, &runs, Some(co_op));
        view["persistent"] = json!(true);
        view["uid"] = json!(uid);
        view["saved"] = json!(true);
        Ok(view)
    }
}

fn single_identity() -> autochess::simulation::RunIdentity {
    let mut random = rand::rngs::OsRng;
    autochess::simulation::RunIdentity {
        seed: random.next_u64(),
        team_id: format!("ac-team-{:016x}", random.next_u64()),
        team_token: format!(
            "{:016x}{:016x}",
            random.next_u64(),
            random.next_u64()
        ),
        scene_id: format!("ac-scene-{:016x}", random.next_u64()),
        scene_token: format!(
            "{:016x}{:016x}",
            random.next_u64(),
            random.next_u64()
        ),
        battle_id: format!("ac-battle-{:016x}", random.next_u64()),
    }
}

fn assist_season<'a>(
    data: &'a autochess::AutoChessData,
    now: i64,
    args: &Value,
) -> Result<(&'a str, &'a str), RuleError> {
    let (activity, version) = autochess::season::active_version(data, now)?;
    if args["actId"].as_str() != Some(activity) {
        return Err(RuleError::bad_request("卫戍协议序列不可用"));
    }
    Ok((activity, version))
}

impl super::resources::ShardResources {
    // 覆盖 dnExt 会丢失房间发布所需的玩家 WAL 回执。
    pub(super) fn check_room_commit_before_save_replace(&self, uid: &str) -> Result<(), &'static str> {
        if self.autochess_rooms_unavailable {
            return Err("卫戍协议房间库不可用，无法核对待提交记录，请在恢复后重试");
        }
        if self.autochess_rooms.as_ref().is_some_and(|rooms| rooms.has_pending_commit(uid)) {
            return Err("卫戍协议房间提交尚未完成，请在恢复后重试");
        }
        Ok(())
    }
}

impl ShardWorker {
    fn finish_autochess_commit(&mut self, uid: &str, rooms: &rooms::RoomJournal) -> Result<(), ShardError> {
        if rooms.has_pending_commit(uid) {
            // 失败的 WAL 末帧可能已完整落盘，须在重启校验后才能决定丢弃还是发布房间变更。
            if !self.store.as_ref().is_some_and(ShardStore::wal_usable) {
                return Err(ShardError::unavailable("卫戍协议房间提交等待玩家日志恢复"));
            }
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            rooms.finish_room_commit(uid, &mut player.player, None)?;
        }
        Ok(())
    }

    pub(super) fn recover_autochess_commits(&mut self, shards: usize) {
        if !self.store.as_ref().is_some_and(ShardStore::wal_usable) {
            return;
        }
        if let Some(rooms) = self.resources.autochess_rooms.clone() {
            for uid in rooms.pending_players() {
                if super::router::shard_id_for(&uid, shards) == self.shard_id {
                    if let Err(error) = self.finish_autochess_commit(&uid, &rooms) {
                        tracing::warn!(uid, ?error, "AutoChess room commit recovery deferred");
                    }
                }
            }
        }
    }

    pub(super) fn autochess_season_claim(
        &mut self,
        uid: &str,
        now: i64,
        activity: &str,
        milestone: Option<&str>,
    ) -> ShardResult {
        let data = self.resources.autochess_season.clone()
            .ok_or_else(|| ShardError::unavailable("历史卫戍协议内容目录不可用"))?;
        self.commit_package_request(uid, now, persist::OP_AUTOCHESS, "卫戍协议内容包不可用", |player, package| {
            let claim = autochess::claim_milestones(
                &mut player.player, package, &data, activity, now, milestone,
            )?;
            let items = serde_json::to_vec(&claim.items)?;
            let push = (!claim.medals.is_empty()).then(|| encode(&json!([{
                "path": "medalFinish", "payload": {"idList": claim.medals},
            }]))).transpose()?;
            let delta = player.take_delta_part();
            let bytes = if milestone.is_some() {
                response::activity_reward_milestone_body(&items, push.as_deref(), delta.as_bytes())
            } else {
                let milestones = serde_json::to_vec(&claim.milestones)?;
                response::activity_reward_all_milestone_body(
                    &milestones, &items, push.as_deref(), delta.as_bytes(),
                )
            };
            Ok(bytes)
        })
    }

    pub(super) fn refresh_autochess(&mut self, uid: &str, now: i64, phase_now: i64) -> Result<(), ShardError> {
        let rooms = self.resources.autochess_rooms.clone();
        if let Some(rooms) = &rooms {
            self.finish_autochess_commit(uid, rooms)?;
        }
        let catalogues = [self.resources.autochess.clone(), self.resources.autochess_season.clone()];
        for data in catalogues.into_iter().flatten() {
            let version = if data.is_legacy() { data.reward_version(now) } else { data.active_version(now) };
            self.commit_user_request_checked(uid, now, persist::OP_AUTOCHESS, |player, _| {
                if let Some(seasons) = data.seasons.as_object() {
                    for activity in seasons.keys() {
                        if player.player.get(&["invite", "ACTIVITY", activity]).is_some() {
                            autochess::invitation::execute(
                                &mut player.player, &data, activity, now, "inviteRefresh",
                                &json!({"phaseNow":phase_now}), None, false,
                            )?;
                        }
                    }
                }
                let Some((activity, version)) = version else { return Ok(()) };
                let package = player.package.as_ref().ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
                if data.is_legacy() && autochess::season::check_entry(&mut player.player, activity).is_err() {
                    return Ok(());
                }
                player.account_squads.refresh(&mut player.player, package, &data, activity, version, now)?;
                if let Some(rooms) = rooms.as_ref() {
                    rooms.sync_team(&mut player.player, uid, activity, &data, now, phase_now, None)?;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    pub(super) fn autochess_command(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> ShardResult {
        if let Some(rooms) = self.resources.autochess_rooms.clone() {
            self.finish_autochess_commit(uid, &rooms)?;
        }
        let route_activity = args.get("activityId").or_else(|| args.get("actId")).and_then(Value::as_str);
        if action == "report" && args["uid"] == uid {
            return Err(RuleError::bad_request("只能举报本局其他同盟成员").into());
        }
        let legacy = if action == "socket" {
            if args["teamTick"] == true && args["command"] == "tick" {
                if let Some(rooms) = &self.resources.autochess_rooms {
                    let id = args["serverId"].as_str().unwrap_or_default();
                    if let Some(left) = rooms.team_departure(uid, id, now)? {
                        self.commit_user_request_checked(uid, now, persist::OP_AUTOCHESS, |player, _| {
                            autochess::season::clear_departed_team(&mut player.player, id)?;
                            Ok(())
                        })?;
                        return ShardReply::json(&left);
                    }
                }
            }
            let room_activity = match self.resources.autochess_rooms.as_ref() {
                Some(rooms) => rooms.socket_activity(uid, args["serverId"].as_str().unwrap_or_default())?,
                None => None,
            };
            let activity = if let Some(activity) = room_activity {
                activity
            } else {
                let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
                autochess::simulation::socket_activity(&mut player.player, args)?
            };
            is_legacy_activity(&activity)
        } else {
            let legacy = args["legacySeason"] == true;
            if route_activity.is_some_and(|activity| is_legacy_activity(activity) != legacy) {
                return Err(RuleError::bad_request("卫戍协议活动与接口不匹配").into());
            }
            legacy
        };
        let data = if legacy {
            self.resources.autochess_season.clone()
        } else {
            self.resources.autochess.clone()
        }.ok_or_else(|| ShardError::unavailable("卫戍协议内容目录不可用"))?;
        if matches!(action, "assistCandidate" | "systemAssistCandidate") {
            let (activity, version) = assist_season(&data, now, args)?;
            let package = self
                .resources
                .package
                .clone()
                .ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
            if action == "systemAssistCandidate" {
                let value = autochess::chess_pool::system_assist_candidate(
                    &package, &data, activity, version, args,
                )?;
                return ShardReply::json(&value);
            }
            if !self.players.contains_key(uid) {
                let known = match self.store.as_ref() {
                    Some(store) => store.has_player(uid).map_err(anyhow_to_shard)?,
                    None => false,
                };
                if !known {
                    return Ok(ShardReply::plain(b"null".to_vec()));
                }
            }
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            let value = autochess::chess_pool::assist_candidate(
                &mut player.player,
                &package,
                &data,
                activity,
                version,
                uid,
                args,
            )?;
            return ShardReply::json(&value);
        }
        if action == "getFriendCharAssistList" {
            let (activity, _) = assist_season(&data, now, args)?;
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            autochess::season::check_entry(&mut player.player, activity)?;
            return Ok(ShardReply::plain(response::auto_chess_get_friend_char_assist_list_body(
                &encode(&args["assistList"])?,
                b"[]",
                dtnext_contract::encode::EMPTY_DELTA,
            )));
        }
        let template_shop = self.resources.template_shop.clone();
        let rooms = self
            .resources
            .autochess_rooms
            .clone()
            .filter(|_| self.store.is_some() || action == "createTeam");
        let wal_usable = self.store.as_ref().is_some_and(ShardStore::wal_usable);
        let battle_id = if action == "startGuideBattle" {
            format!("ac-{uid}-{now}-{:016x}", rand::rngs::OsRng.next_u64())
        } else {
            String::new()
        };
        let mut held = None;
        let phase_now = args["phaseNow"].as_i64().unwrap_or(now);
        use dtnext_store::wal::AppendDurability;
        // 暂离回执会让客户端立即退场。续局、终止和结算也须在回执前固定，
        // 包括未配置联合房间库的单人服务。普通局内操作仍沿用批量刷写。
        let checkpoint = !legacy && (action == "quitGame"
            || action == "socket" && matches!(args["command"].as_str(), Some("pause" | "resume" | "quit" | "leave")));
        let durability = if matches!(action, "createTeam" | "startMatch" | "joinTeam" | "queryMatch" | "getSceneInfo")
            || action == "syncInfo" && args.get("serverAddress").is_some()
            || args["command"] == "changeMode" || checkpoint
            || action == "settleGame" && (!legacy || rooms.is_some())
        {
            AppendDurability::Sync
        } else {
            AppendDurability::Flush
        };
        let other_catalogue = if legacy {
            self.resources.autochess.clone()
        } else {
            self.resources.autochess_season.clone()
        };
        let result =
            self.commit_staged_request(uid, |player, package| {
                if matches!(action, "inviteRefresh" | "inviteReceive" | "inviteProcess" | "inviteSwitch") {
                    let activity = route_activity.ok_or_else(|| RuleError::bad_request("缺少卫戍协议活动 ID"))?;
                    let (room, in_room) = match (rooms.as_ref(), args["fromUid"].as_str()) {
                        (Some(rooms), Some(sender)) if args["canAccept"] != false => {
                            rooms.invite_room(sender, uid, activity, &data, other_catalogue.as_deref(), now, phase_now)?
                        }
                        _ => (None, false),
                    };
                    let result = autochess::invitation::execute(
                        &mut player.player, &data, activity, now, action, args, room.as_deref(), in_room,
                    )?;
                    let bytes = if action == "inviteReceive" {
                        response::invite_send_body(result, dtnext_contract::encode::EMPTY_DELTA)
                    } else {
                        let delta = player.take_delta_part();
                        match action {
                            "inviteRefresh" => response::invite_refresh_list_body(delta.as_bytes()),
                            "inviteProcess" => response::invite_process_body(result, delta.as_bytes()),
                            _ => response::invite_switch_accept_body(result, delta.as_bytes()),
                        }
                    };
                    return Ok(ShardReply::plain(bytes));
                }
                let package =
                    package.ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
                let notices = dtnext_rules::system_push::RequestNotices::capture(&mut player.player);
                let shared = if let Some(rooms) = rooms.as_ref() {
                    rooms.command(&mut held, &mut player.player, package, &data, other_catalogue.as_deref(), uid, now, action, args, wal_usable)?
                } else {
                    if matches!(
                        action,
                        "joinTeam" | "startMatch" | "queryMatch" | "settleLike"
                    ) || (action == "createTeam"
                        && autochess::simulation::cooperative::multi_mode(
                            &data,
                            package,
                            args["activityId"].as_str().unwrap_or_default(),
                            args["modeId"].as_str().unwrap_or_default(),
                            now,
                        ))
                    {
                        return Err(ShardError::unavailable("联合模拟需要可用的卫戍协议状态库"));
                    }
                    None
                };
                let mut value = if let Some(reply) = shared {
                    if action == "socket" {
                        let mut snapshot = reply;
                        if snapshot["left"] == true && !legacy {
                            autochess::season::clear_departed_team(
                                &mut player.player, args["serverId"].as_str().unwrap_or_default(),
                            )?;
                        }
                        snapshot["legacySeason"] = json!(legacy);
                        return ShardReply::json(&snapshot);
                    }
                    reply
                } else {
                    match action {
                        "socket" => {
                            let command = args["command"].as_str().ok_or_else(|| {
                                RuleError::bad_request("缺少卫戍协议 Socket 命令")
                            })?;
                            let mut snapshot = autochess::simulation::socket_command(
                                &mut player.player,
                                package,
                                &data,
                                now,
                                command,
                                args,
                            )?;
                            snapshot["legacySeason"] = json!(legacy);
                            return ShardReply::json(&snapshot);
                        }
                        "createTeam" => {
                            autochess::simulation::create_team(
                                &mut player.player,
                                package,
                                &data,
                                uid,
                                now,
                                args,
                                single_identity(),
                            )?
                        }
                        "getSceneInfo" | "quitGame" | "quitSingleGame" | "multiBattleStart" | "multiBattleFinish"
                        | "settleGame" => autochess::simulation::http_command(
                            &mut player.player,
                            package,
                            &data,
                            now,
                            action,
                            args,
                        )?,
                        "setChessPoolAssist" => {
                            let (activity, version) = assist_season(&data, now, args)?;
                            autochess::season::check_entry(&mut player.player, activity)?;
                            autochess::season::refresh(&mut player.player, package, &data, now)?;
                            autochess::chess_pool::execute(
                                &mut player.player,
                                package,
                                &data,
                                activity,
                                version,
                                action,
                                args,
                            )?
                        }
                        _ => autochess::execute(
                            &mut player.player,
                            package,
                            &data,
                            template_shop.as_deref(),
                            now,
                            action,
                            args,
                            &battle_id,
                        )?,
                    }
                };
                if action == "getGoodList" {
                    return Ok(ShardReply::plain(response::auto_chess_get_good_list_body(
                        &encode(&value["data"])?,
                        value["nextSyncTime"].as_i64().unwrap_or(0),
                    )));
                }
                if action == "syncInfo" {
                    if let (Some(rooms), Some(activity)) = (rooms.as_ref(), args["actId"].as_str())
                    {
                        if let Some(summary) = rooms.sync_team(
                            &mut player.player, uid, activity, &data, now, phase_now,
                            args.get("serverAddress").map(|endpoint| (endpoint, &mut held)),
                        )? {
                            value["battleInfo"] = summary;
                        }
                    }
                } else if matches!(action, "createTeam" | "joinTeam" | "startMatch" | "queryMatch")
                    && (value["result"] == 0 || action == "queryMatch")
                {
                    if let Some(activity) = args["activityId"].as_str() {
                        if value["result"] == 0 && value["team"].is_object() {
                            autochess::season::set_team(&mut player.player, activity, value["team"].clone())?;
                        } else {
                            autochess::season::clear_stale_team(&mut player.player, activity)?;
                        }
                    }
                } else if action == "settleGame" && !legacy && value["result"] == 0 {
                    autochess::shop::sync_permanent_balance(&mut player.player, &data, now)?;
                }
                let delta = if action == "syncInfo" && legacy {
                    let activity = route_activity.ok_or_else(|| RuleError::bad_request("缺少卫戍协议活动 ID"))?;
                    player.take_delta_part_with_forced(&[&["activity", "AUTOCHESS_SEASON", activity], &["autochessSeason"]])
                } else if action == "syncInfo" {
                    player.take_delta_part_with_forced(&[&["autochessPerm"]])
                } else {
                    player.take_delta_part()
                };
                let delta = delta.as_bytes();
                let bytes = match action {
                    "syncInfo" if legacy => response::auto_chess_season_sync_info_body(
                        &encode(&value["changed"])?,
                        &encode(&value["battleInfo"])?,
                        b"[]",
                        delta,
                    ),
                    "syncInfo" => response::auto_chess_sync_info_body(
                        &encode(&value["changed"])?,
                        &encode(&value["diyChanged"])?,
                        &encode(&value["battleInfo"])?,
                        b"[]",
                        delta,
                    ),
                    "createTeam" => response::auto_chess_create_team_body(
                        value["result"].as_i64().unwrap_or(3),
                        &encode(&value["team"])?,
                        b"[]",
                        delta,
                    ),
                    "joinTeam" => response::auto_chess_join_team_body(
                        value["result"].as_i64().unwrap_or(4),
                        &encode(&value["team"])?,
                        b"[]",
                        delta,
                    ),
                    "startMatch" => response::auto_chess_start_match_body(
                        value["result"].as_i64().unwrap_or(3),
                        b"[]",
                        delta,
                    ),
                    "queryMatch" => response::auto_chess_query_match_body(
                        value["result"].as_i64().unwrap_or(2),
                        &encode(&value["team"])?,
                        b"[]",
                        delta,
                    ),
                    "getSceneInfo" => response::auto_chess_get_scene_info_body(
                        value["result"].as_i64().unwrap_or(6),
                        &encode(&value["sceneId"])?,
                        &encode(&value["address"])?,
                        &encode(&value["token"])?,
                        b"[]",
                        delta,
                    ),
                    "quitGame" => response::auto_chess_quit_game_body(
                        value["result"].as_i64().unwrap_or(6),
                        &encode(&value["battleInfo"])?,
                        b"[]",
                        delta,
                    ),
                    "quitSingleGame" => response::auto_chess_quit_single_game_body(
                        value["result"].as_i64().unwrap_or(1),
                        &encode(&value["battleInfo"])?,
                        b"[]",
                        delta,
                    ),
                    "report" => response::auto_chess_season_report_body(b"[]", delta),
                    "multiBattleStart" => response::auto_chess_multi_battle_start_body(
                        value["result"].as_i64().unwrap_or(1),
                        &encode(&value["battleId"])?,
                        b"[]",
                        delta,
                    ),
                    "multiBattleFinish" => response::auto_chess_multi_battle_finish_body(
                        value["result"].as_i64().unwrap_or(1),
                        value["apFailReturn"].as_i64().unwrap_or(0),
                        &encode(&value["itemReturn"])?,
                        &encode(&value["rewards"])?,
                        &encode(&value["unusualRewards"])?,
                        &encode(&value["overrideRewards"])?,
                        &encode(&value["additionalRewards"])?,
                        &encode(&value["diamondMaterialRewards"])?,
                        &encode(&value["furnitureRewards"])?,
                        b"[]",
                        delta,
                    ),
                    "settleGame" => response::auto_chess_settle_game_body(
                        value["result"].as_i64().unwrap_or(6),
                        &encode(&value["gameSettleData"])?,
                        b"[]",
                        delta,
                    ),
                    "settleLike" => response::auto_chess_settle_like_body(b"[]", delta),
                    "setChessPoolDeploy" => {
                        response::auto_chess_set_chess_pool_deploy_body(b"[]", delta)
                    }
                    "setChessPoolDiyChar" => {
                        response::auto_chess_set_chess_pool_diy_char_body(b"[]", delta)
                    }
                    "setChessPoolAssist" => {
                        response::auto_chess_set_chess_pool_assist_body(b"[]", delta)
                    }
                    "removeChessPoolChar" => {
                        response::auto_chess_remove_chess_pool_char_body(b"[]", delta)
                    }
                    "chooseSkin" => response::auto_chess_choose_skin_body(b"[]", delta),
                    "chooseSkinVoice" => response::auto_chess_choose_skin_voice_body(b"[]", delta),
                    "buyGood" => response::auto_chess_buy_good_body(
                        &encode(&value["itemList"])?,
                        b"[]",
                        delta,
                    ),
                    "recvAccumulativePrize" => response::auto_chess_recv_accumulative_prize_body(
                        &encode(&value["itemList"])?,
                        b"[]",
                        delta,
                    ),
                    "startGuideBattle" => response::auto_chess_start_guide_battle_body(
                        value["result"].as_i64().unwrap_or(1),
                        &encode(&value["battleId"])?,
                        b"[]",
                        delta,
                    ),
                    "finishGuideBattle" => response::auto_chess_finish_guide_battle_body(
                        value["result"].as_i64().unwrap_or(1),
                        value["apFailReturn"].as_i64().unwrap_or(0),
                        &encode(&value["itemReturn"])?,
                        &encode(&value["rewards"])?,
                        &encode(&value["unusualRewards"])?,
                        &encode(&value["overrideRewards"])?,
                        &encode(&value["additionalRewards"])?,
                        &encode(&value["diamondMaterialRewards"])?,
                        &encode(&value["furnitureRewards"])?,
                        b"[]",
                        delta,
                    ),
                    _ => return Err(RuleError::bad_request("无效的卫戍协议命令").into()),
                };
                let messages = notices.take(&mut player.player)?;
                let bytes = if messages.is_empty() {
                    bytes
                } else {
                    crate::response_push::attach(&bytes, messages, true)?
                };
                Ok(ShardReply::plain(bytes))
            }, |worker, staged, mut reply| {
                if matches!(action, "buyGood" | "recvAccumulativePrize" | "settleGame"
                    | "multiBattleFinish" | "finishGuideBattle")
                {
                    worker.attach_reward_notices(uid, staged, now, &mut reply)?;
                }
                worker.append_player_result_durable(uid, now, persist::OP_AUTOCHESS, staged, durability)?;
                Ok(reply)
            });
        if let (Some(guard), Some(rooms)) = (held, rooms.as_ref()) {
            // WAL 末帧结果不确定时保留待提交记录，待重启校验后再决定发布或丢弃。
            if self.store.as_ref().is_some_and(ShardStore::wal_usable) {
                let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
                rooms.finish_room_commit(uid, &mut player.player, Some(guard))?;
            }
        }
        if result.is_ok() && matches!(action, "createTeam" | "joinTeam" | "startMatch" | "queryMatch"
            | "getSceneInfo" | "multiBattleStart" | "multiBattleFinish" | "syncInfo") {
            if let Some(rooms) = rooms.as_ref() { rooms.observe_http(uid); }
        }
        result
    }
}
