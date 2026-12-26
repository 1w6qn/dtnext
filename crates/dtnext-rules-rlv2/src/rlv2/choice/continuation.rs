use super::*;

pub(super) struct Continuation {
    pub(super) next_state: &'static str,
    pub(super) events: Vec<Value>,
    pub(super) relic_exchange: Option<Value>,
    pub(super) map_changed: bool,
}

impl Continuation {
    pub(super) fn new(map_changed: bool) -> Self {
        Self {
            next_state: "WAIT_MOVE",
            events: Vec::new(),
            relic_exchange: None,
            map_changed,
        }
    }

    pub(super) fn push(&mut self, event: Value) {
        self.events.push(event);
        self.next_state = "PENDING";
    }

    pub(super) fn advance(&mut self, draft: &mut ChoiceDraft<'_>, advance: LeaveAdvance) {
        self.map_changed = advance.map_changed;
        self.next_state = advance.next_state;
        self.events = advance.events;
        draft.outcome.push_messages.extend(advance.pushes);
    }

    fn exchange(&mut self, action: flow::ExchangeAction, player: &Value, event_index: &str) {
        match action {
            flow::ExchangeAction::Append(event) => self.push(event),
            flow::ExchangeAction::PrefixWhileKeepingScene(event) => {
                self.relic_exchange = Some(event);
                self.next_state = "PENDING";
            }
            flow::ExchangeAction::Finish => {
                if PendingQueue::view(player)
                    .iter()
                    .any(|event| event.field_str("index") != Some(event_index))
                {
                    self.next_state = "PENDING";
                }
            }
        }
    }
}

