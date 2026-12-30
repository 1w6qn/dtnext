use super::*;
use crate::{rules::environment::Danger, stage::Enemy};
use frames::Flag;

#[derive(Clone, Copy, Serialize)]
pub(super) struct DangerClock {
    pub level: u32,
    elapsed: u32,
    limit: u32,
    paused: bool,
}

impl DangerClock {
    pub fn new(rule: &Danger) -> Self {
        Self {
            level: rule.initial,
            elapsed: 0,
            limit: rule.step_limits[0],
            paused: false,
        }
    }

    pub fn stamp(self) -> u64 {
        (u64::from(self.level) << 48)
            | (u64::from(self.limit) << 32)
            | (u64::from(self.elapsed) << 1)
            | u64::from(self.paused)
    }

    fn advance(&mut self, rule: &Danger, wave: usize, elapsed: u32, intermission: bool) -> bool {
        if let Some(limit) = rule.step_limits.get(wave) {
            self.limit = *limit;
        }
        self.paused = intermission || self.level >= self.limit;
        if self.paused {
            return false;
        }
        self.elapsed += elapsed;
        let period = FPS * 50;
        if self.elapsed < period {
            return false;
        }
        self.elapsed -= period;
        self.level += 1;
        self.paused = self.level >= self.limit;
        true
    }
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Stats {
    pub max_hp: i32,
    pub attack: i32,
    pub defense: i32,
    pub res: i32,
    pub speed: f32,
    pub attack_speed: f32,
    pub interval: u32,
    pub regen_raw: i64,
}

impl Stats {
    pub fn base(def: &Enemy) -> Self {
        Self {
            max_hp: def.hp,
            attack: def.attack,
            defense: def.defense,
            res: def.res,
            speed: def.speed,
            attack_speed: def.attack_speed,
            interval: def.interval,
            regen_raw: health::fixed(def.regeneration),
        }
    }

    fn boosted(def: &Enemy, rule: &Danger, level: u32) -> Result<Self> {
        let mut stats = Self::base(def);
        if level == 0 || def.civilian() || rule.blacklist.contains(&def.id) {
            return Ok(stats);
        }
        let delta = |key: &str, base: f32| {
            f64::from(level) * f64::from(rule.per_level.get(key).copied().unwrap_or(base))
        };
        let scale = |key: &str, value: i32, base: f32| {
            (f64::from(value) * (1. + delta(key, base))).round() as i32
        };
        // 缺省为每级生命 25%、攻防 5%。各地区可按字段覆盖，包括显式的零。
        stats.max_hp = scale("max_hp", def.hp, 0.25).max(1);
        stats.attack = scale("atk", def.attack, 0.05).max(0);
        stats.defense = scale("def", def.defense, 0.05).max(0);
        stats.res = (def.res + delta("magic_resistance", 0.).round() as i32).clamp(0, 100);
        stats.speed = def.speed * (1. + delta("move_speed", 0.) as f32);
        stats.attack_speed = def.attack_speed + (100. * delta("attack_speed", 0.)) as f32;
        if stats.attack > 0 && stats.attack_speed != def.attack_speed {
            stats.interval =
                crate::roster::period(def.base_attack_time, stats.attack_speed.max(20.))?;
        }
        let extra = delta("hp_recovery_per_sec", 0.)
            + delta("hp_recovery_per_sec_by_max_hp_ratio", 0.) * 0.01 * f64::from(stats.max_hp);
        stats.regen_raw = stats.regen_raw.saturating_add(health::fixed(extra as f32));
        Ok(stats)
    }
}

impl Target {
    pub(super) fn danger_level(&mut self, s: &Stage, rule: &Danger, level: u32) -> Result<()> {
        let next = Stats::boosted(&s.enemies[self.spawn.enemy], rule, level)?;
        self.hp = self.hp.rescale(self.stats.max_hp, next.max_hp);
        self.regeneration.set_rate(next.regen_raw);
        self.stats = next;
        self.apply_shell_change(s);
        Ok(())
    }
}

impl World {
    pub(super) fn danger_tick(&mut self, s: &Stage, delta: u32) -> Result<()> {
        let (Some(clock), Some(rule)) = (&mut self.danger, &s.rules.environment.danger) else {
            return Ok(());
        };
        let stopped = self.wave >= s.waves.len() || self.tick <= self.base && self.base != 0;
        let raised = clock.advance(rule, self.wave, delta, stopped);
        self.triggered.add(Flag::Danger);
        if self.tick == 0 || raised {
            record!(self.journal,"kind":"danger_level","level":clock.level,"limit":clock.limit,"wave":self.wave);
        }
        if raised {
            self.triggered.add(Flag::DangerLevel);
            for e in &mut self.active {
                e.danger_level(s, rule, clock.level)?;
            }
        }
        Ok(())
    }
}
