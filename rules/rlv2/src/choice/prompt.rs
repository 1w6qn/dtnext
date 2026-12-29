use super::*;

impl ChoiceDraft<'_> {
    pub(super) fn save_prompt(&mut self, position: usize, event: Value) -> RuleResult {
        let mut pending = PendingQueue::from_player(&self.player);
        let replaced = pending.replace_at(position, event);
        debug_assert!(replaced);
        pending.install(&mut self.player);
        self.state.save_part("player", &self.player)
    }
}

impl SceneChoice<'_> {
    pub(super) fn prepare(&mut self, draft: &mut ChoiceDraft<'_>) -> RuleResult<SceneRoute> {
        let trial_failed =
            self.id == "choice_leave" && self.scene["id"].as_str().is_some_and(coin::failed_trial);
        let finale_scene =
            self.theme == "rogue_1" && self.scene["id"].as_str().is_some_and(menu::is_route_scene);
        let incident = self.event_type == "SCENE"
            && (finale_scene
                || cursor_node(&draft.current)
                    .is_some_and(|cursor| cursor.node["type"] == event_kind::INCIDENT));
        let scene_seed = crate::rlv2::random::keyed(draft.state, &draft.current, "destination", self.event_index);
        routes::project_destination(self.theme, scene_seed as i64, self.event_index, &mut self.row);
        let authored_chance = routes::authored_chance_destination(
            crate::rlv2::catalog::loaded(self.pkg)?.menus(),
            self.detail,
            self.theme,
            self.scene,
            &self.row,
            crate::rlv2::random::keyed(draft.state, &draft.current, "choice-chance", &format!("{}|{}", self.event_index, self.id)),
        )?;
        if let Some(next) = &authored_chance {
            self.row.next_scene.clone_from(next);
        }
        let quiet_room = if let Some(grid) = self.rules.grid {
            grid.prepare_quiet_room(
                draft.state,
                self.pkg,
                &draft.current,
                self.scene,
                &mut self.row,
                self.event_index,
            )?
        } else {
            false
        };
        RuleError::reject_if(
            self.theme == Topic::Rogue5.id() && scene::garden_hp_copper_exchange(&self.row),
            "筹谋缺少原包通宝交换候选及续幕，未扣除目标生命值",
        )?;
        let grid_quest = self.theme == Topic::Rogue6.id()
            && self.event_type == "SCENE"
            && matches!(
                self.id,
                "choice_ro6_task1_3"
                    | "choice_ro6_task1_4"
                    | "choice_ro6_task2_3"
                    | "choice_ro6_task2_4"
            );
        if !self.rules.show_choice(
            draft.state,
            self.pkg,
            self.detail,
            &draft.current,
            self.id,
            self.now,
            true,
        ) || (!grid_quest
            && !scene::scene_choice_available_id_native(
                self.pkg,
                &draft.current,
                &draft.player,
                self.detail,
                self.id,
            ))
        {
            return Err(RuleError::bad_request("该场景选项的持有条件未满足"));
        }
        Ok(SceneRoute {
            trial_failed,
            finale_scene,
            incident,
            authored_chance: authored_chance.is_some(),
            quiet_room,
            grid_quest,
        })
    }

    pub(super) fn draw_coin(
        &self,
        mut draft: ChoiceDraft<'_>,
        position: usize,
        draw: Value,
    ) -> RuleResult<SelectChoiceOutcome> {
        self.charge(&mut draft, &mut ChoiceCostReceipt::default())?;
        draft.save_prompt(position, draw)?;
        Ok(draft.outcome)
    }

    pub(super) fn grid_quest(&self, mut draft: ChoiceDraft<'_>) -> RuleResult<SelectChoiceOutcome> {
        let mut pushes = crate::rlv2::portal::grid_quest_choice(
            self.pkg,
            &mut draft.current,
            &draft.player,
            self.id,
        )?
        .or_bad_request("原包没有该剧情的前往或标记规则")?;
        let mut pending = PendingQueue::from_player(&draft.player);
        let consumed = pending.consume_kind(self.event_index, "SCENE");
        RuleError::internal_if(consumed.is_none(), "黑流树海剧情事件缺失")?;
        draft.player["state"] = json!(if pending.is_empty() {
            "WAIT_MOVE"
        } else {
            "PENDING"
        });
        pending.install(&mut draft.player);
        if let Some(grid) = self.rules.grid {
            // 入格已耗尽行动力时，移除场景可能触发追逐或返回。
            grid.after_action(
                draft.state,
                self.pkg,
                self.now,
                &mut draft.current,
                &mut draft.player,
                &mut pushes,
            )?;
        }
        draft.state.save_part("player", draft.player)?;
        draft
            .state
            .save_present(&draft.current, &["map", "inventory", "module"])?;
        Ok(SelectChoiceOutcome {
            items: Vec::new(),
            push_messages: pushes,
        })
    }

    pub(super) fn grid_story(
        &self,
        mut draft: ChoiceDraft<'_>,
        grid: grid::GridChoices,
        preview: Option<&str>,
    ) -> RuleResult<SelectChoiceOutcome> {
        let mut change = grid.resolve_story(
            draft.state,
            self.pkg,
            self.detail,
            &mut draft.current,
            &mut draft.player,
            self.now,
            &self.row,
            preview,
            self.scene,
            self.event_index,
        )?;
        let mut pending = PendingQueue::from_player(&draft.player);
        pending
            .position(self.event_index)
            .or_internal("黑流树海场景事件缺失")?;
        grid.project_followup(
            draft.state,
            self.pkg,
            self.detail,
            &draft.current,
            &mut change.events,
            self.now,
            true,
        );
        let spliced = pending.splice(self.event_index, change.events);
        debug_assert!(spliced);
        draft.player["state"] = json!(if pending.is_empty() {
            "WAIT_MOVE"
        } else {
            "PENDING"
        });
        pending.install(&mut draft.player);
        let after = grid.after_action(
            draft.state,
            self.pkg,
            self.now,
            &mut draft.current,
            &mut draft.player,
            &mut change.pushes,
        )?;
        draft.state.save_part("player", draft.player)?;
        draft
            .state
            .save_part("inventory", draft.current["inventory"].take())?;
        draft
            .state
            .save_part("module", draft.current["module"].take())?;
        if after || change.map_changed {
            draft.state.save_part("map", draft.current["map"].take())?;
        }
        Ok(SelectChoiceOutcome {
            items: Vec::new(),
            push_messages: change.pushes,
        })
    }
}
