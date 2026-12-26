use super::*;

pub(super) enum Portal {
    GridPayment,
    GridEntry,
    Omen {
        zone_index: i64,
        generated: Option<(Value, Value)>,
    },
    Hidden(String),
    Sky,
    Archive,
}

impl SceneChoice<'_> {
    pub(super) fn plan_portal(&self, draft: &mut ChoiceDraft<'_>) -> RuleResult<Option<Portal>> {
        let portal_target = if self.row.ty == CHOICE_TELEPORT && self.theme == "rogue_3" {
            portal_scene_destination(self.detail, &draft.current, self.id)
        } else {
            None
        };
        let hidden_target = if self.row.ty == CHOICE_TELEPORT {
            crate::rlv2::portal::hidden_destination(self.theme, self.id)
        } else {
            None
        };
        let grid_target = if self.theme == "rogue_6" {
            crate::rlv2::portal::grid_entry_target(self.detail, self.id)
        } else {
            None
        };
        let grid_entry = grid_target.is_some() && self.id.ends_with("_4");
        let grid_payment = grid_target.is_some() && !grid_entry;
        if grid_payment {
            let source_zone = draft.player["cursor"]
                .field_i64("zone")
                .or_bad_request("黑潭入口缺少来源区域")?;
            crate::rlv2::portal::require_new_portal_layout(draft.state, self.pkg, source_zone)?;
        }
        if grid_entry {
            let paid_scene = self
                .id
                .strip_suffix("_4")
                .and_then(|id| id.strip_prefix("choice_"))
                .map(|stem| format!("scene_{stem}_1"));
            RuleError::reject_if(
                paid_scene.as_deref() != self.scene["id"].as_str(),
                "请先消耗加工品再进入黑潭",
            )?;
        }
        let rogue_2_teleport = self.row.ty == CHOICE_TELEPORT
            && self.theme == "rogue_2"
            && self.id == "choice_ro2_teleport_3";
        if self.theme == "rogue_2" && self.id == "choice_ro2_teleport_1" {
            crate::rlv2::portal::require_rogue_2_layout(
                draft.state,
                self.pkg,
                &draft.current,
                &draft.player,
            )?;
        }
        RuleError::reject_if(
            rogue_2_teleport && self.scene["id"].as_str() != Some("scene_ro2_teleport_1"),
            "请先消耗钥匙再进入绀碧摇篮",
        )?;
        let sky_entry = self.row.ty == CHOICE_TELEPORT
            && self.theme == "rogue_5"
            && crate::rlv2::portal::sky_entry_supported(self.id);
        if grid_entry {
            return Ok(Some(Portal::GridEntry));
        }
        if grid_payment {
            return Ok(Some(Portal::GridPayment));
        }
        if let Some((zone_id, zone_index)) = portal_target {
            let generated = self.omen_zone(draft, &zone_id, zone_index)?;
            return Ok(Some(Portal::Omen {
                zone_index,
                generated,
            }));
        }
        if let Some(target) = hidden_target {
            return Ok(Some(Portal::Hidden(target)));
        }
        if sky_entry {
            return Ok(Some(Portal::Sky));
        }
        if rogue_2_teleport {
            return Ok(Some(Portal::Archive));
        }
        RuleError::reject_if(
            matches!(
                self.row.ty,
                CHOICE_TELEPORT | CHOICE_JUMP | CHOICE_JUMP_PROB
            ),
            "该选项需要特殊区域地图，目前无法进入",
        )?;
        Ok(None)
    }

    fn omen_zone(
        &self,
        draft: &mut ChoiceDraft<'_>,
        zone_id: &str,
        zone_index: i64,
    ) -> RuleResult<Option<(Value, Value)>> {
        let zone_key = zone_index.to_string();
        let existing = draft.current["map"]["zones"].get(&zone_key);
        if let Some(zone) = existing {
            RuleError::reject_if(
                zone.field_str("id") != Some(zone_id)
                    || !zone
                        .field_object("nodes")
                        .is_some_and(|nodes| !nodes.is_empty()),
                "已存传送区域与目标不符，未重建",
            )?;
            return Ok(None);
        }
        let source = draft.player["cursor"]
            .field_i64("zone")
            .or_bad_request("传送缺少来源层")?;
        crate::rlv2::map::floor_config(
            draft.state,
            self.pkg,
            self.theme,
            source,
            "萨米传送地图",
        )?;
        let portal_seed = crate::rlv2::random::keyed(
            draft.state, &draft.current, "map",
            &format!("portal|{}|{zone_id}", self.id),
        );
        let zone = crate::rlv2::map::generate_rogue_3_portal_zone(
            &crate::rlv2::catalog::loaded(self.pkg)?.columns,
            self.detail,
            zone_id,
            zone_index,
            portal_seed,
            self.pool,
        )
        .or_bad_request("该传送入口对应的特殊区域布局尚未取证")?;
        Ok(Some(zone))
    }

    pub(super) fn enter_portal(
        &self,
        draft: &mut ChoiceDraft<'_>,
        portal: Portal,
        next: &mut Continuation,
    ) -> RuleResult {
        match portal {
            Portal::GridEntry => {
                let seq = ["rlv2", "run", "gridPortalSeq"];
                let zone_key = crate::ext::ext_get_i64(draft.state, &seq).unwrap_or(3000);
                crate::rlv2::portal::enter_grid(
                    draft.state,
                    self.pkg,
                    self.detail,
                    &mut draft.current,
                    &mut draft.player,
                    self.id,
                    zone_key,
                    self.now,
                )?;
                crate::ext::ext_set_i64(draft.state, &seq, zone_key + 1)?;
                next.map_changed = true;
            }
            Portal::GridPayment => self.chain_scene(draft, next)?,
            Portal::Omen {
                zone_index,
                generated,
            } => {
                let new_map = generated.is_some();
                if let Some((generated, truth)) = generated {
                    let mut map = draft
                        .current
                        .get("map")
                        .cloned()
                        .unwrap_or_else(|| json!({ "zones": {} }));
                    merge_generated_zones(&mut map, &generated);
                    draft.current["map"] = map;
                    crate::ext::ext_set(
                        draft.state,
                        &["rlv2", "truth", &zone_index.to_string()],
                        truth,
                    )?;
                    next.map_changed = true;
                }
                if draft.player["cursor"]["zone"].as_i64() != Some(zone_index) {
                    draft
                        .outcome
                        .push_messages
                        .extend(routes::enter_omen_portal(
                            draft.state,
                            self.pkg,
                            self.detail,
                            &mut draft.current,
                            &mut draft.player,
                            &zone_index.to_string(),
                            new_map,
                            self.now,
                        )?);
                }
                draft.player["cursor"] = json!({ "zone": zone_index, "position": null });
            }
            Portal::Hidden(target) => {
                if let Some(CursorNode { index, zone, .. }) = cursor_node(&draft.current) {
                    draft.outcome.push_messages.extend(routes::era_node_leave(
                        draft.state,
                        self.pkg,
                        &mut draft.current,
                        self.now,
                        zone,
                        &index,
                        target != "zone_portal_travel_1",
                    )?);
                }
                draft
                    .outcome
                    .push_messages
                    .extend(crate::rlv2::portal::enter_hidden(
                        draft.state,
                        self.pkg,
                        self.detail,
                        &mut draft.current,
                        &mut draft.player,
                        &target,
                        self.id,
                        self.now,
                    )?);
                next.map_changed = true;
            }
            Portal::Sky => {
                crate::rlv2::portal::enter_sky(
                    draft.state,
                    self.pkg,
                    self.detail,
                    &mut draft.current,
                    &mut draft.player,
                    self.id,
                    self.now,
                )?;
                next.map_changed = true;
            }
            Portal::Archive => {
                self.enter_archive(draft, next)?;
                next.map_changed = true;
            }
        }
        Ok(())
    }

    fn enter_archive(&self, draft: &mut ChoiceDraft<'_>, next: &mut Continuation) -> RuleResult {
        let map_seed = crate::rlv2::random::keyed(
            draft.state, &draft.current, "map",
            &format!("teleport|{}|{}", self.id, self.event_index),
        );
        crate::rlv2::portal::enter_rogue_2(
            draft.state,
            self.pkg,
            self.detail,
            &mut draft.current,
            &mut draft.player,
            map_seed,
        )?;
        let sanity = draft.current["module"]["san"]["sanity"]
            .as_i64()
            .unwrap_or(100);
        let base = sancheck_group(self.pkg, self.theme, sanity)
            .or_internal("灯火区间与骰子规则组不匹配")?;
        let mode = draft.current["game"]["mode"].str_or_empty();
        let group = if mode == "CHALLENGE" {
            challenge_group(&draft.current, &base).unwrap_or(base)
        } else {
            base
        };
        let reroll_count = if free_reroll_available(
            self.pkg,
            routes::archive_development(draft.state).as_ref(),
            &draft.player,
        ) {
            1
        } else {
            0
        };
        let seq = next_event_index(draft.state)?;
        let dice = dice_event_content(
            self.pkg,
            self.theme,
            draft.state,
            seq,
            &draft.current,
            self.detail,
            &group,
            true,
            reroll_count,
            Vec::new(),
            self.pool,
        )?;
        next.push(pending_event("DICE", seq, dice));
        Ok(())
    }
}
