use super::*;
use crate::multiplayer::autochess::data::ACTIVITY_ID;

impl Room {
    pub(super) fn prepare_team_action(
        &mut self,
        index: usize,
        package: &Package,
        data: &AutoChessData,
        action: &str,
        args: &Value,
    ) -> RuleResult {
        if matches!(self.phase, RoomPhase::Building | RoomPhase::Matching) && action == "connect" {
            // 显式 null 表示此连接没有登录观测，不能沿用上次验证结果。
            if let Some(raw) = args.get("releaseHint") {
                let hint = ReleaseHint::read(raw);
                if self.seats[index].release_hint != hint {
                    self.seats[index].release_hint = hint;
                    self.changed();
                }
            }
        }
        if action == "diyChooseReady" && self.phase == RoomPhase::Diy {
            self.preflight(package, data)?;
        }
        Ok(())
    }

    pub(super) fn team_action(
        &mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
        uid: &str,
        request: Action<'_>,
    ) -> RuleResult {
        let Action {
            index,
            name,
            args,
            time,
        } = request;
        let now = time.phase;
        let owner = self.owner_uid == uid;
        match (name, self.phase) {
            ("kick", RoomPhase::Building) if owner && text(args, "uid") != uid => {
                self.remove_lobby_member(text(args, "uid"), now)?;
            }
            ("readyInRoom", RoomPhase::Building) => {
                self.ready_in_room(package, data, request, owner)?;
            }
            ("changeMatchOption", RoomPhase::Building) if owner => {
                self.match_range = u8::try_from(int(args, "option"))
                    .ok()
                    .filter(|range| *range <= 1)
                    .or_bad_request("无效的卫戍协议搜寻范围")?;
            }
            ("changeMatchFlag", RoomPhase::Building) if owner => {
                self.match_open = args["matchFlag"] == true;
            }
            ("changeMode", RoomPhase::Building) if owner => {
                self.change_mode(state, package, data, text(args, "modeId"), time.business)?;
            }
            ("startMatch", RoomPhase::Building) if owner && self.all_ready() => {
                self.start_match(package, data, time)?;
            }
            ("cancelMatch", RoomPhase::Matching) if owner && !self.auto_match => {
                self.to_building(now)
            }
            ("enemyAssignReady", RoomPhase::Briefing) => {
                self.seats[index].ready = args["ready"] == true;
                if self.all_ready() {
                    self.start_strategy(package, data, now)?;
                }
            }
            ("chooseStrategy", RoomPhase::Strategy) if self.strategy_cursor == index => {
                if args["skip"] == true {
                    self.pass_strategy(package, data, now, index)?;
                } else if !text(args, "strategy").is_empty() {
                    self.choose_strategy(package, data, now, text(args, "strategy"))?;
                } else {
                    return Err(RuleError::bad_request("缺少卫戍协议策略 ID"));
                }
            }
            ("diyChooseReady", RoomPhase::Diy) if !self.seats[index].ready => {
                let seat = &mut self.seats[index];
                seat.diy_origin = Some(seat.run.squad.clone());
                select_diy(&mut seat.run, season, &args["identifiers"])?;
                seat.ready = true;
                if self.all_ready() {
                    self.start_loading(data, now)?;
                }
            }
            ("diyChooseRevoke", RoomPhase::Diy) if self.seats[index].ready => {
                let seat = &mut self.seats[index];
                if let Some(squad) = seat.diy_origin.take() {
                    seat.run.squad = squad;
                    seat.run.diy.clear();
                    seat.run.phase = Phase::Diy;
                    seat.ready = false;
                }
            }
            _ => return Err(invalid_action()),
        }
        Ok(())
    }

    fn ready_in_room(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        request: Action<'_>,
        owner: bool,
    ) -> RuleResult {
        let Action {
            index, args, time, ..
        } = request;
        if !owner {
            self.seats[index].ready = args["ready"] == true;
        } else if self.activity() == ACTIVITY_ID
            && self.template().version_id == REGULATION_EXPANSION_ID
            && args["ready"] == true
            && self.seats.len() >= self.minimum_seats()
            && (!self.match_open || self.seats.len() == MAX_SEATS)
            && self.all_ready()
        {
            // 规程客户端的开始按钮发送 ReadyInRoom(true)。
            self.preflight(package, data)?;
            self.start_briefing(package, data, time)?;
        }
        Ok(())
    }

    fn start_match(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        time: RunTime,
    ) -> RuleResult {
        self.preflight(package, data)?;
        if self.match_open && self.seats.len() < MAX_SEATS {
            self.phase = RoomPhase::Matching;
            self.deadline = time.phase.saturating_add(data.match_seconds());
        } else if self.seats.len() >= self.minimum_seats() {
            self.start_briefing(package, data, time)?;
        } else {
            return Err(RuleError::bad_request(format!(
                "至少需要 {} 名同盟成员",
                self.minimum_seats()
            )));
        }
        Ok(())
    }

    fn pass_strategy(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        now: i64,
        index: usize,
    ) -> RuleResult {
        RuleError::reject_if(
            self.seats[index].passed_strategy,
            "该席位已经让渡过策略选择",
        )?;
        self.seats[index].passed_strategy = true;
        self.strategy_cursor = self
            .next_strategy()
            .filter(|&next| next != index)
            .or_bad_request("没有可接手的同盟成员")?;
        self.deadline = now.saturating_add(enter_seconds(package, data, "BAND_CHECK")?);
        Ok(())
    }
}
