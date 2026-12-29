mod battle;
mod preparation;
mod team;

use super::*;
use battle::BattleOutcome;

#[derive(Clone, Copy)]
struct Action<'a> {
    index: usize,
    name: &'a str,
    args: &'a Value,
    time: RunTime,
}

impl Action<'_> {
    fn requires_current_phase(self) -> bool {
        !matches!(
            self.name,
            "connect"
                | "backTeam"
                | "tick"
                | "chat"
                | "observe"
                | "cancelObserve"
                | "leave"
                | "quit"
        )
    }
}

fn invalid_action() -> RuleError {
    RuleError::bad_request("当前卫戍协议联合相位不接受该操作")
}

impl Room {
    pub fn socket(
        &mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
    ) -> RuleResult<Value> {
        let index = self.index(uid)?;
        let team = self.token_scope(index, args)?;
        if team {
            self.prepare_team_action(index, package, data, action, args)?;
        }
        let time = RunTime::socket(args, now);
        let before_sync = self.revision;
        self.sync(package, data, now, time.business)?;
        if self.disbanded {
            return Ok(json!({"left":true}));
        }
        // 预览超时或最后一人确认都可能触发排位，不能跨相位复用旧席号。
        let index = self.index(uid)?;
        let observer = observation(args);
        let current_view = |room: &Self| room.view_observing(index, team, data, observer);
        let request = Action {
            index,
            name: action,
            args,
            time,
        };
        // 截止时先提交超时结果。策略和共享机变即使相位不变，也可能已经轮到下一席。
        if self.revision != before_sync
            && self.template().is_regulation()
            && request.requires_current_phase()
        {
            let mut view = self.view_with_merges(index, team, data, observer);
            if !team {
                view["phaseExpired"] = json!(true);
            }
            return Ok(view);
        }

        let mut report_key = None;
        if !team && !data.is_legacy() {
            request.check_observer(observer)?;
            // 只比较战报本身。重连可切换观战视角，聊天游标和连接时间也会改变。
            if request.is_battle_report() {
                let key = battle_report_key(args)?;
                let seat = &self.seats[index];
                let last = if action == "selfBattleFinish" {
                    &seat.last_self_report
                } else {
                    &seat.last_help_report
                };
                if last.as_ref() == Some(&key) {
                    return Ok(current_view(self));
                }
                report_key = Some(key);
            }
            if self.is_boss_replay(request) {
                return Ok(current_view(self));
            }
        }

        Self::refresh_equipment_stock(&mut self.seats, index);
        let season = self.template().season(data)?;
        if !team {
            self.prepare_scene_action(data, season, request);
            if data.is_legacy()
                && self.activity() == "act2autochess"
                && args["fromRejoin"] == true
                && request.is_battle_report()
            {
                if self.recover_scene(index, data, time, action, args)? {
                    self.changed();
                }
                return Ok(current_view(self));
            }
        }

        let mut notice = None;
        match (team, action, self.phase) {
            (false, "connect", _) => return self.connect_scene(index, data, time),
            (true, "backTeam" | "connect", _) | (_, "tick", _) => {
                return Ok(self.view_with_merges(index, team, data, observer));
            }
            (true, "leave", phase) if phase.is_lobby() => {
                if matches!(phase, RoomPhase::Building | RoomPhase::Matching) {
                    self.remove_lobby_member(uid, now)?;
                } else {
                    self.disbanded = true;
                }
                self.changed();
                return Ok(json!({"left": true}));
            }
            (false, "quit", phase) if !phase.is_lobby() => {
                // quit 已在实际退场时推进修订号，终局重试只读取结果。
                self.quit(uid, data, now, time.business)?;
                return Ok(current_view(self));
            }
            (_, "chat", _) => self.send_chat(uid, args)?,
            (false, "observe" | "cancelObserve", _) => {
                // 观战视角仅由当前连接保存。
                let observer = if action == "observe" {
                    args["index"].as_u64().map(|value| value as usize)
                } else {
                    None
                };
                return Ok(self.view_observing(index, team, data, observer));
            }
            (true, _, _) => self.team_action(state, package, data, season, uid, request)?,
            (false, _, RoomPhase::Battle | RoomPhase::HelpBattle) => {
                match self.battle_action(data, season, request, report_key)? {
                    BattleOutcome::Ignored => return Ok(current_view(self)),
                    BattleOutcome::Applied(result) => notice = result,
                }
            }
            (false, _, _) => notice = self.preparation_action(package, data, season, request)?,
        }
        self.changed();
        let mut view = self.view_with_merges(self.index(uid)?, team, data, observer);
        attach_scene_notice(&mut view, data, notice);
        Ok(view)
    }

    fn connect_scene(
        &mut self,
        index: usize,
        data: &AutoChessData,
        time: RunTime,
    ) -> RuleResult<Value> {
        if self.phase == RoomPhase::Battle {
            if let Some(boss) = &mut self.boss {
                let step = boss.elapsed_step(self.boss_started_at, time.phase);
                if boss.timeout(step)? || boss.finished() {
                    if boss.finished() {
                        self.finish_boss(data, time)?;
                    }
                    self.changed();
                }
            }
        }
        // 仅在新连接上为阵亡席选择视角，避免普通轮询撤销玩家主动取消观战的决定。
        let seat = &self.seats[index];
        let observer = if self.phase != RoomPhase::Finished
            && !data.is_legacy()
            && !seat.settled
            && !seat.alive()
            && seat.run.game_code == 2
        {
            self.seats.iter().position(Seat::alive)
        } else {
            None
        };
        let mut view = self.view_observing(index, false, data, observer);
        if self.phase == RoomPhase::Battle {
            if let Some(boss) = &self.boss {
                view["boss"]["elapsedStep"] =
                    json!(boss.elapsed_step(self.boss_started_at, time.phase));
            }
        }
        Ok(view)
    }

    fn send_chat(&mut self, uid: &str, args: &Value) -> RuleResult {
        let group = text(args, "emojiGroup");
        let emoji = text(args, "emojiId");
        if group.is_empty() || group.len() > 64 || emoji.is_empty() || emoji.len() > 64 {
            return Err(RuleError::bad_request("无效的卫戍协议表情"));
        }
        if self.chats.len() == CHAT_HISTORY_LIMIT {
            self.chats.pop_front();
        }
        self.chats.push_back(Chat {
            revision: self.revision.saturating_add(1),
            uid: uid.to_owned(),
            group: group.to_owned(),
            emoji: emoji.to_owned(),
        });
        Ok(())
    }

    fn view_with_merges(
        &mut self,
        index: usize,
        team: bool,
        data: &AutoChessData,
        observer: Option<usize>,
    ) -> Value {
        let mut view = self.view_observing(index, team, data, observer);
        let merges = self
            .seats
            .iter_mut()
            .enumerate()
            .flat_map(|(seat, player)| {
                player
                    .run
                    .economy
                    .take_character_merges()
                    .into_iter()
                    .map(move |merge| (seat as u8, merge))
            });
        attach_golden_char_broadcasts(&mut view, data, merges);
        view
    }
}
