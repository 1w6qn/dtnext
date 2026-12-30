use super::*;
use crate::map::terrain::Infection;
use frames::Flag;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Wind {
    pub device: u16,
    pub check: u32,
    pub delta: f32,
}

impl Target {
    pub(super) fn ground_cell(&self, s: &Stage) -> u16 {
        if self.air(s) { HIDDEN } else { self.cell(s) }
    }

    fn wind_tick(&mut self, s: &Stage, tick: u32, triggered: &mut frames::Triggered) {
        let cell = self.cell(s);
        if cell == HIDDEN || self.hp <= 0 {
            self.wind.clear();
            return;
        }
        let sources = &s.board.tiles[usize::from(cell)].blowers;
        self.wind
            .retain(|buff| sources.iter().any(|(origin, _)| *origin == buff.device));
        for &(device, field) in sources {
            // 从进入该装置范围开始计时，跨越同一股气流内的格子不重启计时。
            let Some(buff) = self.wind.iter_mut().find(|b| b.device == device) else {
                self.wind.push(Wind {
                    device,
                    check: tick.saturating_add(9),
                    delta: 0.,
                });
                continue;
            };
            if tick < buff.check {
                continue;
            }
            buff.check = tick.saturating_add(9);
            let v = self.velocity;
            if v.row == 0. && v.col == 0. {
                continue;
            }
            // MapUtil.ParseDirection 按上、右、下、左选点积严格更大的方向。
            let mut best = f32::NEG_INFINITY;
            let mut dir = Facing::Up;
            for (candidate, dot) in [
                (Facing::Up, v.row),
                (Facing::Right, v.col),
                (Facing::Down, -v.row),
                (Facing::Left, -v.col),
            ] {
                if dot > best {
                    best = dot;
                    dir = candidate;
                }
            }
            buff.delta = field.speed[field.relative(dir)];
            triggered.add(Flag::WindSpeed);
        }
    }
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Exposure {
    pub attack: f32,
    pub speed: f32,
    cell: u16,
    damage: i32,
    until: u32,
    next: u32,
}

impl Exposure {
    pub(super) fn enter(cell: u16, effect: &Infection, tick: u32) -> Self {
        Self {
            cell,
            attack: effect.attack,
            speed: effect.speed,
            damage: effect.damage,
            until: tick.saturating_add(effect.duration),
            next: tick.saturating_add(FPS),
        }
    }
    pub(super) fn stamp(&self, mut push: impl FnMut(u64)) {
        push(self.cell as u64);
        push((self.next as u64) << 32 | self.until as u64);
    }
    pub(super) fn update(current: &mut Option<Self>, t: u32) -> i32 {
        let Some(exposure) = current.as_mut() else {
            return 0;
        };
        let amount = if t == exposure.next {
            exposure.next = t.saturating_add(FPS);
            exposure.damage
        } else {
            0
        };
        if t >= exposure.until {
            *current = None;
        }
        amount
    }
}

impl World {
    pub(super) fn enter_tile(&mut self, s: &Stage) {
        let j = self.units.len() - 1;
        let u = &mut self.units[j];
        let cell = u.pick.cell;
        let tile = &s.board.tiles[cell as usize].terrain;
        if tile.heal_ratio > 0. {
            self.triggered.add(Flag::HealingTile);
        }
        if tile.defense != 0 {
            self.triggered.add(Flag::DefenseTile);
        }
        if let Some(effect) = &tile.infection {
            self.triggered.add(Flag::Infection);
            u.infection = Some(Exposure::enter(cell, effect, self.tick));
            record!(self.journal,"kind":"infection","unit":format!("a:{j}"),"effect":u.infection);
        }
    }

    pub(super) fn terrain_damage(&mut self, s: &Stage, j: usize, amount: i32, kind: &str) {
        if self.units[j].switching() {
            return;
        }
        self.take_damage(s, j, amount.into());
        let u = &self.units[j];
        record!(self.journal,"kind":kind,"unit":format!("a:{j}"),"amount":amount,"hp":u.hp);
        if u.hp == 0 {
            self.defeat_operator(s, j);
        }
    }

