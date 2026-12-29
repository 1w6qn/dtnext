use super::*;

impl Game {
    pub(super) fn npcs(&self) -> Vec<String> {
        self.seats
            .iter()
            .filter(|(_, seat)| seat.npc)
            .map(|(uid, _)| uid.clone())
            .collect()
    }

    pub(super) fn enter(&mut self, mode: &Mode, now: Instant) {
        self.phase = Phase::Entry;
        self.index = 0;
        self.round_seed = (OsRng.next_u32()).max(1);
        self.seeds.push(self.round_seed);
        self.deadline = now + seconds(mode.entry_seconds);
        for seat in self.seats.values_mut() {
            seat.standing.enter_round(mode, self.round);
            seat.result = None;
            seat.wager = Wager::default();
            seat.wager_at = None;
            seat.npc_wagers.clear();
            seat.wager_ts = 0;
        }
    }

    pub(super) fn report_npc_wager(&mut self, mode: &Mode, reporter: &str, npc: &str, wager: Wager) -> bool {
        if !self
            .seats
            .get(reporter)
            .is_some_and(|seat| seat.entered && !seat.quit)
        {
            return false;
        }
        let observers = self
            .seats
            .values()
            .filter(|seat| !seat.npc && seat.entered && !seat.quit)
            .count();
        let Some(npc) = self.seats.get_mut(npc).filter(|seat| seat.npc) else {
            return false;
        };
        let Some(wager) = npc.standing.validate_bet(mode, self.round, wager) else {
            return false;
        };
        if npc.npc_wagers.contains_key(reporter) {
            return false;
        }
        npc.npc_wagers.insert(reporter.to_owned(), wager);
        let consensus = npc
            .npc_wagers
            .values()
            .filter(|candidate| **candidate == wager)
            .count();
        if consensus * 2 > observers {
            npc.wager = wager;
            npc.wager_at = Some(Instant::now());
            npc.wager_ts = wire_now();
            return true;
        }
        false
    }

    pub(super) fn prepare_wagers(&mut self, mode: &Mode) {
        for (index, seat) in self.seats.values_mut().enumerate() {
            if seat.quit || seat.standing.funds == 0 {
                continue;
            }
            if seat.wager_at.is_none() && (seat.npc || mode.kind == ModeKind::Stand) {
                let value = self
                    .round_seed
                    .wrapping_mul(1_664_525)
                    .wrapping_add((index as u32 + 1).wrapping_mul(1_013_904_223))
                    .rotate_left(11);
                let choice = Wager {
                    side: 1 + (value & 1) as u8,
                    all_in: false,
                };
                seat.wager = seat
                    .standing
                    .validate_bet(mode, self.round, choice)
                    .unwrap_or_default();
            }
        }
    }

    pub(super) fn reported_result(&self, timeout: bool) -> Option<u8> {
        let mut votes = [0usize; 4];
        let mut eligible = 0;
        for seat in self
            .seats
            .values()
            .filter(|seat| !seat.npc && !seat.quit && seat.entered)
        {
            eligible += 1;
            if let Some(side) = seat.result {
                votes[side as usize] += 1;
            }
        }
        (1..=3)
            .find(|&side| votes[side] * 2 > eligible)
            .map(|side| side as u8)
            .or_else(|| (timeout || eligible == 0).then_some(0))
    }

    pub(super) fn settle(&mut self, mode: &Mode, result: u8) {
        self.sides.push(result);
        for seat in self.seats.values_mut().filter(|seat| !seat.quit) {
            if seat.standing.funds == 0 || result == 0 {
                seat.standing.settle(mode, self.round, result, seat.wager);
                continue;
            }
            let cost = mode
                .bet_scores
                .get(self.round as usize)
                .copied()
                .unwrap_or(0);
            let forced = seat.wager.all_in && i64::from(seat.standing.funds) < cost;
            let correct_before = seat.standing.correct;
            let choice = if seat.wager.all_in {
                2
            } else if matches!(seat.wager.side, 1 | 2) {
                1
            } else {
                0
            };
            seat.choices.push(choice);
            seat.standing.settle(mode, self.round, result, seat.wager);
            seat.forced_all_in_win |= forced && seat.standing.correct > correct_before;
            seat.all_in_eliminated |= seat.wager.all_in && seat.standing.funds == 0;
        }
    }

