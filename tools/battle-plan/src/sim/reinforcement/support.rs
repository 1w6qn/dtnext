use super::*;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Request {
    due: u32,
    parent: Source,
    key: &'static str,
    to: u16,
}

impl Request {
    pub(super) fn stamp(self, push: &mut impl FnMut(u64)) {
        self.parent.stamp(push);
        push((self.due as u64) << 16 | u64::from(self.to));
        for &b in self.key.as_bytes() {
            push(b as u64);
        }
    }
}

#[derive(Clone, Default, Serialize)]
pub(in crate::sim) struct Afflictions {
    erosion: Hp,
    immunity_until: u32,
    pub armor_loss: i32,
    weakened_until: u32,
    factor: f32,
}

impl Afflictions {
    pub(in crate::sim) fn multiplier(&self, tick: u32) -> f32 {
        if tick < self.weakened_until {
            self.factor
        } else {
            1.
        }
    }

    pub(in crate::sim) fn stamp(&self, push: &mut impl FnMut(u64)) {
        if self.erosion > 0 || self.immunity_until != 0 || self.weakened_until != 0 {
            push(self.erosion.raw() as u64);
            push(self.armor_loss as u64);
            push((self.immunity_until as u64) << 32 | self.weakened_until as u64);
            push(self.factor.to_bits() as u64);
        }
    }
}

impl Target {
    pub(in crate::sim) fn approaching(&self) -> bool {
        self.summons
            .as_ref()
            .is_some_and(|d| d.destination.is_some())
    }
}

impl World {
    pub(in crate::sim) fn set_hangar(&mut self, s: &Stage, cell: u16, active: bool) {
        let pads = &mut self.reinforcements.hangars;
        if active {
            pads.insert(cell);
        } else {
            pads.remove(&cell);
        }
        self.triggered.add(Flag::Hangar);
        record!(self.journal,"kind":"hangar","position":s.board.rc(cell),"active":active);
    }

    fn request_support(&mut self, parent: Source, key: &'static str, to: u16) {
        let due = self.tick.saturating_add(2 * FPS);
        self.reinforcements.requests.push(Request {
            due,
            parent,
            key,
            to,
        });
        self.triggered.add(Flag::AirRequest);
        record!(self.journal,"kind":"air_request","unit":format!("e:{}",parent.ordinal),"key":key,"cell":to,"due":due);
    }

    pub(in crate::sim) fn call_strike(&mut self, s: &Stage, i: usize, cell: u16) -> bool {
        let e = &mut self.active[i];
        let Some(Spawning::Hangar { child, cast, .. }) = s.enemies[e.spawn.enemy].spawning else {
            return false;
        };
        let state = e.summons.as_mut().unwrap();
        if state.attack_called || self.reinforcements.hangars.is_empty() {
            return false;
        }
        state.attack_called = true;
        if let Some(delay) = cast {
            e.ready = self.tick.saturating_add(delay);
            e.movement = e.movement.saturating_add(delay);
        }
        let parent = Source::new(e);
        self.request_support(parent, child, cell);
        cast.is_some()
    }

    pub(in crate::sim) fn call_defense(&mut self, s: &Stage, i: usize) {
        let e = &mut self.active[i];
        let Some(Spawning::Hangar {
            defense: Some(child),
            hp_ratio: Some(ratio),
            ..
        }) = s.enemies[e.spawn.enemy].spawning
        else {
            return;
        };
        if e.hp.as_f32() > e.stats.max_hp as f32 * ratio || self.reinforcements.hangars.is_empty() {
            return;
        }
        let state = e.summons.as_mut().unwrap();
        if state.defense_called {
            return;
        }
        state.defense_called = true;
        let cell = e.cell(s);
        let parent = Source::new(e);
        self.request_support(parent, child, cell);
    }

