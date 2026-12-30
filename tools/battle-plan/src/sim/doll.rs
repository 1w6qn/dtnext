use super::*;
use crate::roster::{Doll, Operator};
use frames::Flag;

#[derive(Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Phase {
    SwitchOut,
    SwitchIn,
    Active,
    ReturnOut,
    ReturnIn,
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct State {
    phase: Phase,
    since: u32,
    until: u32,
    arrival: Option<u32>,
}

impl State {
    fn next(phase: Phase, tick: u32, delta: u32) -> Self {
        Self {
            phase,
            since: tick,
            until: tick.saturating_add(delta),
            arrival: None,
        }
    }

    pub(super) fn stamp(self, push: &mut impl FnMut(u64)) {
        push(u64::from(self.since) << 32 | u64::from(self.until));
        push((self.phase as u64) << 32 | u64::from(self.arrival.unwrap_or(NEVER)));
    }
}

fn ticks(seconds: f32) -> u32 {
    (seconds * FPS as f32).round() as u32
}

impl Unit {
    pub(super) fn switching(&self) -> bool {
        self.doll.is_some_and(|d| d.phase != Phase::Active)
    }

    pub(super) fn substitute<'a>(&self, op: &'a Operator) -> Option<&'a Doll> {
        let state = self.doll?;
        matches!(
            state.phase,
            Phase::SwitchIn | Phase::Active | Phase::ReturnOut
        )
        .then_some(op.traits.doll.as_ref())
        .flatten()
    }

    fn reset_substitute(&mut self, now: u32) {
        self.toggle = false;
        self.until = 0;
        self.sp = 0;
        self.skill_ready = NEVER;
        self.ammo = None;
        self.ready = NEVER;
        self.next_search = NEVER;
        self.continuing_attack = false;
        self.storage = storage::Storage::new(now);
        self.healing.clear();
        self.slows.clear();
        self.armor_loss = debuffs::ArmorLoss::default();
        self.afflictions = reinforcement::Afflictions::default();
        self.chill = explosions::Chill::default();
        self.regeneration = health::Recovery::new(0);
    }

    fn enable_body(&mut self, op: &Operator, tick: u32) {
        self.ready = tick;
        self.next_search = tick;
        self.skill_ready = match op.skill {
            Some(
                Skill::Window {
                    charge,
                    charge_kind: None,
                    on_deploy: false,
                    ..
                }
                | Skill::SelfHeal { charge, .. }
                | Skill::Toggle { charge, .. },
            ) => tick.saturating_add(charge),
            _ => NEVER,
        };
    }
}

impl World {
    pub(super) fn try_substitute(&mut self, s: &Stage, index: usize) -> bool {
        let u = &self.units[index];
        if u.doll.is_some() || s.ops[u.pick.op].traits.doll.is_none() {
            return false;
        }
        let Some(motion) = s.timings[u.pick.op].doll else {
            self.triggered.add(Flag::DollMissing);
            return false;
        };
        let state = State::next(Phase::SwitchOut, self.tick, ticks(motion.switch_out));
        self.interrupt_windup(index, "doll_switch");
        if !self.units[index].buff_targets.is_empty() {
            self.remove_aura(s, index)
        }
        let u = &mut self.units[index];
        u.reset_substitute(self.tick);
        u.hp = u.hp.max(1.into());
        u.doll = Some(state);
        u.block = 0;
        self.update_blocking(s, index);
        self.triggered.add(Flag::DollSwitch);
        record!(self.journal,"kind":"doll_switch","unit":format!("a:{index}"),"until":state.until);
        true
    }

    pub(super) fn on_hologram_hit(&mut self, s: &Stage, j: usize, ordinal: usize) -> bool {
        let u = &self.units[j];
        if u.doll.is_some() {
            return false;
        }
        let Some(v) = s.ops[u.pick.op]
            .traits
            .doll
            .as_ref()
            .and_then(|d| d.hologram.as_ref())
        else {
            return false;
        };
        if !self.try_substitute(s, j) {
            return false;
        }
        self.triggered.add(Flag::Hologram);
        if let Some(e) = self
            .active
            .iter_mut()
            .find(|e| e.spawn.ordinal == ordinal && e.hp > 0)
        {
            let reveal = self.tick.saturating_add(v.reveal);
            let until = self.tick.saturating_add(v.weak);
            e.abilities.visible_until = e.abilities.visible_until.max(reveal);
            e.weaken_damage(talents::Weakness {
                source: j,
                arts: false,
                until,
                scale: v.damage_scale,
            });
            record!(self.journal,"kind":"hologram","unit":format!("a:{j}"),"target":format!("e:{ordinal}"),"reveal_until":reveal,"weak_until":until,"scale":v.damage_scale);
        }
        true
    }

    fn doll_body(&mut self, s: &Stage, index: usize, stage: State, range: &[(i16, i16)]) {
        let u = &mut self.units[index];
        u.doll = Some(stage);
        u.mask = s.board.mask(u.pick.cell, u.pick.dir, range);
        self.refresh_bonuses(s, index);
        let u = &mut self.units[index];
        u.hp = u.max_hp.into();
        record!(self.journal,"kind":"doll_body","unit":format!("a:{index}"),"phase":stage.phase,"hp":u.hp,"until":stage.until);
    }

