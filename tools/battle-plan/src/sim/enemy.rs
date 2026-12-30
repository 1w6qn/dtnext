use super::*;
use crate::stage::enemy::{Abilities, Blast, Seal};
use frames::Flag;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Identification {
    pub start: u32,
    pub phase: u8,
    pub count: u16,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct State {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identification: Option<Identification>,
    pub revived: bool,
    pub revive_until: Option<u32>,
    pub next_blast: u32,
    pub next_seal: u32,
    pub bomb_ready: u32,
    pub accelerate_at: u32,
    pub visible_until: u32,
}
impl State {
    pub fn spawn(a: &Abilities, t: u32, revived: bool) -> Self {
        let (next_blast, next_seal) = a.ice_ready(t, revived);
        Self {
            identification: a.identity_check.map(|_| Identification {
                start: t,
                phase: 0,
                count: 0,
            }),
            revived,
            revive_until: None,
            visible_until: 0,
            next_blast,
            next_seal,
            bomb_ready: a.bomb.map_or(NEVER, |b| t.saturating_add(b.initial)),
            accelerate_at: NEVER,
        }
    }
}

impl Target {
    pub(super) fn identified(&self) -> bool {
        self.abilities.identification.is_some_and(|p| p.phase == 2)
    }

    pub(super) fn pauses_route(&self, tick: u32) -> bool {
        self.blocked()
            || self.engaged()
            || self.casting_heal()
            || self.drama_busy(tick)
            || self.tersia_busy(tick)
            || self.dyegrd_busy(tick)
            || self.originium_busy()
            || self.windup.is_some()
            || self.changing_shell()
            || (self.abilities.accelerate_at != NEVER && tick < self.abilities.accelerate_at)
    }

    pub(super) fn defense(&self, s: &Stage) -> i32 {
        let extra = s.enemies[self.spawn.enemy]
            .blocked_attack
            .filter(|_| self.blocked())
            .map_or(0, |a| a.defense_bonus);
        self.stats
            .defense
            .saturating_add(extra)
            .saturating_add(self.escort.defense)
            .saturating_add(self.medic_defense(s))
    }
    pub(super) fn power(&self, s: &Stage, scale: f32) -> i32 {
        let def = &s.enemies[self.spawn.enemy];
        let bonus = if self.abilities.revived {
            def.abilities.revive.map_or(0., |r| r.attack)
        } else {
            0.
        };
        (self.stats.attack as f32
            * (1.
                + bonus
                + self.medic_attack_bonus(s)
                + self.attack_delta
                + self.infection.map_or(0., |e| e.attack))
            * (1. - self.necrosis.weakness)
            * scale)
            .round() as i32
    }
    pub(super) fn release(&mut self, t: u32) {
        self.blocked = None;
        self.obstacle = None;
        self.blocked_at = NEVER;
        self.abilities.visible_until = self.abilities.visible_until.max(t.saturating_add(3 * FPS));
    }
    pub(super) fn targetable(&self, s: &Stage, t: u32) -> bool {
        self.hp > 0
            && !s.enemies[self.spawn.enemy].untargetable
            && !self.medic_untargetable()
            && !self.winter_protected()
            && self.cell(s) != HIDDEN
            && (!s.enemies[self.spawn.enemy].abilities.invisible
                || self.blocked()
                || t < self.abilities.visible_until)
    }
    pub(super) fn has_next_phase(&self, s: &Stage) -> bool {
        let def = &s.enemies[self.spawn.enemy];
        def.abilities.revive.is_some() && (!self.abilities.revived || def.repeated_revival())
    }
    pub(super) fn revive(&mut self, s: &Stage, t: u32) {
        let def = &s.enemies[self.spawn.enemy];
        if def.repeated_revival() {
            self.abilities.revive_until = None;
            self.abilities.revived = true;
            self.hp = self.stats.max_hp.into();
            self.ready = t;
            return;
        }
        self.abilities = State::spawn(&def.abilities, t, true);
        self.drama = drama::State::spawn(&def.abilities, t, true);
        self.hp = self.stats.max_hp.into();
        self.regeneration = health::Recovery::new(self.stats.regen_raw);
        self.ready = t;
        self.weakened_until = 0;
        self.attack_delta = 0.;
        self.stunned_until = 0;
        self.bound_until = 0;
        self.marked_by = None;
        self.slow_until = 0;
        self.executed_by = None;
        self.weaknesses.clear();
        self.arts_debuff = None;
        self.necrosis = element::Necrosis::default();
        self.contact = None;
        self.infection = None;
    }
}

impl World {
    pub(super) fn identify(&mut self, s: &Stage, i: usize) {
        let e = &mut self.active[i];
        if e.hp <= 0 || e.pending_born.is_some() || e.identified() {
            return;
        }
        let def = &s.enemies[e.spawn.enemy];
        let Some(rule) = def.identity_check() else {
            return;
        };
        let visible = e.cell(s) != HIDDEN && e.blocked();
        let Some(p) = &mut e.abilities.identification else {
            return;
        };
        if !health::periodic(self.tick.saturating_sub(p.start), rule.period) {
            return;
        }
        self.triggered.add(Flag::ResidentCheck);
        let previous = p.count;
        p.count = if visible {
            (p.count + rule.step[usize::from(p.phase)]).min(rule.threshold)
        } else {
            p.count.saturating_sub(1)
        };
        if p.count == previous {
            return;
        }
        record!(self.journal,"kind":"inspection","unit":format!("e:{}",e.spawn.ordinal),
            "phase":p.phase+1,"prior":previous,"count":p.count,"required":rule.threshold);
        if p.count == rule.threshold {
            p.phase += 1;
            p.count = 0;
            p.start = self.tick;
            if p.phase == 2 {
                record!(self.journal,"kind":"identified","unit":format!("e:{}",e.spawn.ordinal),"elite":rule.elite);
                if let Some(index) = e.blocked {
                    self.units[index].used -= def.block;
                    e.release(self.tick);
                    record!(self.journal,"kind":"unblock","unit":format!("a:{index}"),"target":format!("e:{}",e.spawn.ordinal));
                } else if let Some(cell) = e.obstacle {
                    e.release(self.tick);
                    record!(self.journal,"kind":"unblock","unit":format!("o:{}",self.obstacles.active[&cell].id),"target":format!("e:{}",e.spawn.ordinal));
                }
            }
        }
    }

    pub(super) fn blast_target(&self, s: &Stage, index: usize, skill: Blast) -> Option<usize> {
        let e = &self.active[index];
        let point = e.position;
        let candidates = || self.units.iter().enumerate().filter(|(_, u)| u.hp > 0);
        e.blocked.or_else(|| {
            candidates()
                .filter(|(j, u)| {
                    u.exposed_to(s, e)
                        && !self.camouflaged(s, *j)
                        && point.distance2(s.board.center(u.pick.cell))
                            <= (skill.radius + 0.25).powi(2)
                })
                .max_by_key(|(j, u)| (s.ops[u.pick.op].taunt, *j))
                .map(|(j, _)| j)
        })
    }

    pub(super) fn blast(
        &mut self,
        s: &Stage,
        index: usize,
        skill: Blast,
        primary: usize,
    ) -> Result<()> {
        let e = &self.active[index];
        let point = e.position;
        let candidates = || self.units.iter().enumerate().filter(|(_, u)| u.hp > 0);
        let mut targets = Vec::new();
        if self.units[primary].hp > 0 {
            targets.push(primary);
        }
        targets.extend(
            candidates()
                .filter(|(j, u)| {
                    *j != primary && point.distance2(s.board.center(u.pick.cell)) <= 2.25f32.powi(2)
                })
                .map(|(j, _)| j),
        );
        self.triggered.add(Flag::Blast);
        record!(self.journal,"kind":"enemy_blast","unit":format!("e:{}",e.spawn.ordinal),"target":format!("a:{primary}"));
        self.hurt_summons(s, index, Effect::Arts, skill.scale, |cell| {
            point.distance2(s.board.center(cell)) <= 2.25f32.powi(2)
        });
        for j in targets {
            if self.hurt(s, index, j, Effect::Arts, skill.scale)? && self.units[j].hp > 0 {
                let until = self.tick.saturating_add(skill.duration);
                self.units[j].slows.push((until, skill.speed));
                record!(self.journal,"kind":"attack_speed_modifier","unit":format!("a:{j}"),"speed":skill.speed,"until":until);
            }
        }
        Ok(())
    }

    pub(super) fn seal_cells(&mut self, s: &Stage, index: usize, skill: Seal) -> Result<Vec<u16>> {
        let e = &self.active[index];
        let source = e.spawn.ordinal;
        let mut cells = (0..s.board.tiles.len() as u16)
            .filter(|&cell| {
                s.board.tiles[cell as usize].deploy != 0
                    && !self.barriers.get(&cell).is_some_and(|&hp| hp > 0)
                    && !self.sealed.has(cell)
                    && e.position.distance2(s.board.center(cell)) <= 4.
            })
            .collect::<Vec<_>>();
        // 该 TileSelector 的 EXCEPT_CHARACTER 只过滤施法者同阵营单位。
        // OnPostFilter 只在超出上限时打乱整个候选序列，再截短。
        if cells.len() > skill.max_count as usize {
            for i in 0..cells.len() - 1 {
                let pick = self.rng.seal_tile(source, &cells[i..])?;
                cells.swap(i, i + pick);
            }
            cells.truncate(skill.max_count as usize);
        }
        Ok(cells)
    }

    pub(super) fn apply_seal(&mut self, s: &Stage, index: usize, cells: Vec<u16>) {
        let source = self.active[index].spawn.ordinal;
        self.triggered.add(Flag::Seal);
        for cell in cells {
            self.sealed.add(cell);
            self.blocked.add(cell);
            self.remove_summon_at(cell, "seal");
            record!(self.journal,"kind":"seal","unit":format!("e:{source}"),"position":s.board.rc(cell));
            if let Some(j) = self
                .units
                .iter()
                .position(|u| u.hp > 0 && u.pick.cell == cell)
            {
                self.defeat_operator(s, j);
            }
        }
    }
}