    pub(super) fn dispatch(&mut self, s: &Stage) -> Result<()> {
        while self
            .reinforcements
            .requests
            .first()
            .is_some_and(|v| v.due <= self.tick)
        {
            let request = self.reinforcements.requests.remove(0);
            let Some(&from) = self
                .reinforcements
                .hangars
                .iter()
                .min_by_key(|&&cell| s.board.distance2(request.to, cell))
            else {
                record!(self.journal,"kind":"air_cancel","unit":format!("e:{}",request.parent.ordinal),"key":request.key);
                continue;
            };
            self.summon_enemy(
                s,
                request.parent,
                request.key,
                Route::Air {
                    from,
                    to: request.to,
                },
            )?;
        }
        Ok(())
    }

    pub(super) fn support_speed(&self, s: &Stage) -> f32 {
        self.active
            .iter()
            .filter(|e| e.hp > 0 && e.cell(s) != HIDDEN)
            .filter_map(|e| {
                if let Some(Spawning::Hangar { move_speed, .. }) = s.enemies[e.spawn.enemy].spawning
                {
                    move_speed
                } else {
                    None
                }
            })
            .fold(1., f32::max)
    }

    pub(super) fn apply_cover(&mut self, s: &Stage) {
        let cover: Vec<_> = self
            .active
            .iter()
            .filter_map(|e| {
                if e.hp <= 0 || e.approaching() || e.cell(s) == HIDDEN {
                    return None;
                }
                let def = &s.enemies[e.spawn.enemy];
                let Spawning::Drone {
                    defense_bonus: Some(defense),
                    regen: Some(regen),
                    ..
                } = def.spawning?
                else {
                    return None;
                };
                Some((e.spawn.ordinal, e.position, def.radius, defense, regen))
            })
            .collect();
        for e in &mut self.active {
            let mut escort = Escort::default();
            if e.hp > 0 && e.cell(s) != HIDDEN && !s.enemies[e.spawn.enemy].civilian() {
                for &(id, center, radius, defense, regen) in &cover {
                    if id != e.spawn.ordinal && e.overlaps(s, center, radius) {
                        escort.defense = escort.defense.max(defense.round() as i32);
                        escort.regen = escort.regen.max(regen);
                        self.triggered.add(Flag::DroneCover);
                    }
                }
            }
            if e.escort.regen != escort.regen || escort.regen > 0. {
                e.regeneration.set_rate(
                    e.stats
                        .regen_raw
                        .saturating_add(health::fixed(escort.regen)),
                );
            }
            e.escort = escort;
        }
    }

    pub(in crate::sim) fn support_hit(
        &mut self,
        s: &Stage,
        source: Source,
        index: usize,
        power: i32,
    ) {
        let u = &mut self.units[index];
        if u.hp <= 0 {
            return;
        }
        let status = &mut u.afflictions;
        match s.enemies[source.enemy].spawning {
            Some(Spawning::Drone {
                defense_down: Some(factor),
                duration: Some(duration),
                ..
            }) => {
                status.weakened_until = self.tick.saturating_add(duration);
                status.factor = factor;
                record!(self.journal,"kind":"air_weaken","unit":format!("a:{index}"),"source":format!("e:{}",source.ordinal),"until":status.weakened_until,"factor":factor);
            }
            Some(Spawning::Synut { erosion_ratio, .. }) if self.tick >= status.immunity_until => {
                self.triggered.add(Flag::Erosion);
                status.erosion = status.erosion.plus(Hp::from(power).scaled(erosion_ratio));
                record!(self.journal,"kind":"erosion","unit":format!("a:{index}"),"source":format!("e:{}",source.ordinal),"value":status.erosion);
                if status.erosion >= 1000 {
                    self.triggered.add(Flag::ErosionBurst);
                    status.erosion = Hp::ZERO;
                    status.armor_loss += 100;
                    status.immunity_until = self.tick.saturating_add(10 * FPS);
                    let hit = damage(800, self.defense(s, index), 0, Effect::Physical);
                    self.take_damage(s, index, hit);
                    record!(self.journal,"kind":"erosion_burst","unit":format!("a:{index}"),"amount":hit,"hp":self.units[index].hp);
                    if self.units[index].hp == 0 {
                        self.defeat_operator(s, index);
                    }
                }
            }
            _ => {}
        }
    }
}
