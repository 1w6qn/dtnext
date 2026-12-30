use super::*;
use crate::stage::enemy::{Medic, Singer};
use frames::Flag;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    #[default]
    Active,
    RecoverShield,
    Shield,
    RecoverRage,
    Rage,
}

#[derive(Clone, Serialize)]
struct Heal {
    release: u32,
    finish: u32,
    targets: Vec<usize>,
}

#[derive(Clone, Default, Serialize)]
pub(super) struct State {
    phase: Phase,
    since: Option<u32>,
    invincible: bool,
    ready: u32,
    poll: u32,
    cast: Option<Heal>,
}

impl State {
    pub(super) fn stamp(&self, mut push: impl FnMut(u64)) {
        push(self.phase as u64);
        push(self.since.unwrap_or(NEVER) as u64);
        push(self.invincible as u64);
        push((self.ready as u64) << 32 | self.poll as u64);
        if let Some(c) = &self.cast {
            push((c.release as u64) << 32 | c.finish as u64);
            push(c.targets.len() as u64);
            for &target in &c.targets {
                push(target as u64);
            }
        } else {
            push(0);
        }
    }
}

impl Target {
    fn phase(&self) -> Phase {
        self.medic
            .as_deref()
            .map_or(Phase::Active, |state| state.phase)
    }

    pub(super) fn casting_heal(&self) -> bool {
        self.medic.as_deref().is_some_and(|state| {
            state.cast.is_some() || !matches!(state.phase, Phase::Active | Phase::Rage)
        })
    }

    pub(super) fn medic_untargetable(&self) -> bool {
        matches!(self.phase(), Phase::RecoverShield | Phase::RecoverRage)
    }

    pub(super) fn medic_invincible(&self) -> bool {
        self.medic.as_deref().is_some_and(|state| state.invincible)
    }

    fn singer_profile(&self, s: &Stage) -> Option<Singer> {
        match s.enemies[self.spawn.enemy].abilities.medic {
            Some(Medic::Singer(rule)) => Some(rule),
            _ => None,
        }
    }

    pub(super) fn medic_defense(&self, s: &Stage) -> i32 {
        self.singer_profile(s)
            .filter(|_| self.phase() == Phase::Shield)
            .map_or(0, |p| p.shield_defense)
    }

    pub(super) fn medic_res(&self, s: &Stage) -> i32 {
        self.singer_profile(s)
            .filter(|_| self.phase() == Phase::Shield)
            .map_or(0, |p| p.shield_res)
    }

    pub(super) fn medic_attack_bonus(&self, s: &Stage) -> f32 {
        self.singer_profile(s)
            .filter(|_| self.phase() == Phase::Rage)
            .map_or(0., |p| p.rage_bonus)
    }

    pub(super) fn medic_damage(&mut self, s: &Stage) {
        if self.hp <= 0
            && let Some(p) = self.singer_profile(s)
        {
            self.singer_rebirth(p);
        }
    }

    fn singer_rebirth(&mut self, p: Singer) {
        // Talents/Reborn 仅有两次 respawn。休眠计时结束先记录当前血量，
        // 再由 useMinHpRatio 限制下一阶段血量下界。
        let full = Hp::from(self.stats.max_hp);
        let phase = match self.phase() {
            Phase::Active => {
                self.hp = full.scaled(0.5);
                Phase::RecoverShield
            }
            Phase::Shield => {
                self.hp = self.hp.max(full.scaled(p.rage_min_hp));
                Phase::RecoverRage
            }
            _ => return,
        };
        self.windup = None;
        self.medic = Some(Box::new(State {
            phase,
            invincible: true,
            ..State::default()
        }));
    }

    fn healable_enemy(&self, s: &Stage) -> bool {
        let def = &s.enemies[self.spawn.enemy];
        self.hp > 0
            && self.pending_born.is_none()
            && self.abilities.revive_until.is_none()
            && !self.medic_untargetable()
            && !def.civilian()
            && !self.approaching()
            && !self.changing_shell()
            && self.cell(s) != HIDDEN
    }
}

