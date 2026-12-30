use super::{Effect, Stage, Target};
use crate::stage::{STEP_UNITS, UNITS_PER_SECOND};
use serde::{Serialize, Serializer};
use std::{cmp::Ordering, ops::Sub};

// 客户端的生命、伤害、恢复周期均为 Q32.32。乘法右移，除法四舍五入。
pub(super) const UNIT: i64 = 1 << 32;
const STEP: i64 = STEP_UNITS as i64 * (UNIT / UNITS_PER_SECOND as i64);
pub(super) const EPSILON: i64 = (UNIT + 50_000) / 100_000;

pub(super) fn fixed(value: f32) -> i64 {
    (f64::from(value) * UNIT as f64) as i64
}

// Buff 的 PrecisePeriodicTimer.Next 在余量上加整周期，MathUtil.LE 比较时使用 FP.EN5。
// 不中断的周期以起始帧求已跨过的触发点，保留多轮后的一帧漂移。
pub(super) fn periodic(elapsed: u32, period: f32) -> bool {
    let remain = i64::from(elapsed) * STEP + EPSILON - 1;
    elapsed != 0 && remain % fixed(period) < STEP
}

pub(super) fn periodic_from(elapsed: u32, first: f32, period: f32) -> bool {
    let since = i64::from(elapsed) * STEP + EPSILON - 1 - fixed(first);
    since >= 0 && since % fixed(period) < STEP
}

fn quotient(a: i64, b: i64) -> i64 {
    let n = i128::from(a) * i128::from(UNIT);
    ((n + i128::from(b / 2)) / i128::from(b)) as i64
}

pub(super) fn attack_time(base: f32, speed: f32) -> f32 {
    let ratio = quotient(fixed(speed), 100 * UNIT);
    quotient(fixed(base), ratio) as f32 / UNIT as f32
}

#[derive(Default, Clone, Copy, Serialize)]
pub(super) struct Recovery {
    period_raw: i64,
    remaining_raw: i64,
}

impl Recovery {
    pub fn new(rate: i64) -> Self {
        let mut timer = Self::default();
        timer.set_rate(rate);
        timer
    }

    pub fn set_rate(&mut self, rate: i64) {
        if rate <= EPSILON {
            *self = Self::default();
            return;
        }
        let period = quotient(UNIT, rate);
        if self.period_raw != period {
            let elapsed = self.period_raw - self.remaining_raw;
            self.period_raw = period;
            self.remaining_raw = (period - elapsed).max(0);
        }
    }

    // 满血时定时器仍运行。一次逻辑帧内可能跨过多个整点。
    pub fn advance(&mut self) -> i32 {
        if self.period_raw <= EPSILON {
            return 0;
        }
        self.remaining_raw -= STEP;
        if self.remaining_raw >= EPSILON {
            return 0;
        }
        let points = (EPSILON - 1 - self.remaining_raw) / self.period_raw + 1;
        self.remaining_raw += points * self.period_raw;
        points as i32
    }

    pub fn stamp(&self, push: &mut impl FnMut(u64)) {
        push(self.period_raw as u64);
        push(self.remaining_raw as u64);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Deserialize)]
#[serde(try_from = "f64")]
pub struct Hp(i64);

impl TryFrom<f64> for Hp {
    type Error = &'static str;
    fn try_from(value: f64) -> Result<Self, Self::Error> {
        if !(0.0..=f64::from(i32::MAX)).contains(&value) {
            return Err("invalid_hp");
        }
        Ok(Self((value * UNIT as f64).round() as i64))
    }
}

impl std::fmt::Display for Hp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&(self.0 as f64 / UNIT as f64), f)
    }
}

impl From<i32> for Hp {
    fn from(value: i32) -> Self {
        Self(i64::from(value) * UNIT)
    }
}

impl PartialEq<i32> for Hp {
    fn eq(&self, other: &i32) -> bool {
        *self == Self::from(*other)
    }
}
impl PartialOrd<i32> for Hp {
    fn partial_cmp(&self, other: &i32) -> Option<Ordering> {
        Some(self.cmp(&Self::from(*other)))
    }
}

