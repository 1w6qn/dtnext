use super::*;

type PublishedFrame = Option<(u8, i32)>;

impl RoomCommand<'_, '_> {
    pub(super) fn play(
        mut self,
        action: &str,
        mut room: Option<Room>,
        player_wal_usable: bool,
    ) -> Reply {
        let Self {
            uid,
            args,
            activity,
            data,
            now,
            ..
        } = self;
        let Some(room) = room.as_mut() else {
            return Ok(None);
        };
        if action != "socket" && room.activity() != activity {
            return Ok(None);
        }
        let previous = members(room);
        let before = room.revision();

        let (value, published_frame) = if action == "socket" {
            self.socket(room)?
        } else {
            (self.http(room, action)?, None)
        };
        if room.revision() != before {
            let leaving = !data.is_legacy() && args["command"] == "leave" && value["left"] == true;
            if leaving && !player_wal_usable {
                return Err(ShardError::unavailable(
                    "离开卫戍协议联合队伍需要可用的玩家日志",
                ));
            }
            if matches!(action, "settleGame" | "getSceneInfo")
                || args["command"] == "changeMode"
                || leaving
            {
                self.stage(room, &previous)?;
                return Ok(Some(value));
            }
            self.journal.write(room, &previous, now)?;
        }
        if action == "socket"
            && matches!(string(args, "command"), "connect" | "loadingReady")
            && value["left"] != true
            && value["phaseExpired"] != true
        {
            self.journal
                .observe_join(room, uid, string(args, "command"), string(args, "serverId"));
        }

        self.publish_frame(room, published_frame);
        Ok(Some(value))
    }

    fn socket(&mut self, room: &mut Room) -> Result<(Value, PublishedFrame), ShardError> {
        let args = self.args;
        let data = self.data;
        let uid = self.uid;
        let now = self.now;
        let command = string(args, "command");
        let round = room.active_boss_round();
        let actual = args["frameRound"]
            .as_u64()
            .and_then(|round| u8::try_from(round).ok());
        let mut captured = args.clone();
        if command == "bossActions" {
            // 终局只交由房间核对已受理的原帧，不能恢复活动帧游标。
            let expected = round.or_else(|| room.finished_boss_round());
            if actual != expected || expected.is_none() {
                return Err(RuleError::bad_request("卫戍协议领袖战回合不匹配").into());
            }
            // 重连超时扣血可先于下一次发布推进规则帧，未发布的同帧仍可接收动作。
            let pending = self
                .frames
                .get(room.id())
                .filter(|(frame_round, _)| Some(*frame_round) == round)
                .map_or(0, |(_, step)| step.saturating_add(1))
                .max(room.saved_boss_step().unwrap_or_default());
            captured["step"] = json!(captured["step"]
                .as_i64()
                .unwrap_or(0)
                .max(i64::from(pending)));
        }
        let frame = round.filter(|_| command == "tick" && actual == round).zip(
            args["frameSequence"]
                .as_u64()
                .and_then(|step| i32::try_from(step).ok()),
        );
        let mut result = if let Some((_, sequence)) = frame {
            room.boss_frame(data, uid, args, sequence, now)?
        } else {
            room.socket(self.state, self.package, data, uid, now, command, &captured)?
        };
        if let Some(chats) = args["chatSince"]
            .as_u64()
            .and_then(|rev| room.chats_after(rev))
        {
            result["chats"] = chats;
        }

        Ok((result, frame))
    }

    fn http(&mut self, room: &mut Room, action: &str) -> Result<Value, ShardError> {
        let state = &mut *self.state;
        let Self {
            uid,
            args,
            activity,
            package,
            data,
            now,
            business_now,
            ..
        } = *self;
        Ok(match action {
            "getSceneInfo" => {
                let scene = room.scene(
                    data,
                    uid,
                    string(args, "gameId"),
                    string(args, "serverAddress"),
                )?;
                if scene["result"] == 0 {
                    season::set_team(state, activity, room.team(uid)?)?;
                }
                scene
            }
            "quitGame" => {
                if room.scene_id() != string(args, "gameId") {
                    json!({"result":6, "battleInfo":room.summary(uid)?})
                } else {
                    room.quit(uid, data, now, business_now)?;
                    json!({"result":0, "battleInfo":room.summary(uid)?})
                }
            }
            "multiBattleStart" | "multiBattleFinish" => {
                room.battle_http(state, uid, action, args)?
            }
            "settleGame" => {
                if args["quitBattle"] == true {
                    room.quit(uid, data, now, business_now)?;
                }
                let value = room.settle_player(state, package, data, uid, business_now)?;
                if value["result"] == 0 {
                    room.acknowledge_settlement(uid)?;
                }
                value
            }
            _ => unreachable!("room endpoints filtered"),
        })
    }

    fn publish_frame(&mut self, room: &Room, published_frame: PublishedFrame) {
        let frames = &mut self.frames;
        // 扣血和终局可能需要落盘，提交失败时不能提前推进已发布帧号。
        if room.active_boss_round().is_none() {
            frames.remove(room.id());
        } else if let Some((active, sequence)) = published_frame {
            let mark = frames
                .entry(room.id().to_owned())
                .or_insert((active, sequence));
            if mark.0 == active {
                mark.1 = mark.1.max(sequence);
            } else {
                *mark = (active, sequence);
            }
        }
    }
}
