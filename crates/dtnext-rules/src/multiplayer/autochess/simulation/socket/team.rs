use super::*;

impl Run {
    pub(super) fn connect_briefing(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
        time: RunTime,
    ) -> RuleResult<Outcome> {
        // 旧大厅按冻结的种子和内容修复，简报后不能补选或替换已有选择。
        if self.opening_bonds.is_none() {
            self.opening_bonds = regulation_opening_bonds(
                package,
                data,
                &self.version_id,
                season,
                &season["modeDataDict"][&self.mode_id],
                self.stage_seed,
            );
        }
        if self.opening_bonds.is_some() {
            self.deadline = time
                .phase
                .saturating_add(enter_seconds(package, data, "INFO_CHECK")?);
            Ok(Outcome::Changed(None))
        } else {
            Ok(Outcome::from_change(
                self.tick_phase(package, data, season, time)?,
            ))
        }
    }

    pub(super) fn team_action(
        &mut self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
    ) -> RuleResult<Outcome> {
        let Action { name, args, time } = request;
        let now = time.phase;
        match (name, self.phase) {
            ("leave", phase) if phase.is_lobby() => {
                clear_team(state, &self.activity_id)?;
                state.remove_value(&Run::path(&self.activity_id))?;
                return Ok(Outcome::Reply(json!({"left": true})));
            }
            ("changeBondGroup", Phase::Briefing) => {
                let id = args["optionId"]
                    .as_u64()
                    .filter(|id| *id < 2)
                    .or_bad_request("invalid Regulation bond group")?
                    as usize;
                let Some(draft) = &mut self.opening_bonds else {
                    return Ok(Outcome::Reply(self.view(true, data)));
                };
                let changed = draft.selected != id;
                draft.selected = id;
                return Ok(Outcome::from_change(changed));
            }
            ("enemyAssignReady", Phase::Briefing) if args["ready"] == true => {
                self.phase = Phase::Strategy;
                self.deadline = now.saturating_add(enter_seconds(package, data, "BAND_CHECK")?);
            }
            ("chooseStrategy", Phase::Strategy) if !text(args, "strategy").is_empty() => {
                choose_strategy(self, package, data, season, text(args, "strategy"), now)?;
            }
            ("diyChooseReady", Phase::Diy) => {
                self.check_diy_bans(package, data, season, &args["identifiers"])?;
                select_diy(self, season, &args["identifiers"])?;
            }
            _ => return Err(invalid_action()),
        }
        Ok(Outcome::Changed(None))
    }

    fn check_diy_bans(
        &self,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
        identifiers: &Value,
    ) -> RuleResult {
        let Some(draft) = &self.opening_bonds else {
            return Ok(());
        };
        let bans = draft.selected_bans(&season["modeDataDict"][&self.mode_id]);
        let ids = identifiers.as_array();
        for (id, slot) in self.squad.object_entries() {
            let identifier = &season["charChessDataDict"][id]["identifier"];
            if ids.is_some_and(|list| list.contains(identifier))
                && opening_bonds::slot_excluded(package, &data.shared, season, id, slot, &bans)
            {
                return Err(RuleError::bad_request(
                    "所选自选干员受本局盟约限制，请重新选择",
                ));
            }
        }
        Ok(())
    }
}
