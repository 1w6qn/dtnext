use crate::roster::{FPS, Operator};
use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub(super) struct Storage {
    since: u32,
    frozen: Option<u32>,
    reset_once: bool,
    pub(super) stacks: u8,
    idle_since: Option<u32>,
}

impl Storage {
    pub(super) fn new(tick: u32) -> Self {
        Self {
            since: tick,
            ..Self::default()
        }
    }

    pub(super) fn stamp(&self, mut push: impl FnMut(u64)) {
        push(
            u64::from(self.since)
                | (u64::from(self.stacks) << 32)
                | (u64::from(self.reset_once) << 40),
        );
        push(self.frozen.map_or(0, |t| u64::from(t) + 1));
        push(self.idle_since.map_or(0, |t| u64::from(t) + 1));
    }

    pub(super) fn start(&mut self, tick: u32) {
        self.frozen.get_or_insert(tick);
    }

    pub(super) fn reset(&mut self, tick: u32) {
        self.since = tick;
        self.frozen = None;
        self.reset_once = true;
    }

    pub(super) fn liberation(&self, op: &Operator, tick: u32) -> f32 {
        let spec = op.traits.specialty;
        let Some((full, bonus)) = spec.liberation else {
            return 0.;
        };
        // 解放者每整秒更新一次。部署模组的初始层数只在第一次蓄力时存在。
        let elapsed = self.frozen.unwrap_or(tick).saturating_sub(self.since);
        let initial = if self.reset_once {
            0.
        } else {
            spec.initial_liberation
        };
        let accrued = (elapsed / FPS) * FPS;
        (initial + bonus * (accrued as f32 / full as f32)).min(bonus)
    }

    pub(super) fn speed(&self, op: &Operator) -> f32 {
        if self.stacks == 0 {
            0.
        } else {
            op.traits.specialty.stored_speed
        }
    }

    pub(super) fn idle(&mut self, op: &Operator, tick: u32, cooldown: u32) -> bool {
        let Some(cap) = op.traits.specialty.storage else {
            return false;
        };
        if self.stacks >= cap {
            return false;
        }
        let since = *self.idle_since.get_or_insert(tick);
        if tick.saturating_sub(since) < cooldown {
            return false;
        }
        self.stacks += 1;
        self.idle_since = (self.stacks < cap).then_some(tick);
        true
    }

    pub(super) fn restart_idle(&mut self) {
        self.idle_since = None;
    }

    pub(super) fn release(&mut self) -> u8 {
        self.restart_idle();
        std::mem::take(&mut self.stacks)
    }
}