impl SceneChoice<'_> {
    pub(super) fn queue(
        &self,
        draft: &mut ChoiceDraft<'_>,
        route: &SceneRoute,
        portal: Option<Portal>,
        dice: DiceRewards,
        next: &mut Continuation,
    ) -> RuleResult {
        let group = group_for_choice(self.pkg, self.theme, self.id);
        RuleError::reject_if(
            dice.needs_scene_roll() && group.is_none(),
            "原包缺少本次场景骰规则",
        )?;
        let exchange = self.rules.exchange.plan(flow::ExchangeRequest {
            state: draft.state,
            pkg: self.pkg,
            detail: self.detail,
            current: &draft.current,
            player: &draft.player,
            event: self.event,
            row: &self.row,
        })?;
        let grid_entry = matches!(portal, Some(Portal::GridEntry));
        if self.row.ty == CHOICE_USE_STASHED_TICKET && self.rules.barriers.stash {
            self.stashed_ticket(draft, next)?;
        } else if let Some(action) = exchange {
            next.exchange(action, &draft.player, self.event_index);
        } else if let Some(portal) = portal {
            self.enter_portal(draft, portal, next)?;
        } else if self.leaves_node() {
            self.leave(draft, route, next)?;
        } else if matches!(
            self.row.ty,
            CHOICE_EXPEDITION | CHOICE_EXPEDITION_ALL | CHOICE_EXPEDITION_RETURN_ALL
        ) {
            self.expedition(draft, next)?;
        } else if let Some(rewards) = dice.wish {
            self.wish(
                draft,
                next,
                group.or_internal("祈愿选项缺少骰子规则组")?,
                rewards,
            )?;
        } else if !self.queue_battle(draft, route, next)? {
            if let Some(group) = group.filter(|_| self.row.ty == 4 && self.theme == "rogue_2") {
                self.story_roll(draft, next, group, dice.royal)?;
            } else if self.has_followup() {
                self.chain_scene(draft, next)?;
            }
        }
        if self.theme == "rogue_6" && !grid_entry && next.events.is_empty() && !next.map_changed {
            self.grid_exit(draft, next)?;
        }
        Ok(())
    }

    pub(super) fn leaves_node(&self) -> bool {
        matches!(self.row.ty, CHOICE_LEAVE | CHOICE_ZONE_END) && self.row.func_icon != "battle"
    }

    fn has_followup(&self) -> bool {
        !self.row.next_scene.is_empty()
            && !(self.theme == "rogue_6"
                && self.row.func_icon == "leave"
                && (self.id.starts_with("choice_ro6_evacuate")
                    || self.id.starts_with("choice_ro6_sacrifice")))
    }

    pub(super) fn chain_scene(
        &self,
        draft: &mut ChoiceDraft<'_>,
        next: &mut Continuation,
    ) -> RuleResult {
        let seq = next_event_index(draft.state)?;
        self.append_scene(draft, next, &self.row.next_scene, seq)
    }

    pub(super) fn append_scene(
        &self,
        draft: &mut ChoiceDraft<'_>,
        next: &mut Continuation,
        id: &str,
        seq: i64,
    ) -> RuleResult {
        next.push(chain_scene_event_native(
            self.pkg,
            self.detail,
            &draft.current,
            &draft.player,
            id,
            seq,
        )?);
        set_event_seq(draft.state, seq + 1)
    }

    fn stashed_ticket(&self, draft: &mut ChoiceDraft<'_>, next: &mut Continuation) -> RuleResult {
        if self.id == "choice_ro6_rest_7" {
            let unlocked = crate::rlv2::development::run_unlocked(draft.state);
            RuleError::reject_if(
                native_growth::amount(
                    self.pkg,
                    "rogue_6",
                    unlocked.as_ref(),
                    Growth::StashAtRest,
                    None,
                ) == 0,
                "尚未解锁安全角落的留存券招募",
            )?;
        }
        let count = recruit::stashed_ticket_count(&draft.current);
        RuleError::reject_if(count == 0, "没有可用的留存招募券")?;
        let seq = next_event_index(draft.state)?;
        next.push(pending_event(
            "USE_STASHED_TICKET",
            seq,
            json!({
                "useStashedTicket": {
                    "count": if self.rules.coin.is_some() { 1 } else { count },
                    "recruitCostAdd": if self.rules.coin.is_some() { -2 } else { 0 }
                },
            }),
        ));
        self.append_scene(draft, next, &self.row.next_scene, seq + 1)
    }

    fn expedition(&self, draft: &mut ChoiceDraft<'_>, next: &mut Continuation) -> RuleResult {
        if matches!(
            self.row.ty,
            CHOICE_EXPEDITION_ALL | CHOICE_EXPEDITION_RETURN_ALL
        ) && self.theme == "rogue_5"
            && matches!(self.id, "choice_ro5_end2_1" | "choice_ro5_end3_1")
        {
            coin::finalize_roster(draft.state, self.pkg, &mut draft.current, self.id)?;
            return self.chain_scene(draft, next);
        }
        let (kind, cost) = if self.theme == "rogue_5" && self.row.ty == CHOICE_EXPEDITION {
            coin::expedition_from_choice(self.id).or_bad_request("未知的界园派遣选项")?
        } else if self.id == "choice_ro6_scout_3" {
            ("ENDING_RELIC", 0)
        } else {
            ("NORMAL", 0)
        };
        let seq = next_event_index(draft.state)?;
        next.push(pending_event(
            "EXPEDITION",
            seq,
            json!({
                "expedition": {
                    "type": kind,
                    "priceId": if cost > 0 { "rogue_5_hp" } else { "" },
                    "cost": cost,
                    "_originEventIndex": self.event_index,
                    "_choiceId": self.id,
                }
            }),
        ));
        // 派遣后复用原场景及其事件编号（抓包 n=1800/2360）。
        next.push(self.event.clone());
        set_event_seq(draft.state, seq + 1)
    }

    fn leave(
        &self,
        draft: &mut ChoiceDraft<'_>,
        route: &SceneRoute,
        next: &mut Continuation,
    ) -> RuleResult {
        if route.quiet_room {
            draft
                .outcome
                .push_messages
                .extend(grid::grant_encounter_effect(
                    draft.state,
                    self.pkg,
                    self.detail,
                    &mut draft.current,
                    &mut draft.player,
                    "rogue_6_next_weather_2",
                    1,
                    self.now,
                    self.event_index,
                )?);
        }
        let left_trial = route.trial_failed
            || matches!(self.id, "choice_ro5_bosslokk_5" | "choice_ro5_lokksp_2")
            || (self.id.starts_with("choice_ro5_lokk")
                && self.row.description.contains("不消耗烛火"));
        if left_trial && crate::rlv2::portal::leave_sky_trial(draft.state, &mut draft.player)? {
            return Ok(());
        }
        if !crate::rlv2::portal::is_sky_zone(
            &draft.current,
            draft.player["cursor"]["zone"].i64_or_zero(),
        ) {
            let advance = advance_after_exit(
                draft.state,
                self.pkg,
                self.now,
                self.theme,
                self.detail,
                &mut draft.current,
                &mut draft.player,
                self.event_index,
                route.quiet_room,
            )?;
            next.advance(draft, advance);
        }
        Ok(())
    }

    fn grid_exit(&self, draft: &mut ChoiceDraft<'_>, next: &mut Continuation) -> RuleResult {
        let exit_selected = self.id.starts_with("choice_ro6_final")
            || (self.id.starts_with("choice_ro6_evacuate") && self.row.func_icon != "leave");
        let portal_has_ended = crate::rlv2::portal::in_grid_portal(
            draft.state,
            draft.player["cursor"]["zone"].i64_or_zero(),
        ) && draft.current["module"]["gridZone"]["stepRemain"].as_i64()
            == Some(0);
        if exit_selected && !portal_has_ended {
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
            next.advance(draft, advance);
        }
        Ok(())
    }
}
