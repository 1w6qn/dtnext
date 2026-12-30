use super::*;
use crate::roster::Shadow;
use frames::Flag;
use std::cmp::Reverse;
use terrain::Exposure;

#[derive(Clone)]
pub(super) struct Summon {
    pub owner: usize,
    pub cell: u16,
    pub hp: Hp,
    pub regeneration: health::Recovery,
    pub deployed: u32,
    pub ready: u32,
    pub infection: Option<Exposure>,
    pub contamination: pollution::Exposure,
    pub chill: explosions::Chill,
}

impl Summon {
    pub(super) fn stamp(&self, mut push: impl FnMut(u64)) {
        push((self.owner as u64) << 48 | (self.cell as u64) << 32);
        push((self.ready as u64) << 32 | self.deployed as u64);
        push(self.hp.raw() as u64);
        self.regeneration.stamp(&mut push);
        self.contamination.stamp(&mut push);
        push(self.chill.stamp());
        if let Some(e) = &self.infection {
            e.stamp(push);
        }
    }
    pub(super) fn hurt(
        &mut self,
        i: usize,
        amount: impl Into<Hp>,
        source: &str,
        journal: &mut Option<Vec<serde_json::Value>>,
    ) {
        let amount = amount.into();
        self.hp = self.hp.loss(amount);
        record!(*journal,"kind":"summon_hit","unit":format!("t:{i}"),"source":source,"amount":amount,"hp":self.hp);
        if self.hp == 0 {
            record!(*journal,"kind":"summon_end","unit":format!("t:{i}"),"reason":"death");
        }
    }
}

impl World {
    pub(super) fn camouflaged(&self, s: &Stage, j: usize) -> bool {
        let u = &self.units[j];
        let cell = u.pick.cell;
        (s.board.tiles[cell as usize].camouflage() && u.used == 0)
            || self.tick < u.until
                && u.used == 0
                && matches!(
                    s.ops[u.pick.op].skill,
                    Some(Skill::Window {
                        camouflage: true,
                        ..
                    })
                )
            || self
                .summons
                .iter()
                .any(|v| v.owner == j && v.hp > 0 && s.board.distance2(cell, v.cell) == 1)
    }

    pub(super) fn summon_shadows(
        &mut self,
        s: &Stage,
        j: usize,
        stats: &Shadow,
        count: u8,
        first_sp: u32,
    ) {
        let owner = &self.units[j];
        let center = owner.pick.cell;
        let used = self
            .summons
            .iter()
            .filter(|v| v.owner == j && v.hp > 0)
            .count();
        for number in 0..usize::from(count).min(usize::from(stats.capacity).saturating_sub(used)) {
            let Some(cell) = owner
                .mask
                .cells()
                .filter(|&cell| {
                    self.deploy_mask(s, cell) & stats.tile != 0
                        && !self.blocked.has(cell)
                        && !self.occupied(cell)
                })
                .min_by_key(|&cell| (s.board.distance2(cell, center), s.board.rc(cell)))
            else {
                record!(self.journal,"kind":"summon_skipped","unit":format!("a:{j}"),"reason":"no_free_tile");
                break;
            };
            let sp = if number == 0 {
                first_sp
            } else {
                stats.initial_sp
            };
            let ready = self
                .tick
                .saturating_add(stats.cost.saturating_sub(sp) * FPS);
            let tile = &s.board.tiles[cell as usize];
            let infection = tile
                .terrain
                .infection
                .as_ref()
                .map(|effect| Exposure::enter(cell, effect, self.tick));
            if infection.is_some() {
                self.triggered.add(Flag::Infection);
            }
            if tile.terrain.heal_ratio > 0. {
                self.triggered.add(Flag::HealingTile);
            }
            if tile.terrain.defense != 0 {
                self.triggered.add(Flag::DefenseTile);
            }
            if tile.corrosion {
                self.triggered.add(Flag::Corrosion);
            }
            let i = self.summons.len();
            self.summons.push(Summon {
                owner: j,
                cell,
                hp: stats.hp.into(),
                regeneration: health::Recovery::new(effects::recovery_rate(
                    stats.hp,
                    tile.terrain.heal_ratio,
                )),
                deployed: self.tick,
                ready,
                infection,
                contamination: Default::default(),
                chill: explosions::Chill::default(),
            });
            self.triggered.add(Flag::Summon);
            self.triggered.add(Flag::Camouflage);
            let camouflage = self.camouflaged(s, j);
            record!(self.journal,"kind":"summon","unit":format!("t:{i}"),"owner":format!("a:{j}"),"key":stats.id,
                "position":s.board.rc(cell),"skill_ready":ready,"sp":sp,"owner_camouflage":camouflage);
        }
    }

    pub(super) fn dismiss_summons(&mut self, j: usize) {
        for (i, v) in self
            .summons
            .iter_mut()
            .enumerate()
            .filter(|(_, v)| v.owner == j && v.hp > 0)
        {
            v.hp = Hp::ZERO;
            record!(self.journal,"kind":"summon_end","unit":format!("t:{i}"),"reason":"owner_exit");
        }
    }

    pub(super) fn remove_summon_at(&mut self, cell: u16, reason: &str) {
        if let Some((i, v)) = self
            .summons
            .iter_mut()
            .enumerate()
            .find(|(_, v)| v.cell == cell && v.hp > 0)
        {
            v.hp = Hp::ZERO;
            record!(self.journal,"kind":"summon_end","unit":format!("t:{i}"),"reason":reason);
        }
    }