    fn infection_tick(&mut self, s: &Stage) {
        for j in 0..self.units.len() {
            if self.units[j].hp <= 0 {
                continue;
            }
            let damage = Exposure::update(&mut self.units[j].infection, self.tick);
            if damage > 0 {
                self.terrain_damage(s, j, damage, "infection_damage");
            }
        }
        for e in &mut self.active {
            if e.hp <= 0 || s.enemies[e.spawn.enemy].immune_damage || e.air(s) {
                continue;
            }
            let damage = Exposure::update(&mut e.infection, self.tick);
            if damage > 0 {
                let damage = e.single_damage(s, damage.into());
                e.lose_hp(s, damage);
                record!(self.journal,"kind":"infection_damage","unit":format!("e:{}",e.spawn.ordinal),"amount":damage,"hp":e.hp);
            }
            let cell = e.cell(s);
            if cell == HIDDEN {
                e.contact = None;
            } else if e.contact != Some(cell) {
                if let Some(effect) = &s.board.tiles[cell as usize].terrain.infection {
                    self.triggered.add(Flag::Infection);
                    e.contact = Some(cell);
                    e.infection = Some(Exposure::enter(cell, effect, self.tick));
                    record!(self.journal,"kind":"infection","unit":format!("e:{}",e.spawn.ordinal),"effect":e.infection);
                } else {
                    e.contact = None;
                }
            }
        }
    }

    pub(super) fn deployment_loss(&mut self, s: &Stage, index: usize) {
        if let Some(ratio) = s.rules.environment.deployment_loss {
            self.triggered.add(Flag::DeployLoss);
            let amount = (self.units[index].max_hp as f32 * ratio).round() as i32;
            self.terrain_damage(s, index, amount, "deployment_loss");
        }
    }

    fn periodic_damage(&mut self, s: &Stage) {
        let Some(a) = &s.rules.environment.periodic else {
            return;
        };
        if self.tick == 0 || !self.tick.is_multiple_of(a.every) {
            return;
        }
        for i in 0..self.units.len() {
            if self.units[i].hp > 0 {
                self.triggered.add(Flag::PeriodicDamage);
                self.terrain_damage(s, i, a.amount, "periodic_damage");
            }
        }
        for (i, summon) in self.summons.iter_mut().enumerate() {
            if summon.hp > 0 {
                self.triggered.add(Flag::PeriodicDamage);
                summon.hurt(i, a.amount, "periodic_damage", &mut self.journal);
            }
        }
    }

    pub(super) fn terrain_tick(&mut self, s: &Stage) -> Result<()> {
        if s.board.has_wind {
            for e in &mut self.active {
                e.wind_tick(s, self.tick, &mut self.triggered);
            }
        }
        self.periodic_damage(s);
        self.summon_terrain(s);
        if s.board.has_infection {
            self.infection_tick(s);
        }
        for index in 0..self.vents.len() {
            let (cell, due) = self.vents[index];
            if due > self.tick {
                continue;
            }
            let vent = s.board.tiles[cell as usize]
                .terrain
                .volcano
                .as_ref()
                .unwrap();
            self.triggered.add(Flag::Vent);
            if due != 0 {
                let amount = vent.damage;
                record!(self.journal,"kind":"vent","position":s.board.rc(cell),"amount":amount);
                self.vent_summons(cell, amount);
                self.vent_obstacle(cell, amount);
                for j in 0..self.units.len() {
                    if self.units[j].hp > 0 && self.units[j].pick.cell == cell {
                        self.terrain_damage(s, j, amount, "vent_damage");
                    }
                }
                for e in &mut self.active {
                    if e.hp > 0 && !s.enemies[e.spawn.enemy].immune_damage && e.cell(s) == cell {
                        let amount = e.single_damage(s, amount.into());
                        e.lose_hp(s, amount);
                        record!(self.journal,"kind":"vent_damage","unit":format!("e:{}",e.spawn.ordinal),"amount":amount,"hp":e.hp);
                    }
                }
            }
            let delay = self.rng.vent_delay(cell, vent.min, vent.max)?;
            self.vents[index].1 = self.tick.saturating_add(delay);
        }
        Ok(())
    }
}
