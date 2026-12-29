use super::*;

impl Run {
    pub(super) fn preparation_action(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
    ) -> RuleResult<Outcome> {
        let Action { name, args, time } = request;
        let now = time.phase;
        match (name, self.phase) {
            ("loadingReady", Phase::Loading) => {
                load_enemies(self, args)?;
                begin_round(self, data, season, now)?;
            }
            ("loadingReady", _) => return Ok(Outcome::Unchanged),
            ("specialPreparationPick", Phase::SpecialPreparation) => {
                let slot = integer_arg(args, "slotId", "无效的卫戍协议机变槽位")?;
                complete_special(self, data, season, Some(slot), now)?;
            }
            ("specialPreparationPick", Phase::Preparation) if self.is_regulation() => {
                let repeated = self
                    .special_preparation
                    .as_ref()
                    .filter(|special| special.curr_queue_index == -1)
                    .and_then(|special| special.players_queue.first())
                    .is_some_and(|player| player.choice >= 0 && args["slotId"] == player.choice);
                return if repeated {
                    Ok(Outcome::Unchanged)
                } else {
                    Err(invalid_action())
                };
            }
            ("selfChoicePick", Phase::Preparation) => {
                apply_directive_choice(self, data, season, args)?;
            }
            ("useSkill", Phase::Preparation) => {
                apply_player_skill(self, data, season, args)?;
            }
            ("preparationReady", Phase::Preparation) if int(args, "readyType") == 1 => {
                begin_battle(self, season, now)?;
            }
            (action, Phase::Preparation) if ECONOMY_ACTIONS.contains(&action) => {
                let notice = operate_economy(self, package, data, season, action, args)?;
                return Ok(Outcome::Changed(notice));
            }
            _ => return Err(invalid_action()),
        }
        Ok(Outcome::Changed(None))
    }
}
