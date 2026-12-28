use serde_json::to_vec as encode;
use rand::RngCore;
use serde_json::{json, Value};

use super::*;
use crate::reply::required_i64;
use dtnext_rules::autochess::{self, data::is_legacy_activity};

pub(super) mod rooms;

mod command;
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
            if let Some(preview) = self.edit_stronghold_round(uid, now, phase_now, edit, request_id)? {
                return Ok(preview);
            }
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
            if persistent && !co_op && !room_unavailable {
                if let (Some(data), Some(package)) = (data.as_deref(), package.as_deref()) {
                    if let Some((activity, version)) = data.active_version(now) {
                        if let Ok(values) = autochess::simulation::solo_coin_preview::preparation_values(
                            player, package, data, uid, activity, now,
                        ) {
                            view["roundEditor"] = json!({
                                "activity": activity, "version": version, "round": values.round,
                                "revision": values.revision, "coin": values.coin, "hp": values.hp,
                                "maxHp": values.max_hp, "lineup": values.lineup,
                                "editor": values.editor,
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
        let applied = self.request(uid, now, persist::OP_OPERATOR_STRONGHOLD_SAVE).commit_action(|staged, _| {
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
        self.request(uid, now, persist::OP_AUTOCHESS).commit_package("卫戍协议内容包不可用", |player, package| {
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
        for catalogue in catalogues {
            self.request(uid, now, persist::OP_AUTOCHESS).commit_refresh("refresh_autochess", catalogue, |player, data| {
                let version = if data.is_legacy() { data.reward_version(now) } else { data.active_version(now) };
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
}

fn command_body(action: &str, legacy: bool, value: &Value, delta: &[u8]) -> ShardResult<Vec<u8>> {
    let result = || required_i64(value, action, "result");
    Ok(match action {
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
            result()?, &encode(&value["team"])?, b"[]", delta,
        ),
        "joinTeam" => response::auto_chess_join_team_body(
            result()?, &encode(&value["team"])?, b"[]", delta,
        ),
        "startMatch" => response::auto_chess_start_match_body(result()?, b"[]", delta),
        "queryMatch" => response::auto_chess_query_match_body(
            result()?, &encode(&value["team"])?, b"[]", delta,
        ),
        "getSceneInfo" => response::auto_chess_get_scene_info_body(
            result()?,
            &encode(&value["sceneId"])?,
            &encode(&value["address"])?,
            &encode(&value["token"])?,
            b"[]",
            delta,
        ),
        "quitGame" => response::auto_chess_quit_game_body(
            result()?, &encode(&value["battleInfo"])?, b"[]", delta,
        ),
        "quitSingleGame" => response::auto_chess_quit_single_game_body(
            result()?, &encode(&value["battleInfo"])?, b"[]", delta,
        ),
        "report" => response::auto_chess_season_report_body(b"[]", delta),
        "multiBattleStart" => response::auto_chess_multi_battle_start_body(
            result()?, &encode(&value["battleId"])?, b"[]", delta,
        ),
        "multiBattleFinish" | "finishGuideBattle" => {
            let finish = if action == "multiBattleFinish" {
                response::auto_chess_multi_battle_finish_body
            } else {
                response::auto_chess_finish_guide_battle_body
            };
            finish(
                result()?,
                required_i64(value, action, "apFailReturn")?,
                &encode(&value["itemReturn"])?,
                &encode(&value["rewards"])?,
                &encode(&value["unusualRewards"])?,
                &encode(&value["overrideRewards"])?,
                &encode(&value["additionalRewards"])?,
                &encode(&value["diamondMaterialRewards"])?,
                &encode(&value["furnitureRewards"])?,
                b"[]",
                delta,
            )
        }
        "settleGame" => response::auto_chess_settle_game_body(
            result()?, &encode(&value["gameSettleData"])?, b"[]", delta,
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
            result()?, &encode(&value["battleId"])?, b"[]", delta,
        ),
        _ => return Err(RuleError::bad_request("无效的卫戍协议命令").into()),
    })
}