impl World {
    fn singer_phase(&mut self, i: usize, p: Singer) {
        let t = self.tick;
        let e = &mut self.active[i];
        let Some(state) = e.medic.as_deref_mut() else {
            return;
        };
        let Some(since) = state.since else {
            state.since = Some(t);
            self.triggered.add(Flag::EnemyMedicPhase);
            record!(self.journal, "kind":"enemy_medic_phase","unit":format!("e:{}",e.spawn.ordinal),
                "phase":state.phase,"hp":e.hp);
            return;
        };
        let elapsed = t.saturating_sub(since);
        match state.phase {
            Phase::RecoverShield if elapsed >= p.shield_recover => {
                state.phase = Phase::Shield;
                state.invincible = p.shield_invincible != 0;
            }
            Phase::Shield if elapsed >= p.shield_duration => {
                e.singer_rebirth(p);
                let state = e.medic.as_deref_mut().unwrap();
                state.since = Some(t);
                record!(self.journal, "kind":"enemy_medic_phase","unit":format!("e:{}",e.spawn.ordinal),
                    "phase":state.phase,"hp":e.hp);
                return;
            }
            Phase::Shield => {
                state.invincible = elapsed < p.shield_invincible;
                if health::periodic(elapsed, 1.) && e.hp < e.stats.max_hp {
                    let before = e.hp;
                    e.hp = e.hp.heal(p.shield_heal, e.stats.max_hp);
                    self.triggered.add(Flag::EnemyHeal);
                    record!(self.journal,"kind":"enemy_heal","unit":format!("e:{}",e.spawn.ordinal),
                        "target":format!("e:{}",e.spawn.ordinal),"delta":e.hp-before,"hp":e.hp);
                }
                return;
            }
            Phase::RecoverRage if elapsed >= p.rage_recover => {
                state.phase = Phase::Rage;
                state.invincible = false;
                e.ready = t;
                e.next_search = t;
                state.ready = t.saturating_add(p.initial);
            }
            _ => return,
        }
        state.since = Some(t);
        self.triggered.add(Flag::EnemyMedicPhase);
        record!(self.journal, "kind":"enemy_medic_phase","unit":format!("e:{}",e.spawn.ordinal),
            "phase":state.phase,"hp":e.hp);
    }

    // 普通治疗最多三人，可含自身；歌者技能排除自身，未启用目标数限制。
    fn heal_targets(&self, s: &Stage, i: usize, rule: Medic) -> Vec<usize> {
        let mut targets: Vec<_> = self
            .active
            .iter()
            .enumerate()
            .filter(|(n, e)| {
                e.hp < e.stats.max_hp
                    && e.healable_enemy(s)
                    && match rule {
                        Medic::Mephi { radius, .. } => {
                            e.overlaps(s, self.active[i].position, radius)
                        }
                        Medic::Singer(_) => *n != i,
                    }
            })
            .map(|(_, e)| e)
            .collect();
        targets.sort_unstable_by(|a, b| {
            let x = i128::from(a.hp.raw()) * i128::from(b.stats.max_hp);
            let y = i128::from(b.hp.raw()) * i128::from(a.stats.max_hp);
            x.cmp(&y).then(a.spawn.ordinal.cmp(&b.spawn.ordinal))
        });
        if matches!(rule, Medic::Mephi { .. }) {
            targets.truncate(3);
        }
        targets.into_iter().map(|e| e.spawn.ordinal).collect()
    }

    fn enemy_heal_release(&mut self, s: &Stage, i: usize, rule: Medic, targets: &[usize]) {
        let caster = &self.active[i];
        let source = caster.spawn.ordinal;
        let scale = match rule {
            Medic::Mephi { .. } => 1.,
            Medic::Singer(p) => p.heal_scale,
        };
        let amount = Hp::from(caster.power(s, 1.).max(0)).scaled(scale);
        for &ordinal in targets {
            let Some(e) = self.active.iter_mut().find(|e| e.spawn.ordinal == ordinal) else {
                continue;
            };
            if !e.healable_enemy(s) || e.hp >= e.stats.max_hp {
                continue;
            }
            let before = e.hp;
            e.hp = e.hp.heal(amount, e.stats.max_hp);
            self.triggered.add(Flag::EnemyHeal);
            record!(self.journal,"kind":"enemy_heal","unit":format!("e:{source}"),
                "target":format!("e:{ordinal}"),"delta":e.hp-before,"hp":e.hp);
        }
    }

