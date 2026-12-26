use super::*;

impl ShardWorker {
    pub(super) fn departed_team(
        &mut self,
        uid: &str,
        now: i64,
        args: &Value,
    ) -> ShardResult<Option<Value>> {
        if args["teamTick"] != true || args["command"] != "tick" {
            return Ok(None);
        }
        let Some(rooms) = self.resources.autochess_rooms.as_ref() else {
            return Ok(None);
        };
        let id = args["serverId"].as_str().unwrap_or_default();
        let Some(left) = rooms.team_departure(uid, id, now)? else {
            return Ok(None);
        };
        self.commit_user_request_checked(uid, now, persist::OP_AUTOCHESS, |player, _| {
            autochess::season::clear_departed_team(&mut player.player, id)?;
            Ok(())
        })?;
        Ok(Some(left))
    }

    pub(super) fn legacy_socket(&mut self, uid: &str, args: &Value) -> ShardResult<bool> {
        let room_activity = match self.resources.autochess_rooms.as_ref() {
            Some(rooms) => {
                rooms.socket_activity(uid, args["serverId"].as_str().unwrap_or_default())?
            }
            None => None,
        };
        let activity = if let Some(activity) = room_activity {
            activity
        } else {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            autochess::simulation::socket_activity(&mut player.player, args)?
        };
        Ok(is_legacy_activity(&activity))
    }

    pub(super) fn assist_query(
        &mut self,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
        data: &AutoChessData,
    ) -> ShardResult {
        let (activity, version) = assist_season(data, now, args)?;
        if action == "getFriendCharAssistList" {
            let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
            autochess::season::check_entry(&mut player.player, activity)?;
            return Ok(ShardReply::plain(
                response::auto_chess_get_friend_char_assist_list_body(
                    &encode(&args["assistList"])?,
                    b"[]",
                    dtnext_contract::encode::EMPTY_DELTA,
                ),
            ));
        }
        let package = self
            .resources
            .package
            .clone()
            .ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
        if action == "systemAssistCandidate" {
            let value = autochess::chess_pool::system_assist_candidate(
                &package, data, activity, version, args,
            )?;
            return ShardReply::json(&value);
        }
        if !self.known_player(uid).map_err(anyhow_to_shard)? {
            return Ok(ShardReply::plain(b"null".to_vec()));
        }
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let value = autochess::chess_pool::assist_candidate(
            &mut player.player,
            &package,
            data,
            activity,
            version,
            uid,
            args,
        )?;
        ShardReply::json(&value)
    }
}