    fn switch_phase(&mut self, s: &Stage, j: usize, state: State) {
        let u = &self.units[j];
        let op = &s.ops[u.pick.op];
        let spec = op.traits.doll.as_ref().unwrap();
        let m = s.timings[u.pick.op].doll.unwrap();
        let t = self.tick;
        match state.phase {
            Phase::SwitchOut => {
                let mut next = State::next(Phase::SwitchIn, t, ticks(m.switch_in));
                if spec.arrival_arts > 0. {
                    next.arrival = m.arrival.map(|f| t.saturating_add(ticks(f)));
                    if next.arrival.is_none() {
                        self.triggered.add(Flag::DollMissing);
                    }
                }
                self.doll_body(s, j, next, &spec.range);
            }
            Phase::SwitchIn => {
                let state = State::next(Phase::Active, t, spec.duration);
                let u = &mut self.units[j];
                u.doll = Some(state);
                u.ready = t;
                u.next_search = t;
                self.refresh_bonuses(s, j);
                if spec.regen_ratio != 0. {
                    self.triggered.add(Flag::DollRegen);
                }
                record!(self.journal,"kind":"doll_active","unit":format!("a:{j}"),"until":state.until);
            }
            Phase::Active => {
                self.interrupt_windup(j, "doll_return");
                let state = State::next(Phase::ReturnOut, t, ticks(m.return_out));
                let u = &mut self.units[j];
                u.reset_substitute(t);
                u.doll = Some(state);
                self.triggered.add(Flag::DollReturn);
                record!(self.journal,"kind":"doll_return","unit":format!("a:{j}"),"until":state.until);
            }
            Phase::ReturnOut => self.doll_body(
                s,
                j,
                State::next(Phase::ReturnIn, t, ticks(m.return_in)),
                &op.range,
            ),
            Phase::ReturnIn => {
                let u = &mut self.units[j];
                u.doll = None;
                u.enable_body(op, t);
                self.recalculate_block(s, j);
                self.refresh_bonuses(s, j);
                record!(self.journal,"kind":"doll_restored","unit":format!("a:{j}"),"hp":self.units[j].hp,"block":self.units[j].block);
            }
        }
    }

    fn doll_arts(
        &mut self,
        s: &Stage,
        j: usize,
        mask: &Mask,
        scale: f32,
        kind: &str,
    ) -> Result<()> {
        let u = &self.units[j];
        let op = &s.ops[u.pick.op];
        let bonus = u.battle_bonus(op);
        let power = u.attack_panel(op, u.training(op, self.tick).0, bonus.attack, 0., self.tick);
        let atk = (power * scale).round() as i32;
        for e in &mut self.active {
            if !e.targetable(s, self.tick) || e.air(s) || !e.in_range(s, mask) {
                continue;
            }
            if !e.accepts_hit(
                s,
                self.tick,
                j,
                Effect::Arts,
                &mut self.rng,
                &mut self.triggered,
                &mut self.journal,
            )? {
                continue;
            }
            let raw = e.arts_damage(s, atk);
            let amount = e.incoming(s, u.pick.cell, &self.units, self.tick, Effect::Arts, raw);
            e.lose_hp(s, amount);
            record!(self.journal,"kind":kind,"unit":format!("a:{j}"),"target":format!("e:{}",e.spawn.ordinal),"amount":amount,"hp":e.hp);
        }
        Ok(())
    }

    fn doll_arrival(&mut self, s: &Stage, j: usize) -> Result<()> {
        let u = &mut self.units[j];
        let Some(d) = u.doll.as_mut() else {
            return Ok(());
        };
        if d.arrival != Some(self.tick) {
            return Ok(());
        }
        d.arrival = None;
        let spec = s.ops[u.pick.op].traits.doll.as_ref().unwrap();
        self.triggered.add(Flag::DollArrival);
        let mask = s.board.mask(u.pick.cell, u.pick.dir, &spec.arrival_range);
        self.doll_arts(s, j, &mask, spec.arrival_arts, "doll_arrival")
    }

    pub(super) fn doll_tick(&mut self, s: &Stage) -> Result<()> {
        if !self.has_dolls {
            return Ok(());
        }
        for e in &mut self.active {
            e.doll_slow = 0.;
        }
        for j in 0..self.units.len() {
            let u = &self.units[j];
            if u.hp <= 0 {
                continue;
            }
            let Some(d) = u.doll else { continue };
            self.doll_arrival(s, j)?;
            if self.tick >= d.until {
                self.switch_phase(s, j, d);
                self.doll_arrival(s, j)?;
            }
            let u = &self.units[j];
            let Some(state) = u.doll.filter(|x| x.phase == Phase::Active) else {
                continue;
            };
            let Some(aura) = s.ops[u.pick.op]
                .traits
                .doll
                .as_ref()
                .and_then(|p| p.aura.as_ref())
            else {
                continue;
            };
            self.triggered.add(Flag::DollAura);
            let mask = u.mask;
            for e in &mut self.active {
                if !e.air(s) && e.targetable(s, self.tick) && e.in_range(s, &mask) {
                    e.doll_slow = e.doll_slow.min(aura.slow);
                }
            }
            if health::periodic_from(self.tick - state.since, aura.first, aura.period) {
                self.doll_arts(s, j, &mask, aura.arts, "doll_aura")?;
            }
        }
        Ok(())
    }
}
