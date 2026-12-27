use super::*;
use crate::rlv2::rogue_5_copper::agent::BoxOutcome;

pub(super) struct BeforeChoice {
    mission: Option<i64>,
    inventory: Option<Value>,
    map: Option<Value>,
    module: Option<Value>,
    duel_scene: bool,
    troop: Option<Value>,
    buff: Option<Value>,
    late_troop: Option<Value>,
}

impl SceneChoice<'_> {
    pub(super) fn begin(&self, draft: &mut ChoiceDraft<'_>) -> RuleResult<BeforeChoice> {
        let mission = if self.theme == "rogue_2" {
            routes::accept_commission(self.detail, &mut draft.player, self.scene, self.id)?;
            routes::commission_resource(&draft.player, &draft.current)
        } else {
            None
        };
        let inventory = draft.current.get("inventory").cloned();
        let map = draft.current.get("map").cloned();
        let module = draft.current.get("module").cloned();
        let grid_scene = self.theme == "rogue_6" && self.event_type == "SCENE";
        let duel_scene = grid_scene
            && cursor_node(&draft.current).is_some_and(|cursor| cursor.node["type"] == 262_144);
        if grid_scene && !duel_scene {
            crate::rlv2::portal::resolve_scene_node(&mut draft.current);
        }
        let troop = draft.current.get("troop").cloned();
        let buff = draft.current.get("buff").cloned();
        let late_troop = self.rules.finish.old_troop_for_tail(&draft.current);
        Ok(BeforeChoice {
            mission,
            inventory,
            map,
            module,
            duel_scene,
            troop,
            buff,
            late_troop,
        })
    }

    pub(super) fn finish(
        &self,
        mut draft: ChoiceDraft<'_>,
        before: BeforeChoice,
        mut next: Continuation,
        agent_box: Option<BoxOutcome<'_>>,
        sky_entry: bool,
        trial_failed: bool,
    ) -> RuleResult<SelectChoiceOutcome> {
        // 清掉开局支援事件后仍停在 INIT（官方 n=1654/2054）。
        if self.event_type == "GAME_INIT_SUPPORT" {
            if self.theme != "rogue_2" {
                crate::ext::ext_set(
                    draft.state,
                    &["rlv2", "run", "initial", "support"],
                    json!(self.id),
                )?;
            }
            next.next_state = "INIT";
        }
        self.project(&mut draft, before.mission, &mut next.events, agent_box)?;
        let mut pending = self.remaining_events(&mut draft, next.relic_exchange.take())?;
        if self.rules.finish.implicit_exit
            && pending.is_empty()
            && next.events.is_empty()
            && next.next_state == "WAIT_MOVE"
            && !next.map_changed
            && !self.leaves_node()
        {
            let advance = advance_after_node_leave(
                draft.state,
                self.pkg,
                self.now,
                self.theme,
                self.detail,
                &mut draft.current,
                &mut draft.player,
                self.event_index,
            )?;
            next.advance(&mut draft, advance);
        }
        for event in &mut next.events {
            if let Some(scene) = event.pointer_mut("/content/scene") {
                crate::rlv2::scene::ensure_exit(scene);
            }
        }
        // 客户端按当前格子的类型打开后续对话及擂台，结束事件时才可将其视为林间空地。
        if before.duel_scene
            && !next
                .events
                .iter()
                .any(|event| matches!(event["type"].as_str(), Some("SCENE" | "BATTLE")))
        {
            crate::rlv2::portal::resolve_scene_node(&mut draft.current);
        }
        pending.extend(next.events);
        if self.theme == "rogue_5" && pending.is_empty() && next.next_state == "WAIT_MOVE" {
            if let Some(advance) = self.advance_sky(&mut draft, sky_entry, trial_failed)? {
                next.map_changed |= advance.map_changed;
                next.next_state = advance.next_state;
                pending.extend(advance.events);
                draft.outcome.push_messages.extend(advance.pushes);
            }
        }
        if next.next_state == "INIT" {
            pending.install(&mut draft.player);
        } else {
            pending.resume(&mut draft.player);
        }
        self.save(draft, before, next.map_changed)
    }

    fn remaining_events(
        &self,
        draft: &mut ChoiceDraft<'_>,
        relic_exchange: Option<Value>,
    ) -> RuleResult<PendingQueue> {
        // 发奖可能在 pending 头部插入 RECRUIT（gain_recruit_ticket），按事件 index 精确移除旧场景。
        let mut pending = PendingQueue::take(&mut draft.player);
        if let Some(exchange) = relic_exchange {
            if pending.front().and_then(|event| event.field_str("index")) != Some(self.event_index)
            {
                return Err(RuleError::bad_request("请先处理当前事件"));
            }
            // PC 2.7.91 保留场景时才会处理队首的交换待办。
            pending.prepend(exchange);
        } else {
            let _ = pending.consume(self.event_index);
        }
        Ok(pending)
    }

    fn project(
        &self,
        draft: &mut ChoiceDraft<'_>,
        mission_before: Option<i64>,
        events: &mut [Value],
        agent_box: Option<BoxOutcome<'_>>,
    ) -> RuleResult {
        if let Some(grid) = self.rules.grid {
            grid.project_followup(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                events,
                self.now,
                false,
            );
        }
        if self.id == "choice_6_1" {
            let mut rng = SeededRng::new(crate::rlv2::random::keyed(
                draft.state, &draft.current, "troupe-stories", self.event_index,
            ));
            let hidden = format!("choice_6_{}", 2 + rng_below(&mut rng, 4));
            for scene in events.iter_mut().filter_map(|e| e.pointer_mut("/content/scene")) {
                for field in ["choices", "choiceAdditional"] {
                    if let Some(menu) = scene[field].as_object_mut() {
                        menu.remove(&hidden);
                    }
                }
            }
        }
        if self.rules.scene == SceneStyle::Commission {
            routes::project_commission_followups(
                draft.state,
                self.pkg,
                &draft.current,
                &mut draft.player,
                mission_before,
                events,
            );
        }
        if let Some(coin) = self.rules.coin {
            coin.project_followups(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                &draft.player,
                &self.row,
                events,
                self.pool,
                agent_box,
            )?;
        }
        if self.rules.scene == SceneStyle::BadgeRest {
            routes::project_badge_followups(draft.state, &draft.current, events);
        }
        Ok(())
    }

    fn advance_sky(
        &self,
        draft: &mut ChoiceDraft<'_>,
        sky_entry: bool,
        trial_failed: bool,
    ) -> RuleResult<Option<LeaveAdvance>> {
        let zone = draft.player["cursor"]["zone"].i64_or_zero();
        if crate::rlv2::portal::is_sky_zone(&draft.current, zone)
            && !(self.row.ty == CHOICE_LEAVE
                && (self.id == "choice_ro5_bosslokk_5"
                    || self.row.description.contains("不消耗烛火")))
        {
            if sky_entry {
                return advance_after_sky_entry(
                    draft.state,
                    self.pkg,
                    self.now,
                    self.detail,
                    &mut draft.current,
                    &mut draft.player,
                    self.event_index,
                )
                .map(Some);
            }
            if trial_failed {
                return sky_return_if_exhausted(
                    draft.state,
                    self.pkg,
                    self.now,
                    self.detail,
                    &mut draft.current,
                    &mut draft.player,
                    self.event_index,
                );
            }
            return advance_after_node_leave(
                draft.state,
                self.pkg,
                self.now,
                self.theme,
                self.detail,
                &mut draft.current,
                &mut draft.player,
                self.event_index,
            )
            .map(Some);
        }
        Ok(None)
    }

    fn save(
        &self,
        mut draft: ChoiceDraft<'_>,
        before: BeforeChoice,
        mut map_changed: bool,
    ) -> RuleResult<SelectChoiceOutcome> {
        if let Some(grid) = self.rules.grid {
            map_changed |= grid.after_action(
                draft.state,
                self.pkg,
                self.now,
                &mut draft.current,
                &mut draft.player,
                &mut draft.outcome.push_messages,
            )?;
        }
        map_changed |= self.rules.finish.before_player_save(
            draft.state,
            self.pkg,
            &draft.current,
            &mut draft.player,
            before.map.as_ref(),
            before.troop.as_ref(),
        )?;
        draft.state.save_part("player", draft.player)?;
        if map_changed {
            draft.state.save_present(&draft.current, &["map"])?;
        }
        draft
            .state
            .save_changed(&draft.current, "inventory", &before.inventory)?;
        if draft.current.get("module") != before.module.as_ref() {
            self.rules.finish.before_module_save(
                draft.state,
                self.pkg,
                &draft.current,
                self.now,
            )?;
            scrap::removal_delta(draft.state, &draft.current)?;
            draft.state.save_present(&draft.current, &["module"])?;
        }
        // 在同一候选状态中读取已扣减的视野和已保存的游标、地图，再更新迷雾。
        if let Some(mut refreshed) = draft.state.get(&["rlv2", "current"]) {
            refresh_cursor_fog(draft.state, self.pkg, &mut refreshed)?;
            draft.state.save_present(&refreshed, &["map"])?;
        }
        draft
            .state
            .save_changed(&draft.current, "buff", &before.buff)?;
        if let Some(before) = before.late_troop {
            if draft.current["troop"] != before {
                draft.state.save_part("troop", &draft.current["troop"])?;
            }
        }
        Ok(draft.outcome)
    }
}
