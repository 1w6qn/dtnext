use super::*;
use crate::stage::enemy::{Evade, EvadeTrigger};
use frames::Flag;

#[derive(Clone, Copy)]
pub(super) enum Source {
    Operator(usize),
    Summon(usize),
    Device(u16),
}
impl From<usize> for Source {
    fn from(id: usize) -> Self {
        Self::Operator(id)
    }
}
impl Source {
    pub(super) fn stamp(self) -> u64 {
        match self {
            Self::Operator(index) => (index as u64) << 48,
            Self::Summon(index) => ((index as u64) << 48) | 1 << 47,
            Self::Device(cell) => u64::from(cell) << 48 | 1 << 46,
        }
    }
}
impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Operator(j) => write!(f, "a:{j}"),
            Self::Summon(j) => write!(f, "t:{j}"),
            Self::Device(c) => write!(f, "d:{c}"),
        }
    }
}

#[derive(Clone, Serialize)]
pub(super) struct State {
    start: u32,
    until: u32,
    steps: u32,
}

impl State {
    pub(super) fn new(rule: Evade, t: u32) -> Option<Box<Self>> {
        let until = match rule.trigger {
            EvadeTrigger::Spawn { duration } => t.saturating_add(duration),
            EvadeTrigger::Hp { .. } => 0,
            _ => return None,
        };
        Some(Box::new(Self {
            start: t,
            until,
            steps: 0,
        }))
    }
    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        push(u64::from(self.start) << 32 | u64::from(self.until));
        push(u64::from(self.steps));
    }
}

impl Target {
    pub(super) fn refresh_evade(
        &mut self,
        rule: Evade,
        t: u32,
        hit: bool,
        journal: &mut Option<Vec<serde_json::Value>>,
    ) {
        let Some(state) = self.evade.as_mut() else {
            return;
        };
        if state.until != 0 && t >= state.until {
            state.until = 0;
            record!(*journal,"kind":"enemy_evade_end","unit":format!("e:{}",self.spawn.ordinal));
        }
        let EvadeTrigger::Hp {
            ratio,
            duration,
            repeat,
        } = rule.trigger
        else {
            return;
        };
        if state.until != 0
            || (!repeat && state.steps != 0)
            || (repeat && !hit && !health::periodic(t.saturating_sub(state.start), 1.))
        {
            return;
        }
        let threshold = if repeat {
            1. - ratio * (state.steps + 1) as f32
        } else {
            ratio
        };
        if threshold <= 0. {
            return;
        }
        let compare = self.hp.as_f32() / self.stats.max_hp as f32 - threshold;
        if (repeat && compare < -1e-5) || (!repeat && compare <= 1e-5) {
            state.steps += 1;
            state.until = t.saturating_add(duration);
            record!(*journal,"kind":"enemy_evade_start","unit":format!("e:{}",self.spawn.ordinal),
                "step":state.steps,"threshold":threshold,"until":state.until);
        }
    }

    pub(super) fn accepts_hit(
        &mut self,
        s: &Stage,
        t: u32,
        source: impl Into<Source>,
        effect: Effect,
        rng: &mut effects::Chance,
        triggered: &mut frames::Triggered,
        journal: &mut Option<Vec<serde_json::Value>>,
    ) -> Result<bool> {
        let def = &s.enemies[self.spawn.enemy];
        if let Some(rule) = def.abilities.fragment {
            triggered.add(Flag::Fragment);
            if rule.arts_or_true_only {
                triggered.add(Flag::FragmentArts);
                if effect == Effect::Physical {
                    record!(*journal,"kind":"fragment_immune","unit":source.into().to_string(),"target":format!("e:{}",self.spawn.ordinal));
                    return Ok(false);
                }
            }
        }
        let Some(rule) = def.abilities.evade else {
            return Ok(true);
        };
        self.refresh_evade(rule, t, true, journal);
        let eligible = match effect {
            Effect::Physical => rule.physical,
            Effect::Arts => rule.arts,
            _ => false,
        };
        if !eligible || self.winter_protected() || self.medic_invincible() || def.immune_damage {
            return Ok(true);
        }
        let active = match rule.trigger {
            EvadeTrigger::Unblocked => !self.blocked(),
            EvadeTrigger::Spawn { .. } | EvadeTrigger::Hp { .. } => {
                self.evade.as_ref().is_some_and(|e| e.until > t)
            }
            EvadeTrigger::WhileClear => self.stunned_until <= t && self.bound_until <= t,
            EvadeTrigger::WhileUnchained => true,
        };
        if !active {
            return Ok(true);
        }
        let source = source.into();
        triggered.add(Flag::EnemyEvade);
        let dodged = rng.check("enemy_evade", source, self.spawn.ordinal, rule.probability)?;
        if dodged {
            record!(*journal,"kind":"enemy_evade","unit":format!("e:{}",self.spawn.ordinal),"source":source.to_string(),"effect":effect);
        }
        Ok(!dodged)
    }
}