    fn medicine_tick(&mut self, s: &Stage, i: usize, rule: Medic) {
        let tick = self.tick;
        if let Medic::Singer(p) = rule {
            self.singer_phase(i, p);
        }
        let e = &mut self.active[i];
        if !e.healable_enemy(s) || tick < e.stunned_until {
            if let Some(state) = e.medic.as_deref_mut() {
                state.cast = None;
            }
            return;
        }
        if !matches!(e.phase(), Phase::Active | Phase::Rage) {
            return;
        }
        let state = e.medic.get_or_insert_with(|| {
            Box::new(State {
                since: Some(tick),
                ready: match rule {
                    Medic::Mephi { .. } => e.ready,
                    Medic::Singer(p) => e.ready.saturating_add(p.initial),
                },
                ..State::default()
            })
        });
        if let Some(mut cast) = state.cast.take() {
            let targets = if tick >= cast.release {
                std::mem::take(&mut cast.targets)
            } else {
                Vec::new()
            };
            if tick < cast.finish {
                state.cast = Some(cast);
            }
            if !targets.is_empty() {
                self.enemy_heal_release(s, i, rule, &targets);
            }
            return;
        }
        if e.windup.is_some() || tick < state.ready || tick < state.poll {
            return;
        }
        let targets = self.heal_targets(s, i, rule);
        let e = &mut self.active[i];
        let state = e.medic.as_deref_mut().unwrap();
        if targets.is_empty() {
            state.poll = tick.saturating_add(3);
            return;
        }
        let (event, action) = rule.heal_motion();
        let (base, speed, mut cooldown) = match rule {
            Medic::Mephi { .. } => {
                let base = s.enemies[e.spawn.enemy].base_attack_time;
                let speed =
                    (e.stats.attack_speed + e.infection.map_or(0., |x| x.speed)).clamp(10., 600.);
                (
                    base,
                    speed,
                    crate::roster::period(base, speed).unwrap_or(e.stats.interval),
                )
            }
            Medic::Singer(p) => (p.cooldown as f32 / FPS as f32, 100., p.cooldown),
        };
        let release = tick.saturating_add(playback::release(
            event,
            Some(action),
            base,
            speed,
            &mut cooldown,
            &mut self.triggered,
        ));
        let finish = if matches!(rule, Medic::Singer(_)) {
            tick.saturating_add(playback::release(
                action.duration,
                Some(action),
                base,
                speed,
                &mut cooldown,
                &mut self.triggered,
            ))
        } else {
            release
        };
        state.ready = tick.saturating_add(cooldown);
        record!(self.journal,"kind":"enemy_heal_cast","unit":format!("e:{}",e.spawn.ordinal),
            "release":release, "finish":finish, "targets":targets.iter().map(|n| format!("e:{n}")).collect::<Vec<_>>());
        state.cast = Some(Heal {
            release,
            finish,
            targets,
        });
    }

    pub(super) fn enemy_medicine(&mut self, s: &Stage) {
        if !s.enemies.iter().any(|e| e.abilities.medic.is_some()) {
            return;
        }
        let mut aura = 0_f32;
        for i in 0..self.active.len() {
            let e = &self.active[i];
            let Some(rule) = s.enemies[e.spawn.enemy].abilities.medic else {
                continue;
            };
            if e.hp <= 0 || e.pending_born.is_some() {
                continue;
            }
            if let Medic::Mephi { regen_bonus, .. } = rule
                && e.healable_enemy(s)
            {
                aura = aura.max(regen_bonus);
            }
            self.medicine_tick(s, i, rule);
        }
        for e in &mut self.active {
            let mut rate = e.stats.regen_raw;
            if rate <= 0 {
                continue;
            }
            if aura > 0. && e.healable_enemy(s) {
                self.triggered.add(Flag::EnemyRegenAura);
                let extra = (i128::from(rate) * i128::from(health::fixed(aura))) >> 32;
                rate = rate.saturating_add(extra.min(i128::from(i64::MAX)) as i64);
            }
            // 更新自然恢复的周期。每帧结算仍由 timeline 统一推进一次。
            e.regeneration
                .set_rate(rate.saturating_add(health::fixed(e.escort.regen)));
        }
    }
}