    pub(super) fn hurt_summons(
        &mut self,
        s: &Stage,
        enemy: usize,
        effect: Effect,
        scale: f32,
        in_range: impl Fn(u16) -> bool,
    ) {
        let e = &self.active[enemy];
        let power = e.power(s, scale);
        self.hit_summons(
            s,
            e.spawn.ordinal,
            e.ground_cell(s),
            power,
            effect,
            0,
            in_range,
        );
    }
    pub(super) fn hit_summons(
        &mut self,
        s: &Stage,
        ordinal: usize,
        origin: u16,
        power: i32,
        effect: Effect,
        cold: u32,
        in_range: impl Fn(u16) -> bool,
    ) {
        for (i, v) in self
            .summons
            .iter_mut()
            .enumerate()
            .filter(|(_, v)| v.hp > 0 && in_range(v.cell))
        {
            let stats = s.ops[self.units[v.owner].pick.op]
                .traits
                .shadow
                .as_ref()
                .unwrap();
            let tile = &s.board.tiles[v.cell as usize];
            let defense = stats.defense + tile.terrain.defense;
            let defense = if tile.corrosion {
                (defense as f32 * 0.5).round() as i32
            } else {
                defense
            };
            let hit = damage(power, defense, stats.res, effect)
                .scaled(s.board.layer_damage(origin, v.cell));
            v.hurt(i, hit, &format!("e:{ordinal}"), &mut self.journal);
            if cold > 0 && v.hp > 0 {
                v.chill.apply(self.tick, cold, &mut self.triggered);
                record!(self.journal,"kind":"enemy_cold","unit":format!("t:{i}"),"effect":v.chill);
            }
        }
    }

    pub(super) fn vent_summons(&mut self, cell: u16, amount: i32) {
        for (i, v) in self
            .summons
            .iter_mut()
            .enumerate()
            .filter(|(_, v)| v.cell == cell && v.hp > 0)
        {
            v.hurt(i, amount, "vent", &mut self.journal);
        }
    }

    pub(super) fn summon_terrain(&mut self, s: &Stage) {
        for (i, v) in self
            .summons
            .iter_mut()
            .enumerate()
            .filter(|(_, v)| v.hp > 0)
        {
            let tile = &s.board.tiles[v.cell as usize].terrain;
            if tile.heal_ratio > 0. && self.tick > v.deployed {
                let max_hp = s.ops[self.units[v.owner].pick.op]
                    .traits
                    .shadow
                    .as_ref()
                    .unwrap()
                    .hp;
                let before = v.hp;
                v.hp = v.hp.heal(v.regeneration.advance(), max_hp);
                let amount = v.hp - before;
                if amount > 0 {
                    record!(self.journal,"kind":"regeneration","unit":format!("t:{i}"),"delta":amount);
                }
            }
            let amount = Exposure::update(&mut v.infection, self.tick);
            if amount > 0 {
                v.hurt(i, amount, "infection", &mut self.journal);
            }
        }
    }

    pub(super) fn summon_attacks(&mut self, s: &Stage) -> Result<()> {
        for (i, v) in
            self.summons.iter_mut().enumerate().filter(|(_, v)| {
                v.hp > 0 && v.ready <= self.tick && v.chill.frozen_until <= self.tick
            })
        {
            let owner = &self.units[v.owner];
            let stats = s.ops[owner.pick.op].traits.shadow.as_ref().unwrap();
            let Some(target) = self
                .active
                .iter_mut()
                .filter(|e| e.targetable(s, self.tick) && !e.air(s) && e.in_range(s, &owner.mask))
                .min_by_key(|e| {
                    (
                        e.marked_by.is_some(),
                        Reverse(s.enemies[e.spawn.enemy].taunt),
                        e.distance_priority(s),
                    )
                })
            else {
                continue;
            };
            self.triggered.add(Flag::SummonSkill);
            let power =
                (stats.attack as f32 * (1. + v.infection.map_or(0., |e| e.attack))).round() as i32;
            let landed = target.accepts_hit(
                s,
                self.tick,
                evade::Source::Summon(i),
                Effect::Arts,
                &mut self.rng,
                &mut self.triggered,
                &mut self.journal,
            )?;
            let amount = if landed {
                target.incoming(
                    s,
                    v.cell,
                    &self.units,
                    self.tick,
                    Effect::Arts,
                    target.arts_damage(s, power),
                )
            } else {
                Hp::ZERO
            };
            target.lose_hp(s, amount);
            if landed && target.hp > 0 {
                target.marked_by = Some(v.owner);
                self.triggered.add(Flag::Afterimage);
                self.triggered.add(Flag::Sluggish);
                let duration = stats.sluggish;
                target.slow_until = target.slow_until.max(self.tick.saturating_add(duration));
            }
            let sp = self.rng.shadow_sp(i, stats.sp_min, stats.sp_max)?;
            v.ready = self
                .tick
                .saturating_add(stats.cost.saturating_sub(sp) * FPS);
            record!(self.journal,"kind":"shadow_skill","unit":format!("t:{i}"),"target":format!("e:{}",target.spawn.ordinal),
                "amount":amount,"hp":target.hp,"slow_until":target.slow_until,"skill_ready":v.ready);
        }
        Ok(())
    }
}
