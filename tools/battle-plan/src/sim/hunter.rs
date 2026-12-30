use super::*;
use crate::roster::hunter::Hunter;

#[derive(Clone, Copy, Serialize)]
pub(super) struct Magazine {
    loaded: u8,
    reloading_until: Option<u32>,
    after_reload: bool,
    filling: bool,
    refund_pending: bool,
}

impl Magazine {
    pub(super) fn full(spec: Hunter) -> Self {
        Self {
            loaded: spec.capacity,
            reloading_until: None,
            after_reload: false,
            filling: false,
            refund_pending: false,
        }
    }
    pub(super) fn stamp(self, push: &mut impl FnMut(u64)) {
        push(
            (u64::from(self.reloading_until.unwrap_or(NEVER)) << 32)
                | (u64::from(self.filling) << 10)
                | (u64::from(self.refund_pending) << 9)
                | (u64::from(self.after_reload) << 8)
                | u64::from(self.loaded),
        );
    }
    pub(super) fn needs_reload(self, spec: Hunter, empty_aim: bool) -> bool {
        self.loaded == 0 || (self.filling || empty_aim) && self.loaded < spec.capacity
    }
    pub(super) fn start(&mut self, spec: Hunter) {
        self.filling = self.loaded < spec.capacity && spec.window.is_some_and(|w| w.fill_on_start);
        self.refund_pending = false;
    }
    pub(super) fn on_kill(&mut self, spec: Hunter) {
        self.refund_pending = spec.window.is_some_and(|w| w.kill_sp > 0);
    }
    pub(super) fn finish(&mut self, spec: Hunter) -> u32 {
        self.filling = false;
        if std::mem::take(&mut self.refund_pending) {
            spec.window.map_or(0, |w| w.kill_sp)
        } else {
            0
        }
    }
    pub(super) fn after_reload(self) -> bool {
        self.after_reload
    }
    pub(super) fn consume(&mut self) -> Result<u8> {
        self.loaded = self
            .loaded
            .checked_sub(1)
            .context("hunter_empty_magazine")?;
        self.after_reload = false;
        Ok(self.loaded)
    }
    pub(super) fn cancel(&mut self) -> bool {
        self.after_reload = false;
        self.reloading_until.take().is_some()
    }
}

impl World {
    pub(super) fn begin_reload(&mut self, j: usize, spec: Hunter) -> Result<()> {
        let u = &mut self.units[j];
        let magazine = u.magazine.as_mut().context("missing_hunter_magazine")?;
        // ReloadAnimatedAbility 用原始间隔和固定 100 攻速计算，不复用攻击的动态冷却。
        let delta = spec
            .window
            .filter(|_| self.tick < u.until)
            .map_or(0., |w| w.reload_delta);
        let until = self
            .tick
            .saturating_add(crate::stage::frames(spec.reload + delta)?);
        magazine.reloading_until = Some(until);
        u.continuing_attack = false;
        self.triggered.add(frames::Flag::HunterReload);
        record!(self.journal,"kind":"reload_start","unit":format!("a:{j}"),"loaded":magazine.loaded,"until":until);
        Ok(())
    }

    pub(super) fn wait_for_reload(&mut self, s: &Stage, j: usize) -> Result<bool> {
        let u = &mut self.units[j];
        let Some(magazine) = &mut u.magazine else {
            return Ok(false);
        };
        let Some(until) = magazine.reloading_until else {
            return Ok(false);
        };
        if self.tick < until {
            return Ok(true);
        }
        let spec = s.ops[u.pick.op]
            .traits
            .hunter
            .context("missing_hunter_trait")?;
        let before = magazine.loaded;
        let extra = if before == 0 { spec.extra_empty } else { 0 };
        magazine.loaded = spec
            .capacity
            .min(before.saturating_add(1).saturating_add(extra));
        magazine.filling &= magazine.loaded < spec.capacity;
        magazine.reloading_until = None;
        magazine.after_reload = true;
        record!(self.journal,"kind":"reload","unit":format!("a:{j}"),"count":magazine.loaded-before,
            "loaded":magazine.loaded,"capacity":spec.capacity);
        Ok(false)
    }
}
