use super::*;

/// Static labels only, even if the validator later returns a dynamic message.
fn finish_report_rejection_stage(error: &RuleError) -> &'static str {
    match error.message() {
        "卫戍协议战斗尚未开始" => "not_started",
        "卫戍协议战报解密失败" => "decode",
        "卫戍协议战报校验失败" => "validation",
        _ => "unknown",
    }
}

impl Seat {
    fn title_candidate(&self) -> Option<titles::Candidate> {
        let history = self.eligible_title_history()?;
        let counters = self.run.economy.title_counters()?;
        Some(titles::Candidate {
            boss_damage: history.boss_damage,
            active_layers: u64::try_from(super::super::super::effects::active_bond_layers(
                &self.run.economy,
            ))
            .unwrap_or(0),
            lp_lost: history.lp_lost,
            promotions: counters.character_promotions,
            equipment_uses: counters.equipment_uses,
            funds_spent: counters.funds_spent,
            cleared: self.run.game_code == 3,
        })
    }

    fn eligible_title_history(&self) -> Option<&TitleHistory> {
        self.title_history.as_ref().filter(|_| {
            self.earns_rewards && self.run.pass_round > 0 && matches!(self.run.game_code, 2 | 3)
        })
    }

    fn regulation_title_candidate(&self, season: &Value) -> Option<titles::RegulationCandidate> {
        let history = self.eligible_title_history()?;
        let economy = &self.run.economy;
        let counters = economy.title_counters()?;
        let layers: Vec<_> = economy
            .bonds
            .values()
            .filter(|bond| bond.is_active)
            .map(|bond| bond.stack_persist_cnt.saturating_add(bond.stack_tmp_cnt))
            .collect();
        let balanced_bonds = layers.len() >= 8
            && matches!(
                (layers.iter().min(), layers.iter().max()),
                (Some(min), Some(max)) if max.saturating_sub(*min) <= 20
            );
        let equipped_elite_items = economy
            .characters
            .values()
            .flat_map(|unit| &unit.equip_inst_ids)
            .filter_map(|id| economy.equipment.get(id))
            .filter(|item| season["trapChessDataDict"][&item.chess_id]["isGolden"] == true)
            .count();
        let elite_lineup: BTreeSet<_> = economy
            .deployed()
            .filter(|unit| season["charChessDataDict"][&unit.chess_id]["isGolden"] == true)
            .map(|unit| unit.chess_id.as_str())
            .collect();
        let elite_lineup = elite_lineup.len() >= 3
            && elite_lineup.iter().any(|&id| {
                let normal = normal_id(season, id);
                int(&season["charShopChessDatas"][normal], "chessLevel") == 1
            });
        Some(titles::RegulationCandidate {
            active_layers: u64::try_from(super::super::super::effects::active_bond_layers(economy))
                .unwrap_or(0),
            balanced_bonds,
            help_kills: history.regulation.help_kills,
            equipment_obtained: counters.equipment_obtained,
            equipped_elite_items,
            funds_spent: counters.funds_spent,
            funds_lost: history.regulation.funds_lost,
            promotions: counters.character_promotions,
            elite_lineup,
            boss_damage: history.boss_damage,
            boss_max_hp: history.regulation.boss_max_hp,
            lifesavers: history.regulation.lifesavers.clone(),
        })
    }
}

impl Room {
    pub fn quit(
        &mut self,
        uid: &str,
        data: &AutoChessData,
        now: i64,
        business_now: i64,
    ) -> RuleResult {
        let time = RunTime {
            phase: now,
            business: business_now,
        };
        let index = self.index(uid)?;
        if !self.seats[index].alive() || self.phase.is_lobby() {
            return Ok(());
        }
        if self.template().season(data).is_err() {
            for seat in self.seats.iter_mut().filter(|seat| seat.alive()) {
                finish_after_boss(&mut seat.run, time, 1);
            }
            self.finalize(now);
            self.changed();
            return Ok(());
        }
        let others_alive = teammates(&self.seats, index).next().is_some();
        if others_alive && (self.matched || data.is_legacy()) && self.first_leave.is_none() {
            self.first_leave = Some(uid.to_owned());
        }
        let seat = &mut self.seats[index];
        seat.earns_rewards = !others_alive;
        finish(&mut seat.run, time, 1);
        if self.seats.iter().all(|seat| !seat.alive()) {
            self.finalize(now);
        } else if matches!(self.phase, RoomPhase::Battle | RoomPhase::HelpBattle) {
            self.advance_if_reported(data, time)?;
        } else if self.phase == RoomPhase::SpecialPreparation {
            if let Some(queue) = &self.special_queue {
                let current = usize::try_from(queue.curr_queue_index)
                    .ok()
                    .and_then(|cursor| queue.players_queue.get(cursor));
                if current.is_some_and(|entry| usize::from(entry.uid_index) == index) {
                    self.pick_special(data, None, None, now)?;
                }
            } else if self.all_ready() {
                self.finish_special_preparation(data, now)?;
            }
        } else if self.all_ready() {
            match self.phase {
                RoomPhase::Loading => self.prepare_round(data, now)?,
                RoomPhase::Preparation => self.start_battle(data, time)?,
                _ => {}
            }
        }
        self.changed();
        Ok(())
    }

