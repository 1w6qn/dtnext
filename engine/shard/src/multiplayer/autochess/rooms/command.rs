use super::*;

mod matching;
mod play;
mod team;

type Reply = Result<Option<Value>, ShardError>;

struct RoomCommand<'journal, 'request> {
    journal: &'journal RoomJournal,
    held: &'request mut Option<RoomLock<'journal>>,
    frames: RoomLock<'journal>,
    state: &'request mut PlayerState,
    package: &'request Package,
    data: &'request AutoChessData,
    uid: &'request str,
    activity: &'request str,
    args: &'request Value,
    now: i64,
    business_now: i64,
}

impl RoomJournal {
    pub(in super::super) fn command<'a>(
        &'a self,
        held: &mut Option<RoomLock<'a>>,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        other_catalogue: Option<&AutoChessData>,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
        player_wal_usable: bool,
    ) -> Result<Option<Value>, ShardError> {
        let edits_pool = matches!(
            action,
            "setChessPoolDeploy" | "setChessPoolDiyChar" | "removeChessPoolChar" | "setChessPoolAssist"
        );
        if !edits_pool && !matches!(
            action,
            "createTeam"
                | "joinTeam"
                | "startMatch"
                | "queryMatch"
                | "socket"
                | "getSceneInfo"
                | "quitGame"
                | "multiBattleStart"
                | "multiBattleFinish"
                | "settleGame"
                | "settleLike"
        ) {
            return Ok(None);
        }
        let activity = args
            .get("activityId")
            .or_else(|| args.get("actId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        // 阶段计时随网关推进，赛季、解锁与内容有效性仍按业务时间判断。
        let business_now = args["businessNow"].as_i64().unwrap_or(now);
        let now = args["phaseNow"].as_i64().unwrap_or(now);
        let frames = self.lock()?;
        if action == "createTeam" && !player_wal_usable {
            let active = self
                .member_room(uid)?
                .is_some_and(|room| !room.is_expired(now) && !room.is_disbanded());
            if active
                || cooperative::multi_mode(
                    data,
                    package,
                    activity,
                    string(args, "modeId"),
                    business_now,
                )
            {
                return Err(ShardError::unavailable(
                    "切换卫戍协议联合队伍需要可用的玩家日志",
                ));
            }
            return Ok(None);
        }
        if !player_wal_usable
            && (matches!(action, "joinTeam" | "startMatch" | "queryMatch")
                || args["command"] == "changeMode"
                || matches!(action, "settleGame" | "getSceneInfo")
                    && self.member_room(uid)?.is_some())
        {
            return Err(ShardError::unavailable(
                "卫戍协议联合房间提交需要可用的玩家日志",
            ));
        }
        // Socket 先核对服务实例，再清理对应大厅并返回离队原因。
        let catalogues = [Some(data), other_catalogue];
        let mut room = if action == "socket" {
            self.active(uid, None, [], now, business_now)?
        } else {
            self.active(
                uid,
                Some(state),
                catalogues.into_iter().flatten(),
                now,
                business_now,
            )?
        };
        if edits_pool {
            // 席位在入队时已经截取编队。先通过 active 清理失效房间和已结算席位。
            if let (Some(room), Some((active, _))) = (room, data.active_version(business_now)) {
                if room.activity() == active {
                    return Err(RuleError::bad_request("请先离开联合队伍再调整卫戍棋池").into());
                }
            }
            return Ok(None);
        }
        if action == "socket" {
            let server_id = string(args, "serverId");
            room = room.filter(|room| room.id() == server_id || room.scene_id() == server_id);
            if let Some(stale) = room.take_if(|room| room.release_stale_lobby(data, business_now)) {
                self.write(&stale, &members(&stale), now)?;
                if args["command"] == "connect" {
                    return Err(RuleError::bad_request("卫戍协议队伍所需内容版本不可用").into());
                }
                return Ok(Some(json!({"left":true, "kickReason":0})));
            }
        }

        let request = RoomCommand {
            journal: self,
            held,
            frames,
            state,
            package,
            data,
            uid,
            activity,
            args,
            now,
            business_now,
        };
        match action {
            "settleLike" => request.like(),
            "createTeam" => request.create(room),
            "joinTeam" => request.join(room),
            "startMatch" => request.start_match(room, catalogues),
            "queryMatch" => request.query_match(room),
            _ => request.play(action, room, player_wal_usable),
        }
    }
}

impl RoomCommand<'_, '_> {
    fn stage(self, room: &Room, previous: &[String]) -> Result<(), ShardError> {
        self.journal.prepare_room(
            self.uid,
            self.state,
            room,
            previous,
            self.now,
            self.frames,
            self.held,
        )
    }

    fn like(self) -> Reply {
        let Self {
            journal,
            state,
            uid,
            activity,
            args,
            now,
            ..
        } = self;
        let target = string(args, "uid");
        let recent = state
            .get(&["dnExt", "autochess", "settlements", activity])
            .unwrap_or_default();
        let scene_id = string(&recent, "gameId");
        let is_teammate = recent
            .pointer("/response/gameSettleData/teamInfo")
            .and_then(Value::as_array)
            .is_some_and(|members| members.iter().any(|member| member["uid"] == target));
        if recent["roomId"].as_str().is_none() || target == uid || !is_teammate {
            return Err(RuleError::bad_request("只能为本局的其他同盟成员点赞").into());
        }
        let key = format!("like:{scene_id}:{uid}:{target}");
        if journal
            .store
            .aux_get(&key)
            .map_err(anyhow_to_shard)?
            .is_none()
        {
            journal
                .store
                .aux_set_durable(&key, &now.to_le_bytes())
                .map_err(anyhow_to_shard)?;
        }

        Ok(Some(json!({})))
    }
}