    pub(super) fn step(&self, index: u32) -> Step {
        Step {
            index,
            duration: 100,
            check_seq: -1,
            round: self.round,
        }
    }

    pub(super) fn next_step(&mut self) -> Step {
        let step = self.step(self.index);
        self.index += 1;
        step
    }

    pub(super) fn steps_from(&self, seq: i32) -> Vec<Step> {
        let start = seq.max(0) as u32;
        if self.index.saturating_sub(start) > 128 {
            // 客户端会以内插补齐两个历史步之间的空洞。当前步长固定，且没有同步操作。
            return vec![self.step(start), self.step(self.index - 1)];
        }
        (start..self.index).map(|index| self.step(index)).collect()
    }

    pub(super) fn client_state(&self, viewer: &str, final_seconds: i64) -> ClientState {
        let entry = (self.phase != Phase::Loading).then(|| Entry {
            seed: self.round_seed,
            seed_history: self
                .seeds
                .iter()
                .take(self.round as usize)
                .copied()
                .collect(),
            side_history: self
                .sides
                .iter()
                .take(self.round as usize)
                .copied()
                .collect(),
        });
        let bets = if matches!(self.phase, Phase::Bet | Phase::Battle) {
            let visible = self.phase == Phase::Battle
                || self.deadline.saturating_duration_since(Instant::now()) > seconds(final_seconds);
            self.seats
                .iter()
                .filter(|(uid, seat)| {
                    !seat.quit && seat.wager.side != 0 && (visible || *uid == viewer)
                })
                .map(|(uid, seat)| Bet {
                    uid: uid.clone(),
                    side: seat.wager.side,
                    all_in: seat.wager.all_in,
                    streak: seat.standing.streak,
                    update_ts: seat.wager_ts,
                })
                .collect()
        } else {
            Vec::new()
        };
        let leaderboard = if matches!(self.phase, Phase::Settle | Phase::Finish) {
            self.seats
                .iter()
                .map(|(uid, seat)| {
                    let standing = &seat.standing;
                    Leader {
                        uid: uid.clone(),
                        old_money: standing.last.old,
                        new_money: standing.last.new,
                        max_round: standing.survived,
                        streak: standing.streak,
                        result: standing.last.result,
                        bet: standing.last.bet,
                        shield_state: standing.shield,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        ClientState {
            state: self.phase as u8,
            round: self.round,
            end_ts: wire_deadline(self.deadline),
            entry,
            bets,
            leaderboard,
        }
    }

    pub(super) fn rank_list(
        &self,
        mode: &Mode,
        members: &BTreeMap<String, Member>,
        viewer: &str,
    ) -> Vec<Value> {
        let mut scores: Vec<_> = self
            .seats
            .iter()
            .filter(|(_, seat)| seat.entered)
            .map(|(uid, seat)| (uid, seat.standing.score(mode.kind), seat.npc))
            .collect();
        scores.sort_by(|(a, sa, _), (b, sb, _)| sb.cmp(sa).then_with(|| a.cmp(b)));
        let mut previous = None;
        let mut rank = 0;
        scores
            .into_iter()
            .enumerate()
            .map(|(index, (uid, score, npc))| {
                if previous != Some(score) {
                    rank = index + 1;
                    previous = Some(score);
                }
                let mut item =
                    json!({"id":uid,"rank":rank,"score":score,"isPlayer":u8::from(uid == viewer)});
                if !npc {
                    item["playerBrief"] = members
                        .get(uid)
                        .map(|member| member.profile.clone())
                        .unwrap_or(Value::Null);
                }
                item
            })
            .collect()
    }
}
