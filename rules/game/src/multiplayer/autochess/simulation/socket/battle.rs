use super::*;

impl Run {
    pub(super) fn battle_action(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
    ) -> RuleResult<Outcome> {
        let Action { name, args, time } = request;
        match (name, self.phase) {
            ("addBondLayers", Phase::Battle) if self.boss.is_none() => {
                Ok(Outcome::from_change(apply_bond_packet(self, season, args)?))
            }
            ("selfBattleFinish", Phase::Battle) if self.boss.is_none() => {
                if int(args, "round") < i64::from(self.round) {
                    return Ok(Outcome::Unchanged);
                }
                let perfect = end_round(self, data, season, args, time)?;
                Ok(Outcome::Changed(
                    perfect.then_some(SceneNotice::PerfectBattle),
                ))
            }
            ("selfBattleFinish", Phase::Finished)
                if self.terminal_self_report.is_some()
                    && self.terminal_self_report.as_ref() == Some(&battle_report_key(args)?) =>
            {
                Ok(Outcome::Unchanged)
            }
            ("selfBattleFinish", _) if int(args, "round") <= i64::from(self.pass_round) => {
                Ok(Outcome::Unchanged)
            }
            ("bossActions", _)
                if !data.is_legacy()
                    && self.boss.as_ref().is_some_and(|boss| {
                        boss.finished()
                            && finished_boss_replay(boss, 0, finished_boss_round(boss, self), args)
                    }) =>
            {
                Ok(Outcome::Unchanged)
            }
            ("bossActions" | "bossAdvance", Phase::Battle)
                if self.boss.is_some() && int(args, "frameRound") == i64::from(self.round) =>
            {
                let step = integer_arg(args, "step", "卫戍协议领袖步进序号无效")?;
                let boss = self.boss.as_mut().expect("checked boss phase");
                let notice = if name == "bossActions" {
                    let Some((damage, actions)) =
                        submit_boss_actions(boss, args, step, None, |_| true)?
                    else {
                        return Ok(Outcome::Unchanged);
                    };
                    apply_boss_bonds(self, season, &actions)?;
                    Some(damage)
                } else {
                    if !boss.timeout(step)? {
                        return Ok(Outcome::Unchanged);
                    }
                    None
                };
                record_boss_outcome(self, data, season, time)?;
                Ok(Outcome::Changed(notice))
            }
            ("bossAdvance", _) => Ok(Outcome::Unchanged),
            _ => Err(invalid_action()),
        }
    }
}