impl Sub for Hp {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }
}

impl Serialize for Hp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0 % UNIT == 0 {
            s.serialize_i64(self.0 / UNIT)
        } else {
            s.serialize_f64(self.0 as f64 / UNIT as f64)
        }
    }
}

impl Hp {
    pub(super) const ZERO: Self = Self(0);

    pub(crate) fn raw(self) -> i64 {
        self.0
    }
    pub fn as_f32(self) -> f32 {
        (self.0 as f64 / UNIT as f64) as f32
    }
    pub(super) fn ramp(base: i32, delta: i32, elapsed: u32, duration: u32) -> Self {
        let ratio = quotient(i64::from(elapsed.min(duration)), i64::from(duration));
        Self::from(base).plus(Self(ratio).times(delta))
    }
    pub(super) fn scaled(self, ratio: f32) -> Self {
        let product = i128::from(self.0) * i128::from(fixed(ratio));
        Self((product >> 32).clamp(i64::MIN as i128, i64::MAX as i128) as i64)
    }
    pub(super) fn rescale(self, old: i32, new: i32) -> Self {
        if old == new || self <= 0 {
            return self;
        }
        let ratio = quotient(self.0, Self::from(old).0);
        Self((ratio * i64::from(new)).clamp(1, Self::from(new).0))
    }
    pub(super) fn times(self, n: i32) -> Self {
        Self(self.0.saturating_mul(i64::from(n)))
    }
    pub(super) fn plus(self, rhs: impl Into<Self>) -> Self {
        Self(self.0.saturating_add(rhs.into().0))
    }
    pub(super) fn heal(self, amount: impl Into<Self>, max: i32) -> Self {
        self.plus(amount).min(Self::from(max))
    }
    pub(super) fn loss(self, damage: impl Into<Self>) -> Self {
        (self - damage.into()).max(Self::ZERO)
    }
}

pub(crate) fn damage(atk: impl Into<Hp>, def: i32, res: i32, effect: Effect) -> Hp {
    let x = atk.into();
    if x <= 0 {
        return Hp::ZERO;
    }
    match effect {
        Effect::None => Hp::ZERO,
        Effect::Physical => (x - Hp::from(def.max(0))).max(x.scaled(0.05)),
        Effect::Arts => x
            .times(100 - res.clamp(0, 100))
            .scaled(0.01)
            .max(x.scaled(0.05)),
        Effect::Heal => x,
    }
}

impl Target {
    pub(super) fn single_damage(&self, s: &Stage, value: Hp) -> Hp {
        let def = &s.enemies[self.spawn.enemy];
        if def.immune_damage
            || self.medic_invincible()
            || self.winter_protected()
            || self.tersia_invincible()
        {
            Hp::ZERO
        } else if def.abilities.fragment.is_some() && value > 0 {
            1.into()
        } else if def.one_per_hit {
            value.min(1.into())
        } else {
            value
        }
    }

    pub(super) fn lose_hp(&mut self, s: &Stage, amount: Hp) {
        if self.medic_invincible()
            || self.winter_protected()
            || self.tersia_invincible()
            || self.beacon_locked(s)
        {
            return;
        }
        let floor = if s.enemies[self.spawn.enemy].immortal {
            self.hp.min(1.into())
        } else {
            Hp::ZERO
        };
        let before = self.hp;
        self.hp = self.hp.loss(amount).max(floor);
        if self.hp < before && s.enemies[self.spawn.enemy].abilities.medic.is_some() {
            self.medic_damage(s);
        }
        if self.hp > 0
            && self.hp < before
            && s.enemies[self.spawn.enemy].abilities.originium.is_some()
        {
            self.originium_damage(s);
        }
        if self.summons.is_some() && self.hp > 0 && self.hp < before {
            self.damaged_summoner(s);
        }
    }
}