    pub fn battle_http(
        &mut self,
        state: &mut PlayerState,
        uid: &str,
        action: &str,
        args: &Value,
    ) -> RuleResult<Value> {
        let index = self.index(uid)?;
        let run = &mut self.seats[index].run;
        if self.phase.is_lobby() || text(args, "sceneId") != run.scene_id {
            if action == "multiBattleFinish" {
                tracing::warn!(round = run.round, phase = ?self.phase, reason = "scene_or_phase",
                    "卫戍联合战报拒绝");
            }
            return Err(RuleError::bad_request("卫戍协议场景不匹配"));
        }
        if action == "multiBattleStart" {
            if run.refresh_report_login(state) {
                self.changed();
            }
            return Ok(json!({"result": 0, "battleId": self.seats[index].run.battle_id}));
        }
        if let Err(error) = validate_finish_report(run, args) {
            // Log only an allow-listed stage, never transport contents or identifiers.
            tracing::warn!(round = run.round, phase = ?self.phase,
                reason = finish_report_rejection_stage(&error), "卫戍联合战报拒绝");
            return Err(error);
        }
        if !run.finished_log {
            run.finished_log = true;
            self.changed();
        }
        Ok(dtnext_rules_core::report::empty_battle_finish())
    }

    pub fn settle_player(
        &self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
    ) -> RuleResult<Value> {
        let index = self.index(uid)?;
        let seat = &self.seats[index];
        if seat.alive() {
            return Ok(json!({"result":6, "gameSettleData":null}));
        }
        let activity = self.activity();
        let receipt = ["dnExt", "autochess", "settlements", activity];
        let origin = settlement::cooperative_wire_origin(
            package,
            data,
            &seat.run,
            self.id(),
            self.scene_id(),
        );
        if let Some(value) = state
            .get(&receipt)
            .filter(|value| value["gameId"] == seat.run.scene_id)
        {
            return Ok(settlement::same_room_cooperative_response(
                &value,
                origin.as_ref(),
            ));
        }
        let first_leave =
            self.first_leave.as_deref() == Some(uid) || (self.matched && seat.idle_exit);
        let participation = settlement::Participation {
            eligible: seat.earns_rewards,
            violation: first_leave,
        };
        let mut response =
            settlement::settle(state, package, data, &seat.run, Some(participation))?;
        if !data.is_legacy()
            && seat.earns_rewards
            && seat.run.game_code == 3
            && data
                .active_version(now)
                .is_some_and(|(active, _)| active == activity)
        {
            season::refresh(state, package, data, now)?;
        }
        let output = &mut response["gameSettleData"];
        let finished = self.phase == RoomPhase::Finished;
        output["gameFinished"] = json!(finished);
        // 换包后仍可按已保存的条款结算，但不能借用新包的称号目录。
        let titles = if let Some(season) = self.template().season(data).ok().filter(|_| finished) {
            let catalogue = &season["playerTitleDataDict"];
            if data.is_legacy() {
                let candidates: Vec<_> = self.seats.iter().map(Seat::title_candidate).collect();
                titles::award(catalogue, &candidates)
                    .into_iter()
                    .map(|title| title.into_iter().collect())
                    .collect()
            } else {
                let candidates: Vec<_> = self
                    .seats
                    .iter()
                    .map(|seat| seat.regulation_title_candidate(season))
                    .collect();
                titles::award_regulation(catalogue, &candidates)
            }
        } else {
            vec![Vec::new(); self.seats.len()]
        };
        output["teamInfo"] = json!(self.seats.iter().enumerate().map(|(position, member)| {
            json!({"uid":member.run.uid, "uidIndex":position, "channel":0, "passRound":member.run.pass_round,
                "gameCode": if member.alive() { 4 } else { member.run.game_code },
                "card": settlement::player_card(&member.run, member.trophy, &titles[position])})
        }).collect::<Vec<_>>());
        state.set_value(
            &receipt,
            settlement::cooperative_receipt(
                &response,
                self.id(),
                &seat.run.scene_id,
                origin.as_ref(),
            ),
        )?;
        state.set_value(
            &season::state_path(activity, &["scene", "lastMate"]),
            json!(self
                .member_ids()
                .filter(|other| *other != uid)
                .collect::<Vec<_>>()),
        )?;
        clear_team(state, activity)?;
        Ok(settlement::native_response(
            response,
            origin.is_some(),
            true,
        ))
    }

    pub fn acknowledge_settlement(&mut self, uid: &str) -> RuleResult {
        let index = self.index(uid)?;
        if !self.seats[index].settled {
            self.seats[index].settled = true;
            self.changed();
        }
        Ok(())
    }
}
