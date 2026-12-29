use super::*;

impl Room {
    pub(super) fn start_briefing(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        time: RunTime,
    ) -> RuleResult {
        let run = self.template();
        if run.is_regulation() {
            self.combat_limits = run
                .rounds
                .iter()
                .map(|(&index, round)| {
                    round
                        .regulation_battle_seconds(index)
                        .map(|seconds| (index, seconds))
                        .or_internal("unsupported Regulation combat round timing")
                })
                .collect::<RuleResult<_>>()?;
        }
        self.matched = self.auto_match
            || self
                .seats
                .iter()
                .any(|seat| seat.joined_by_search || seat.search_range.is_some());
        self.phase = RoomPhase::Briefing;
        self.deadline = time
            .phase
            .saturating_add(enter_seconds(package, data, "INFO_CHECK")?);
        for seat in &mut self.seats {
            seat.search_range = None;
            seat.ready = false;
            seat.run.start_ts = time.business;
            seat.run.phase = Phase::Briefing;
        }
        Ok(())
    }

    pub(super) fn start_strategy(&mut self, package: &Package, data: &AutoChessData, now: i64) -> RuleResult {
        let duration = enter_seconds(package, data, "BAND_CHECK")?;
        if self.template().is_regulation() {
            use rand::seq::SliceRandom;
            self.seats.shuffle(&mut StdRng::seed_from_u64(self.seed));
        }
        self.phase = RoomPhase::Strategy;
        self.strategy_cursor = 0;
        self.deadline = now.saturating_add(duration);
        for seat in &mut self.seats {
            seat.run.phase = Phase::Strategy;
        }
        Ok(())
    }

    pub(super) fn choose_strategy(
        &mut self,
        package: &Package,
        data: &AutoChessData,
        now: i64,
        band: &str,
    ) -> RuleResult {
        let season = self.template().season(data)?;
        let bands = rows(season, "bandDataListDict")?;
        let used = |id: &str| self.seats.iter().any(|seat| seat.run.band_id == id);
        let run = &self.seats[self.strategy_cursor].run;
        let candidate = if band.is_empty() {
            timeout_strategy(
                run,
                self.strategy_cursor,
                bands
                    .iter()
                    .filter(|(id, row)| !used(id) && band_allowed(run, id, row)),
            )
            .map(|(id, _)| id.as_str())
            .or_internal("卫戍协议可选策略不足")?
        } else if used(band) {
            return Err(RuleError::bad_request("策略已被同盟成员选用"));
        } else {
            band
        };
        choose_strategy(
            &mut self.seats[self.strategy_cursor].run,
            package,
            data,
            season,
            candidate,
            now,
        )?;
        if let Some(cursor) = self.next_strategy() {
            self.strategy_cursor = cursor;
            self.deadline = now.saturating_add(enter_seconds(package, data, "BAND_CHECK")?);
        } else if data.is_legacy() {
            self.start_loading(data, now)?;
        } else {
            self.phase = RoomPhase::Diy;
            self.deadline = now.saturating_add(enter_seconds(package, data, "CUSTOM_CHECK")?);
            for seat in &mut self.seats {
                seat.ready = false;
            }
        }
        Ok(())
    }

    pub(super) fn next_strategy(&self) -> Option<usize> {
        (1..=self.seats.len())
            .map(|offset| (self.strategy_cursor + offset) % self.seats.len())
            .find(|&index| self.seats[index].run.band_id.is_empty())
    }

    pub(super) fn start_loading(&mut self, data: &AutoChessData, now: i64) -> RuleResult {
        let season = self.template().season(data)?;
        for seat in &mut self.seats {
            if seat.run.phase == Phase::Diy {
                select_diy(&mut seat.run, season, &json!([]))?;
            }
            seat.diy_origin = None;
            seat.ready = false;
        }
        self.phase = RoomPhase::Loading;
        self.deadline = now.saturating_add(data.match_seconds());
        Ok(())
    }

    pub(super) fn expire_loading(&mut self, data: &AutoChessData, time: RunTime) -> RuleResult {
        for seat in &mut self.seats {
            if seat.alive() && !seat.ready {
                finish(&mut seat.run, time, 1);
                seat.earns_rewards = false;
            }
        }
        self.prepare_round(data, time.phase)
    }

    pub(super) fn all_ready(&self) -> bool {
        active_seats(&self.seats).all(|(_, seat)| seat.ready)
    }

    pub(super) fn prepare_round(&mut self, data: &AutoChessData, now: i64) -> RuleResult {
        let season = self.template().season(data)?;
        let mut deadline = None;
        let mut special = false;
        for index in 0..self.seats.len() {
            Self::refresh_character_stock(&mut self.seats, index, season);
            Self::refresh_equipment_stock(&mut self.seats, index);
            let seat = &mut self.seats[index];
            if seat.alive() {
                prepare_round_economy(&mut seat.run, data, season)?;
            }
            seat.ready = false;
            seat.report = None;
            seat.reconnect_checkpoint = None;
            seat.waiting_after_self_report = false;
            seat.operated = false;
        }
        self.help = None;
        self.special_queue = None;
        for index in 0..self.seats.len() {
            if self.seats[index].alive() {
                Self::refresh_character_stock(&mut self.seats, index, season);
            }
        }
        for index in 0..self.seats.len() {
            if !self.seats[index].alive() {
                continue;
            }
            Self::refresh_equipment_stock(&mut self.seats, index);
            let choices = if let Some(shared) = &self.special_queue {
                Some(shared.clone())
            } else {
                let run = &self.seats[index].run;
                let others = teammates(&self.seats, index).map(|(_, seat)| &seat.run);
                let choices =
                    round_special(run, data, season, std::iter::once(run).chain(others), now)?;
                if let Some(event) = &choices {
                    if data.is_legacy() || SpecialPreparation::round_robin(season, &event.sp_id) {
                        self.special_queue = Some(event.clone());
                    }
                }
                choices
            };
            let run = &mut self.seats[index].run;
            special |= choices.is_some();
            enter_preparation(run, choices, now);
            deadline = Some(run.deadline);
        }
        if let Some(shared) = &mut self.special_queue {
            shared.players_queue = self
                .seats
                .iter()
                .enumerate()
                .filter(|(_, seat)| seat.run.phase == Phase::SpecialPreparation)
                .map(
                    |(index, _)| super::super::super::special_preparation::PreparationPlayer {
                        uid_index: index as u8,
                        choice: -1,
                    },
                )
                .collect();
            shared.is_coop_selection = true;
        }
        self.deliver_beacon_gifts(data, season)?;
        if let Some(deadline) = deadline {
            self.phase = if special {
                RoomPhase::SpecialPreparation
            } else {
                RoomPhase::Preparation
            };
            self.deadline = deadline;
        } else {
            self.finalize(now);
        }
        Ok(())
    }

