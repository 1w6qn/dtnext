use super::*;

impl SceneChoice<'_> {
    pub(super) fn queue_battle(
        &self,
        draft: &mut ChoiceDraft<'_>,
        route: &SceneRoute,
        next: &mut Continuation,
    ) -> RuleResult<bool> {
        let terminal_battle = self.theme == Topic::Rogue4.id() && self.id == "choice_ro4_end3_1";
        let duel_stage = self.duel_stage();
        let rogue_5_stage = if self.theme == "rogue_5" {
            coin::trial_battle(draft.state, &draft.current, self.id, self.event_index)
                .or(coin::trial_choice_stage(
                    draft.state, self.pkg, self.id, &draft.current, self.event_index,
                )?)
        } else {
            None
        };
        let rogue_3_stage = routes::omen_battle(self.id)
            .map(str::to_owned)
            .or_else(|| routes::exchange_battle(draft.state, self.detail, &draft.current, self.id, self.event_index));
        let event_stage = match self.id {
            "choice_ro2_liar2_3" => Some("ro2_ev_1"),
            "choice_ro2_san1_4" => Some("ro2_ev_2"),
            "choice_ro2_bat1_3" => {
                let stages = ["ro2_e_1_1", "ro2_e_1_2", "ro2_e_1_3", "ro2_e_1_4"];
                let mut rng = SeededRng::new(crate::rlv2::random::keyed(
                    draft.state, &draft.current, "treasure-harbor", self.event_index,
                ));
                Some(stages[rng_below(&mut rng, stages.len())])
            }
            "choice_ro2_bat2_3" => Some("ro2_ev_3"),
            "choice_ro4_ent3_7" => Some("ro4_e_t_2"),
            _ => None,
        };
        let battle = self.row.func_icon == "battle"
            || duel_stage.is_some()
            || rogue_5_stage.is_some()
            || terminal_battle
            || event_stage.is_some()
            || rogue_3_stage.is_some();
        if !battle || !self.row.next_scene.is_empty() {
            return Ok(false);
        }

        if let Some(stage) = rogue_3_stage {
            self.set_encounter(
                &mut draft.current,
                &stage,
                "萨米遭遇战关卡不在内容包中",
                "萨米遭遇战缺少节点",
            )?;
            next.map_changed = true;
        }
        if terminal_battle {
            let CursorNode {
                zone_key: zone,
                index: node,
                ..
            } = cursor_node(&draft.current)
                .filter(|cursor| {
                    draft.current["map"]["zones"][&cursor.zone_key]["id"]
                        == routes::TERMINAL_RESCUE_ZONE
                })
                .or_bad_request("当前不在败北断章")?;
            let stage = routes::TERMINAL_RESCUE_STAGE;
            RuleError::internal_if(
                !stage_exists(self.detail, stage),
                "败北断章关卡不在内容包中",
            )?;
            draft.current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
            next.map_changed = true;
        }
        if let Some(stage) = rogue_5_stage.as_deref().or(event_stage) {
            self.set_encounter(
                &mut draft.current,
                stage,
                "遭遇战关卡不在内容包中",
                "遭遇战节点位置缺失",
            )?;
            next.map_changed = true;
        }
        if let Some(stage) = duel_stage {
            let CursorNode {
                zone_key: zone,
                index: node,
                node: map_node,
                ..
            } = cursor_node(&draft.current)
                .filter(|cursor| cursor.node["type"].as_i64() == Some(262_144))
                .or_bad_request("当前不在狭路相逢节点")?;
            if map_node["stage"].as_str() != Some(stage) {
                draft.current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                next.map_changed = true;
            }
        }
        if event_stage.is_none() {
            self.route_battle(draft, route, next, rogue_5_stage.is_some())?;
        }
        let seq = next_event_index(draft.state)?;
        if self.theme == "rogue_6" && self.id == "choice_ro6_normal2_2" {
            let stage =
                routes::route_battle(draft.state, self.pkg, self.detail, &draft.current, self.id, self.event_index)?
                    .or_bad_request("当前狩猎事件没有可用关卡")?;
            let event =
                grid::queue_marked_hunt(draft.state, &mut draft.current, self.detail, &stage, seq)?;
            next.push(event);
            next.map_changed = true;
        } else {
            next.push(pending_event("BATTLE", seq, json!({"battle":{"state":0}})));
        }
        Ok(true)
    }

    fn duel_stage(&self) -> Option<&'static str> {
        if self.theme == Topic::Rogue4.id() {
            return routes::badge_duel(self.id);
        }
        if self.theme == "rogue_6" && self.row.func_icon == "duel" && self.row.next_scene.is_empty()
        {
            match self.id {
                "choice_ro6_sala1_3" => Some("ro6_duel_1"),
                "choice_ro6_sala2_3" => Some("ro6_duel_2"),
                _ => None,
            }
        } else {
            None
        }
    }

    fn set_encounter(
        &self,
        current: &mut Value,
        stage: &str,
        missing_stage: &'static str,
        missing_node: &'static str,
    ) -> RuleResult {
        RuleError::internal_if(!stage_exists(self.detail, stage), missing_stage)?;
        let CursorNode {
            zone_key: zone,
            index: node,
            ..
        } = cursor_node(current).or_bad_request(missing_node)?;
        current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
        Ok(())
    }

    fn route_battle(
        &self,
        draft: &mut ChoiceDraft<'_>,
        route: &SceneRoute,
        next: &mut Continuation,
        trial: bool,
    ) -> RuleResult {
        if let Some(stage) = (self.theme == "rogue_1")
            .then(|| {
                routes::route_battle(draft.state, self.pkg, self.detail, &draft.current, self.id, self.event_index)
            })
            .transpose()?
            .flatten()
        {
            let CursorNode {
                zone_key: zone,
                index: node,
                ..
            } = cursor_node(&draft.current)
                .filter(|cursor| cursor.node["type"].as_i64() == Some(32))
                .or_bad_request("当前不在傀影事件节点")?;
            RuleError::internal_if(
                !stage_exists(self.detail, &stage),
                "傀影事件关卡不在内容包中",
            )?;
            draft.current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
            next.map_changed = true;
        } else if (route.incident || self.theme == "rogue_6")
            && !coin::requires_battle(self.id)
            && !trial
        {
            // 黑流树海的场景使用 e_N 编号，是否位于不期而遇节点由游标确定。
            if let (
                Some(stage),
                Some(CursorNode {
                    zone_key: zone,
                    index: node,
                    ..
                }),
            ) = (
                incident_battle_stage(self.detail, self.theme, self.id, &self.row.description),
                cursor_node(&draft.current)
                    .filter(|cursor| route.incident || cursor.node["type"].as_i64() == Some(32)),
            ) {
                draft.current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                next.map_changed = true;
            }
        }
        Ok(())
    }
}
