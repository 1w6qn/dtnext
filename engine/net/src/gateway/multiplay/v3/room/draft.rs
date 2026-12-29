use super::*;

impl Room {
    pub(super) fn start_show(&mut self, now: i64) {
        self.phase = SHOW;
        self.deadline = now + self.remaining_seconds();
        for member in self.members.values_mut() {
            member.load(&self.mode);
            member.state = 2;
        }
    }

    pub(super) fn start_picks(&mut self, now: i64) {
        self.phase = PICK;
        let mut players = self.members.values_mut();
        let (Some(a), Some(b)) = (players.next(), players.next()) else {
            return;
        };
        self.disputed = a
            .prefer
            .iter()
            .filter(|card| b.prefer.iter().any(|other| other.char_id == card.char_id))
            .map(|card| card.char_id.clone())
            .collect();
        let names_a: BTreeSet<_> = a.prefer.iter().map(|card| card.char_id.clone()).collect();
        let names_b: BTreeSet<_> = b.prefer.iter().map(|card| card.char_id.clone()).collect();
        a.remove_backup(|card| names_b.contains(&card.char_id));
        b.remove_backup(|card| names_a.contains(&card.char_id));
        a.state = 4;
        b.state = 4;
        self.pick_number = 0;
        self.picks = 0;
        self.must_pick = false;
        self.pick_starts = (OsRng.next_u32() % 2) as usize;
        self.set_turn(now);
    }

    fn set_turn(&mut self, now: i64) {
        const ROTATION: [usize; 4] = [0, 1, 1, 0];
        if self.disputed.is_empty() {
            self.begin_squad(now);
            return;
        }
        let side = self.pick_starts ^ ROTATION[self.pick_number % ROTATION.len()];
        self.turn = self.members.keys().nth(side).cloned();
        let consecutive = usize::from(
            side == (self.pick_starts ^ ROTATION[(self.pick_number + 1) % ROTATION.len()]),
        ) + 1;
        self.pick_max = consecutive.min(self.disputed.len()) as i8;
        self.picks = 0;
        self.pick_deadline = Some(Instant::now() + Duration::from_secs(20));
        self.pick_end = now + 20;
    }

    pub(super) fn choose_card(&mut self, uid: &str, id: i32, skip: bool, now: i64) -> io::Result<()> {
        if self.turn.as_deref() != Some(uid) {
            return Ok(());
        }
        if skip && !self.must_pick && self.disputed.len() >= 2 {
            self.pick_number += (self.pick_max - self.picks).max(1) as usize;
            self.must_pick = true;
            self.set_turn(now);
            return self.status();
        }
        if self.take_pick(Some(id), now) {
            self.status()?;
        }
        Ok(())
    }

    pub(super) fn take_pick(&mut self, requested: Option<i32>, now: i64) -> bool {
        let Some(uid) = self.turn.as_ref() else {
            return false;
        };
        let Some(card) = self.members.get(uid).and_then(|member| {
            member.prefer.iter().find(|card| {
                requested.is_none_or(|id| card.id == id) && self.disputed.contains(&card.char_id)
            })
        }) else {
            return false;
        };
        self.must_pick = false;
        let id = card.id;
        let char_id = card.char_id.clone();
        self.disputed.remove(&char_id);
        for (other, member) in &mut self.members {
            if other == uid {
                let mut out = Writer::new();
                out.write_i32(id);
                member.send(out.into_frame(620));
            } else {
                member.prefer.retain(|card| card.char_id != char_id);
            }
        }
        self.pick_number += 1;
        self.picks += 1;
        if self.picks >= self.pick_max || self.disputed.is_empty() {
            self.set_turn(now);
        }
        true
    }

    fn begin_squad(&mut self, now: i64) {
        self.phase = SQUAD;
        self.turn = None;
        self.pick_deadline = None;
        self.pick_end = 0;
        self.deadline = now + self.remaining_seconds();
        let verify2 = self.verify2();
        let mut players = self.members.values_mut();
        let (Some(a), Some(b)) = (players.next(), players.next()) else {
            return;
        };
        let shared: BTreeSet<_> = a
            .backup
            .iter()
            .filter(|card| b.backup.iter().any(|other| other.char_id == card.char_id))
            .map(|card| card.char_id.clone())
            .collect();
        let award_a: BTreeSet<_> = shared
            .iter()
            .filter(|_| OsRng.next_u32() % 2 == 0)
            .cloned()
            .collect();
        a.remove_backup(|card| shared.contains(&card.char_id) && !award_a.contains(&card.char_id));
        b.remove_backup(|card| award_a.contains(&card.char_id));
        for member in [&mut *a, &mut *b] {
            member.backup.shuffle(&mut OsRng);
            if verify2 || member.prefer.len() + member.backup.len() > member.squad_max {
                let remaining = if verify2 { member.squad_min } else { member.squad_max }
                    .saturating_sub(member.prefer.len());
                member.backup.truncate(member.backup.len().div_ceil(2).max(remaining));
            }
        }
        let mut reserved: BTreeSet<_> = a
            .candidates()
            .chain(b.candidates())
            .map(|card| card.char_id.clone())
            .collect();
        let allocation = if OsRng.next_u32() % 2 == 0 {
            [a, b]
        } else {
            [b, a]
        };
        for member in allocation {
            member.allocate_temporary(&mut reserved);
            member.selected = member.candidates().take(member.squad_max).cloned().collect();
        }
    }

    pub(super) fn start_scene(&mut self, now: i64) -> io::Result<()> {
        if self.phase != SQUAD
            || self.active_scene().is_some()
            || !self.both_online()
            || self
                .members
                .values()
                .any(|member| !member.has_valid_squad())
        {
            return Ok(());
        }
        self.phase = IN_BATTLE;
        self.continued.clear();
        for member in self.members.values_mut() {
            member.state = 7;
            member.likes = false;
        }
        self.scenes.push(Scene::new(self, now));
        for (uid, member) in &self.members {
            member.send(wire::scene_ticket(self, uid)?);
        }
        self.status()
    }

    pub(super) fn choose_stage(&mut self, random: i8, stage: &str) -> Option<()> {
        let profile = &self.members.get(&self.owner)?.profile;
        let (mode, selected) = if random == 0 {
            self.stages.iter().find_map(|(mode, pool)| {
                (pool.iter().any(|candidate| candidate == stage)
                    && profile["stageSelection"][mode]
                        .as_array()
                        .is_some_and(|allowed| allowed.iter().any(|candidate| candidate == stage)))
                .then(|| (mode.clone(), stage.to_owned()))
            })?
        } else {
            let pool: Vec<_> = self
                .stages
                .iter()
                .filter(|(mode, _)| random_difficulty(profile, mode) == random
                    && (!self.verify2() || mode.starts_with("mode_normal_")))
                .flat_map(|(mode, stages)| stages.iter().map(move |stage| (mode, stage)))
                .collect();
            let (mode, stage) = pool.choose(&mut OsRng)?;
            ((*mode).clone(), (*stage).clone())
        };
        self.mode = mode;
        self.stage = selected;
        self.random_stage = random;
        for member in self.members.values_mut() {
            member.load(&self.mode);
            member.state = 0;
        }
        Some(())
    }

    pub fn selectable_stages(&self) -> Vec<&str> {
        let Some(owner) = self.members.get(&self.owner) else {
            return Vec::new();
        };
        self.stages
            .iter()
            .flat_map(|(mode, eligible)| {
                owner.profile["stageSelection"][mode]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|stage| eligible.iter().any(|candidate| candidate == stage))
            })
            .collect()
    }
}
