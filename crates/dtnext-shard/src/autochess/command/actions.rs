use super::*;

impl<'a> Command<'a> {
    pub(super) fn execute(
        &self,
        player: &mut PlayerWorker,
        package: Option<&Package>,
        held: &mut Option<RoomLock<'a>>,
    ) -> ShardResult<(ShardReply, Vec<Value>)> {
        if matches!(
            self.action,
            "inviteRefresh" | "inviteReceive" | "inviteProcess" | "inviteSwitch"
        ) {
            return Ok((self.invitation(player)?, Vec::new()));
        }
        let package = package.ok_or_else(|| ShardError::unavailable("卫戍协议内容包不可用"))?;
        let notices = dtnext_rules::system_push::RequestNotices::capture(&mut player.player);
        let shared = self.shared_action(&mut player.player, package, held)?;
        if self.action == "socket" {
            let snapshot = self.socket(&mut player.player, package, shared)?;
            return Ok((ShardReply::json(&snapshot)?, Vec::new()));
        }
        let mut value = match shared {
            Some(value) => value,
            None => self.local_action(&mut player.player, package)?,
        };
        if self.action == "getGoodList" {
            return Ok((
                ShardReply::plain(response::auto_chess_get_good_list_body(
                    &encode(&value["data"])?,
                    required_i64(&value, self.action, "nextSyncTime")?,
                )),
                Vec::new(),
            ));
        }

        self.sync_result(&mut player.player, &mut value, held)?;
        let delta = if self.action == "syncInfo" && self.legacy {
            let activity = self.activity()?;
            player.take_delta_part_with_forced(&[
                &["activity", "AUTOCHESS_SEASON", activity],
                &["autochessSeason"],
            ])
        } else if self.action == "syncInfo" {
            player.take_delta_part_with_forced(&[&["autochessPerm"]])
        } else {
            player.take_delta_part()
        };
        let bytes = command_body(self.action, self.legacy, &value, delta.as_bytes())?;
        Ok((ShardReply::plain(bytes), notices.take(&mut player.player)?))
    }

    fn invitation(&self, player: &mut PlayerWorker) -> ShardResult {
        let activity = self.activity()?;
        let (room, in_room) = match (self.rooms, self.args["fromUid"].as_str()) {
            (Some(rooms), Some(sender)) if self.args["canAccept"] != false => rooms.invite_room(
                sender,
                self.uid,
                activity,
                self.data,
                self.other_catalogue,
                self.now,
                self.phase_now,
            )?,
            _ => (None, false),
        };
        let result = autochess::invitation::execute(
            &mut player.player,
            self.data,
            activity,
            self.now,
            self.action,
            self.args,
            room.as_deref(),
            in_room,
        )?;
        let bytes = if self.action == "inviteReceive" {
            response::invite_send_body(result, dtnext_contract::encode::EMPTY_DELTA)
        } else {
            let delta = player.take_delta_part();
            match self.action {
                "inviteRefresh" => response::invite_refresh_list_body(delta.as_bytes()),
                "inviteProcess" => response::invite_process_body(result, delta.as_bytes()),
                _ => response::invite_switch_accept_body(result, delta.as_bytes()),
            }
        };
        Ok(ShardReply::plain(bytes))
    }

    fn shared_action(
        &self,
        state: &mut PlayerState,
        package: &Package,
        held: &mut Option<RoomLock<'a>>,
    ) -> ShardResult<Option<Value>> {
        if let Some(rooms) = self.rooms {
            return rooms.command(
                held,
                state,
                package,
                self.data,
                self.other_catalogue,
                self.uid,
                self.now,
                self.action,
                self.args,
                self.wal_usable,
            );
        }
        if matches!(
            self.action,
            "joinTeam" | "startMatch" | "queryMatch" | "settleLike"
        ) || (self.action == "createTeam"
            && autochess::simulation::cooperative::multi_mode(
                self.data,
                package,
                self.args["activityId"].as_str().unwrap_or_default(),
                self.args["modeId"].as_str().unwrap_or_default(),
                self.now,
            ))
        {
            return Err(ShardError::unavailable("联合模拟需要可用的卫戍协议状态库"));
        }
        Ok(None)
    }

    fn socket(
        &self,
        state: &mut PlayerState,
        package: &Package,
        shared: Option<Value>,
    ) -> ShardResult<Value> {
        let mut snapshot = if let Some(snapshot) = shared {
            if snapshot["left"] == true && !self.legacy {
                autochess::season::clear_departed_team(
                    state,
                    self.args["serverId"].as_str().unwrap_or_default(),
                )?;
            }

            snapshot
        } else {
            let command = self.args["command"]
                .as_str()
                .ok_or_else(|| RuleError::bad_request("缺少卫戍协议 Socket 命令"))?;
            autochess::simulation::socket_command(
                state, package, self.data, self.now, command, self.args,
            )?
        };
        snapshot["legacySeason"] = json!(self.legacy);
        Ok(snapshot)
    }

    fn local_action(&self, state: &mut PlayerState, package: &Package) -> ShardResult<Value> {
        let result = match self.action {
            "createTeam" => autochess::simulation::create_team(
                state,
                package,
                self.data,
                self.uid,
                self.now,
                self.args,
                single_identity(),
            )?,
            "getSceneInfo" | "quitGame" | "quitSingleGame" | "multiBattleStart"
            | "multiBattleFinish" | "settleGame" => autochess::simulation::http_command(
                state,
                package,
                self.data,
                self.now,
                self.action,
                self.args,
            )?,
            "setChessPoolAssist" => {
                let (activity, version) = assist_season(self.data, self.now, self.args)?;
                autochess::season::check_entry(state, activity)?;
                autochess::season::refresh(state, package, self.data, self.now)?;
                autochess::chess_pool::execute(
                    state,
                    package,
                    self.data,
                    activity,
                    version,
                    self.action,
                    self.args,
                )?
            }
            _ => autochess::execute(
                state,
                package,
                self.data,
                Some(self.template_shop),
                self.now,
                self.action,
                self.args,
                &self.battle_id,
            )?,
        };
        Ok(result)
    }

    fn sync_result(
        &self,
        state: &mut PlayerState,
        value: &mut Value,
        held: &mut Option<RoomLock<'a>>,
    ) -> ShardResult<()> {
        if self.action == "syncInfo" {
            if let (Some(rooms), Some(activity)) = (self.rooms, self.args["actId"].as_str()) {
                if let Some(summary) = rooms.sync_team(
                    state,
                    self.uid,
                    activity,
                    self.data,
                    self.now,
                    self.phase_now,
                    self.args
                        .get("serverAddress")
                        .map(|endpoint| (endpoint, held)),
                )? {
                    value["battleInfo"] = summary;
                }
            }
        } else if matches!(
            self.action,
            "createTeam" | "joinTeam" | "startMatch" | "queryMatch"
        ) && (value["result"] == 0 || self.action == "queryMatch")
        {
            if let Some(activity) = self.args["activityId"].as_str() {
                if value["result"] == 0 && value["team"].is_object() {
                    autochess::season::set_team(state, activity, value["team"].clone())?;
                } else {
                    autochess::season::clear_stale_team(state, activity)?;
                }
            }
        } else if self.action == "settleGame" && !self.legacy && value["result"] == 0 {
            autochess::shop::sync_permanent_balance(state, self.data, self.now)?;
        }
        Ok(())
    }
}