    pub(super) fn pick_special(
        &mut self,
        data: &AutoChessData,
        actor: Option<usize>,
        slot: Option<u8>,
        now: i64,
    ) -> RuleResult {
        let season = self.template().season(data)?;
        let queue = self
            .special_queue
            .as_mut()
            .or_internal("缺少卫戍协议联合机变队列")?;
        let cursor = usize::try_from(queue.curr_queue_index)
            .map_err(|_| RuleError::bad_request("卫戍协议联合机变已结束"))?;
        let index = queue
            .players_queue
            .get(cursor)
            .map(|entry| usize::from(entry.uid_index))
            .filter(|&index| index < self.seats.len())
            .or_internal("卫戍协议联合机变席位无效")?;
        RuleError::reject_if(
            actor.is_some_and(|actor| actor != index),
            "尚未轮到本席位选择机变",
        )?;
        let taken: BTreeSet<_> = queue
            .players_queue
            .iter()
            .filter_map(|entry| u8::try_from(entry.choice).ok())
            .collect();
        RuleError::reject_if(
            slot.is_some_and(|slot| taken.contains(&slot)),
            "机变选项已经被选走",
        )?;
        Self::refresh_equipment_stock(&mut self.seats, index);
        let seat = &mut self.seats[index];
        if seat.run.phase == Phase::SpecialPreparation {
            if slot.is_none() {
                seat.run
                    .special_preparation
                    .as_mut()
                    .expect("special preparation exists")
                    .options
                    .retain(|option| !taken.contains(&option.slot_id));
            }
            seat.complete_special(data, season, slot, now)?;
            queue.players_queue[cursor].choice = seat
                .run
                .special_preparation
                .as_ref()
                .map_or(-1, |special| special.players_queue[0].choice);
        }
        let next = (cursor + 1..queue.players_queue.len()).find(|&next| {
            self.seats
                .get(usize::from(queue.players_queue[next].uid_index))
                .is_some_and(|seat| seat.run.phase == Phase::SpecialPreparation)
        });
        if let Some(next) = next {
            let next_seat = usize::from(queue.players_queue[next].uid_index);
            let seconds =
                SpecialPreparation::pick_seconds(season, &self.seats[next_seat].run.mode_id)?;
            queue.curr_queue_index = next as i8;
            self.deadline = now.saturating_add(seconds);
            queue.fin_ts = self.deadline;
        } else {
            queue.curr_queue_index = -1;
            self.finish_special_preparation(data, now)?;
        }
        Ok(())
    }

    pub(super) fn finish_special_preparation(&mut self, data: &AutoChessData, now: i64) -> RuleResult {
        let season = self.template().season(data)?;
        for index in 0..self.seats.len() {
            Self::refresh_equipment_stock(&mut self.seats, index);
            let seat = &mut self.seats[index];
            if seat.run.phase == Phase::SpecialPreparation {
                seat.complete_special(data, season, None, now)?;
            }
            if seat.alive() {
                seat.run.deadline =
                    now.saturating_add(seat.run.rounds[&seat.run.round].preparation_seconds);
                self.deadline = seat.run.deadline;
                seat.ready = false;
            }
        }
        // 已选槽位不会因退出而释放。保留其全队战术，个人战术只发给仍在场的选择者。
        let tactics: Vec<_> = self
            .seats
            .iter_mut()
            .enumerate()
            .filter_map(|(source, seat)| {
                let id = seat
                    .run
                    .special_preparation
                    .as_mut()?
                    .take_pending_tactic()?;
                let team = season["effectBuffInfoDataDict"][&id][0]["key"]
                    .as_str()
                    .is_some_and(|key| key.starts_with("global_special_choice_"));
                Some((source, team, id))
            })
            .collect();
        for index in 0..self.seats.len() {
            let mut rewards = tactics
                .iter()
                .filter(|(source, team, _)| *team || *source == index)
                .peekable();
            if !self.seats[index].alive() || rewards.peek().is_none() {
                continue;
            }
            // 前一席的驰援与列装奖励（含满仓待领）已占用共享库存。
            Self::refresh_character_stock(&mut self.seats, index, season);
            Self::refresh_equipment_stock(&mut self.seats, index);
            let (context, effects, economy) = self.seats[index].run.effect_parts(data, season);
            for (_, _, id) in rewards {
                super::super::super::special_preparation::apply_tactic(
                    &context,
                    economy,
                    Some(&mut *effects),
                    id,
                )?;
            }
        }
        // 驰援触发晋升后，可能已有空位接收本轮待领的信标赠送。
        self.retry_beacon_gifts(data, season, None)?;
        self.phase = RoomPhase::Preparation;
        Ok(())
    }
}
