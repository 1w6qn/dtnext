use super::*;

impl Action<'_> {
    pub(super) fn check_observer(self, observer: Option<usize>) -> RuleResult {
        let action = self.name;
        // 请求来自观战画面时，即便目标刚离场也不能把其槽号和实例号套用到本人。
        RuleError::reject_if(
            observer.is_some()
                && (ECONOMY_ACTIONS.contains(&action)
                    || matches!(
                        action,
                        "preparationReady"
                            | "specialPreparationPick"
                            | "selfChoicePick"
                            | "useSkill"
                    )),
            "请先退出观战再操作自己的休整区",
        )
    }
}

impl Room {
    pub(super) fn prepare_scene_action(
        &mut self,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
    ) {
        let Action {
            index,
            name: action,
            ..
        } = request;
        if self.phase == RoomPhase::Preparation
            && (action == "useSkill"
                || (action != "shopFrozen" && ECONOMY_ACTIONS.contains(&action)))
        {
            Self::refresh_character_stock(&mut self.seats, index, season);
        }
        if !data.is_legacy()
            && self.seats[index].alive()
            && ((self.phase == RoomPhase::Preparation
                && (ECONOMY_ACTIONS.contains(&action)
                    || matches!(action, "preparationReady" | "selfChoicePick" | "useSkill")))
                || (self.phase == RoomPhase::SpecialPreparation
                    && action == "specialPreparationPick"))
        {
            self.seats[index].operated = true;
        }
    }

    pub(super) fn preparation_action(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
    ) -> RuleResult<Option<SceneNotice>> {
        let Action {
            index,
            name,
            args,
            time,
        } = request;
        let now = time.phase;
        match (name, self.phase) {
            ("loadingReady", RoomPhase::Loading) if self.seats[index].alive() => {
                if !self.seats[index].ready {
                    load_enemies(&mut self.seats[index].run, args)?;
                    self.seats[index].ready = true;
                    if self.all_ready() {
                        self.prepare_round(data, now)?;
                    }
                }
            }
            ("preparationReady", RoomPhase::Preparation) if self.seats[index].alive() => {
                self.seats[index].ready = int(args, "readyType") == 1;
                if self.all_ready() {
                    self.start_battle(data, time)?;
                }
            }
            ("specialPreparationPick", RoomPhase::SpecialPreparation)
                if self.seats[index].run.phase == Phase::SpecialPreparation =>
            {
                let slot = integer_arg(args, "slotId", "无效的卫戍协议机变槽位")?;
                if self.special_queue.is_some() {
                    self.pick_special(data, Some(index), Some(slot), now)?;
                } else {
                    self.seats[index].complete_special(data, season, Some(slot), now)?;
                    self.seats[index].ready = true;
                    if self.all_ready() {
                        self.finish_special_preparation(data, now)?;
                    }
                }
            }
            ("selfChoicePick", RoomPhase::Preparation)
                if self.seats[index].alive() && !self.seats[index].ready =>
            {
                apply_directive_choice(&mut self.seats[index].run, data, season, args)?;
            }
            ("useSkill", RoomPhase::Preparation)
                if self.seats[index].alive() && !self.seats[index].ready =>
            {
                let run = &self.seats[index].run;
                let directive =
                    run.effects
                        .directive_id(season, &run.band_id, run.round, &run.economy);
                if season["skillInfoDataDict"][directive]["bandId"] == "band_protect" {
                    self.use_protection(index, data, season, args)?;
                } else {
                    apply_player_skill(&mut self.seats[index].run, data, season, args)?;
                    self.retry_beacon_gifts(data, season, Some(index))?;
                }
            }
            (action, RoomPhase::Preparation)
                if ECONOMY_ACTIONS.contains(&action)
                    && self.seats[index].alive()
                    && !self.seats[index].ready =>
            {
                return self.economy_action(package, data, season, request);
            }
            _ => return Err(invalid_action()),
        }
        Ok(None)
    }

    fn economy_action(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        season: &Value,
        request: Action<'_>,
    ) -> RuleResult<Option<SceneNotice>> {
        let Action {
            index,
            name: action,
            args,
            ..
        } = request;
        let beacon = (action == "useEquip" && !data.is_legacy())
            .then(|| {
                args["equipChessInstId"]
                    .as_i64()
                    .and_then(|id| i32::try_from(id).ok())
            })
            .flatten()
            .filter(|id| {
                self.seats[index]
                    .run
                    .economy
                    .equipment
                    .get(id)
                    .is_some_and(|item| EffectState::is_beacon(season, &item.chess_id))
            });
        let notice = if let Some(source_item) = beacon {
            self.queue_beacon_gift(index, source_item, data, season, args)?;
            None
        } else {
            let run = &mut self.seats[index].run;
            operate_economy(run, package, data, season, action, args)?
        };
        if action != "shopFrozen" {
            self.retry_beacon_gifts(data, season, Some(index))?;
        }
        Ok(notice)
    }
}
