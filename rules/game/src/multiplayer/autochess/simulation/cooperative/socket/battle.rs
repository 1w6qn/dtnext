use super::*;

pub(super) enum BattleOutcome {
    Ignored,
    Applied(Option<SceneNotice>),
}

impl Action<'_> {
    pub(super) fn is_battle_report(self) -> bool {
        matches!(self.name, "selfBattleFinish" | "helpBattleFinish")
    }
}

impl Room {
    pub(super) fn is_boss_replay(&self, request: Action<'_>) -> bool {
        let Action {
            index, name, args, ..
        } = request;
        name == "bossActions"
            && self
                .boss
                .as_ref()
                .zip(self.finished_boss_round())
                .is_some_and(|(boss, round)| finished_boss_replay(boss, index as u8, round, args))
    }

    pub(super) fn battle_action(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
        report_key: Option<String>,
    ) -> RuleResult<BattleOutcome> {
        let Action {
            index, name, args, ..
        } = request;
        match (name, self.phase) {
            ("addBondLayers", RoomPhase::Battle)
                if self.boss.is_none()
                    && self.seats[index].alive()
                    && self.seats[index].report.is_none() =>
            {
                if apply_bond_packet(&mut self.seats[index].run, season, args)? {
                    Ok(BattleOutcome::Applied(None))
                } else {
                    Ok(BattleOutcome::Ignored)
                }
            }
            ("selfBattleFinish", RoomPhase::Battle)
                if self.boss.is_none() && self.seats[index].alive() =>
            {
                self.submit_self_report(data, season, request, report_key)
            }
            ("helpBattleFinish", RoomPhase::HelpBattle) => {
                self.submit_help_report(data, request, report_key)
            }
            ("bossActions", RoomPhase::Battle) if self.boss.is_some() => {
                self.submit_boss_step(data, season, request)
            }
            _ => Err(invalid_action()),
        }
    }

    fn submit_self_report(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
        report_key: Option<String>,
    ) -> RuleResult<BattleOutcome> {
        let Action {
            index, args, time, ..
        } = request;
        let seat = &mut self.seats[index];
        let round = int(args, "round");
        if round < i64::from(seat.run.round) || seat.report.is_some() {
            return Ok(BattleOutcome::Ignored);
        }
        let report = BattleReport::read(&seat.run, data, args, Some(index))?;
        let mut reported = BTreeSet::new();
        let economy = &seat.run.economy;
        let characters: Vec<_> = args["characters"]
            .array_items()
            .filter_map(|status| {
                let id = i32::try_from(status["instanceId"].as_i64()?).ok()?;
                (economy.characters.contains_key(&id)
                    && economy.is_deployed(id)
                    && reported.insert(id))
                .then_some(status)
            })
            .cloned()
            .collect();
        let perfect = report.apply(&mut seat.run, season, args)?;
        seat.reconnect_checkpoint = None;
        seat.last_self_report = report_key;
        seat.report = Some(RoundReport {
            escaped: report.escaped,
            tokens: report.tokens,
            characters,
            scene_lost: false,
        });
        self.advance_if_reported(data, time)?;
        Ok(BattleOutcome::Applied(
            perfect.then_some(SceneNotice::PerfectBattle),
        ))
    }

    fn submit_help_report(
        &mut self,
        data: &AutoChessData,
        request: Action<'_>,
        report_key: Option<String>,
    ) -> RuleResult<BattleOutcome> {
        let Action {
            index, args, time, ..
        } = request;
        let help = self.help.as_mut().expect("help phase has state");
        if !self.seats[index].alive()
            || !help.defenders.contains(&index)
            || help.done(index)
            || args["fromRejoin"] == true
        {
            return Ok(BattleOutcome::Ignored);
        }
        RuleError::reject_if(
            int(args, "round") != i64::from(self.seats[index].run.round),
            "卫戍协议联防战报回合不匹配",
        )?;
        let escaped = help.read_escaped(&args["escaped"])?;
        if !data.is_legacy() || self.seats[index].run.activity_id == "act2autochess" {
            help.record_kills(
                index,
                &args["killed"],
                &escaped,
                &self.seats,
                !data.is_legacy(),
            );
        }
        help.reports.insert(index, escaped);
        self.seats[index].last_help_report = report_key;
        self.advance_if_reported(data, time)?;
        Ok(BattleOutcome::Applied(None))
    }

    fn submit_boss_step(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
    ) -> RuleResult<BattleOutcome> {
        let Action {
            index, args, time, ..
        } = request;
        let step = integer_arg(args, "step", "无效的卫戍协议步进帧")?;
        let boss = self.boss.as_mut().expect("checked boss phase");
        RuleError::reject_if(
            !self.seats[index].alive() || int(args, "playerIndex") != index as i64,
            "卫戍协议领袖战席位不匹配",
        )?;
        let applied = submit_boss_actions(boss, args, step, Some(index), |seat| {
            self.seats.get(usize::from(seat)).is_some_and(Seat::alive)
        })?;
        let (damage, actions) = some_or!(applied, return Ok(BattleOutcome::Ignored));
        apply_boss_bonds(&mut self.seats[index].run, season, &actions)?;
        if boss.finished() {
            self.finish_boss(data, time)?;
        }
        Ok(BattleOutcome::Applied(Some(damage)))
    }
}
