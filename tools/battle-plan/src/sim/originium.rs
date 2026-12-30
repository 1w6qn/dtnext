use super::*;
use crate::stage::enemy::Originium;
use frames::Flag;

mod storm;

const AURA_RADIUS: f32 = 1.2;

#[derive(Clone, Default, Serialize)]
pub(super) struct State {
    since: u32,
    active: bool,
    casting_until: Option<u32>,
    slow_since: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    storm: Option<Box<storm::Flow>>,
    consumed: bool,
}

impl State {
    pub(super) fn stamp(&self, mut push: impl FnMut(u64)) {
        push((self.since as u64) << 32 | self.casting_until.unwrap_or(NEVER) as u64);
        push(self.active as u64);
        push(self.slow_since.unwrap_or(NEVER) as u64);
        push(self.consumed as u64);
        if let Some(storm) = &self.storm {
            storm.stamp(push);
        }
    }
}

impl Target {
    pub(super) fn originium_damage(&mut self, s: &Stage) {
        if self.originium.is_none()
            && matches!(
                s.enemies[self.spawn.enemy].abilities.originium,
                Some(Originium::Carrier { .. })
            )
        {
            // enemy_ltthef[moveSpeedDown] 为单层 ADDITION，叠满后不刷新。
            self.originium = Some(Box::default());
        }
    }

    pub(super) fn originium_speed(&self, s: &Stage) -> f32 {
        if self
            .originium
            .as_deref()
            .is_some_and(|s| s.slow_since.is_some())
            && let Some(Originium::Carrier { speed_delta, .. }) =
                s.enemies[self.spawn.enemy].abilities.originium
        {
            return (self.stats.speed + speed_delta).max(0.);
        }
        self.stats.speed
    }

    pub(super) fn originium_busy(&self) -> bool {
        self.originium
            .as_deref()
            .is_some_and(|m| m.casting_until.is_some())
    }

    fn polluted_mode(&self) -> bool {
        self.originium.as_deref().is_some_and(|m| m.active)
    }

    pub(super) fn originium_effect(&self, s: &Stage) -> Effect {
        let def = &s.enemies[self.spawn.enemy];
        if self.polluted_mode()
            && matches!(
                def.abilities.originium,
                Some(Originium::Soldier | Originium::Chimera { .. })
            )
        {
            Effect::Arts
        } else {
            def.effect
        }
    }
}

impl World {
    fn chimera_auras<'a>(&'a self, s: &'a Stage) -> impl Iterator<Item = (Point, i32, f32)> + 'a {
        self.active.iter().filter_map(move |e| {
            if e.hp <= 0 || !e.polluted_mode() || e.ground_cell(s) == HIDDEN {
                return None;
            }
            match s.enemies[e.spawn.enemy].abilities.originium {
                Some(Originium::Chimera { damage, sp }) => Some((e.position, damage, sp)),
                _ => None,
            }
        })
    }

    pub(super) fn originium_aura(&self, s: &Stage, cell: u16) -> Option<(i32, f32)> {
        if cell == HIDDEN {
            return None;
        }
        let target = s.board.center(cell);
        self.chimera_auras(s)
            .filter(|(p, _, _)| p.distance2(target) <= (AURA_RADIUS + 0.25).powi(2))
            .map(|(_, damage, sp)| (damage, sp))
            .max_by_key(|&(damage, _)| damage)
    }

    pub(super) fn originium_remote(&self, s: &Stage, e: &Target, cell: u16) -> bool {
        e.polluted_mode()
            && matches!(
                s.enemies[e.spawn.enemy].abilities.originium,
                Some(Originium::Shroud)
            )
            && (self.pollution_at(cell)
                || self.originium_aura(s, cell).is_some()
                || self.storm_aura(s, cell).is_some())
    }

    pub(super) fn originium_death(&mut self, s: &Stage, i: usize) {
        let e = &self.active[i];
        if matches!(
            s.enemies[e.spawn.enemy].abilities.originium,
            Some(Originium::Bug)
        ) && !e.originium.as_deref().is_some_and(|o| o.consumed)
        {
            let cell = e.ground_cell(s);
            if cell != HIDDEN {
                self.ignite_pollution(cell);
            }
        }
    }

    pub(super) fn originium_tick(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        for i in 0..self.active.len() {
            let e = &self.active[i];
            let Some(rule) = s.enemies[e.spawn.enemy].abilities.originium else {
                continue;
            };
            if matches!(rule, Originium::Bug | Originium::Beacon)
                || e.hp <= 0
                || e.pending_born.is_some()
            {
                continue;
            }
            if let Originium::Storm(storm) = rule {
                self.storm_tick(s, i, storm, b)?;
                continue;
            }
            if let Originium::Carrier {
                speed_delta,
                duration,
            } = rule
            {
                let e = &mut self.active[i];
                if let Some(state) = e.originium.as_deref_mut() {
                    match state.slow_since {
                        None => {
                            state.slow_since = Some(self.tick);
                            record!(self.journal,"kind":"beacon_carrier_slow","unit":format!("e:{}",e.spawn.ordinal),
                                "speed_delta":speed_delta,"until":self.tick.saturating_add(duration));
                        }
                        Some(t) if self.tick.saturating_sub(t) >= duration => e.originium = None,
                        Some(_) => {}
                    }
                }
                continue;
            }
            // 初次触发需等待完整的半秒。换模式时挂上反向检测器并重置周期。
            let Some(state) = e.originium.as_deref() else {
                self.active[i].originium = Some(Box::new(State {
                    since: self.tick,
                    ..State::default()
                }));
                continue;
            };
            let chimera = matches!(rule, Originium::Chimera { .. });
            if let Some(finish) = state.casting_until {
                if finish > self.tick {
                    continue;
                }
            } else {
                if (chimera && state.active)
                    || !health::periodic(self.tick.saturating_sub(state.since), 0.5)
                {
                    continue;
                }
                let cell = e.ground_cell(s);
                if cell == HIDDEN {
                    continue;
                }
                let polluted = self.pollution_at(cell)
                    || self.in_storm(s, e)
                    || self
                        .chimera_auras(s)
                        .any(|(p, _, _)| e.overlaps(s, p, AURA_RADIUS));
                if state.active == polluted {
                    continue;
                }
            }
            let start_cast = chimera && state.casting_until.is_none();
            let e = &mut self.active[i];
            e.cancel_enemy_attack(&mut self.journal, "originium_mode");
            let mode = e.originium.as_deref_mut().unwrap();
            if start_cast {
                // triggerAnim 强制中断并定身。切换绑定 switchMode 的结束事件，
                // 按原速 Skill 全长 56 帧估算，不能用第 35 帧的 OnAttack 代替结束。
                mode.casting_until = Some(self.tick.saturating_add(56));
                record!(self.journal,"kind":"enemy_originium_cast","unit":format!("e:{}",e.spawn.ordinal),
                    "until":mode.casting_until);
                continue;
            }
            mode.since = self.tick;
            mode.active = !mode.active;
            mode.casting_until = None;
            e.next_search = self.tick;
            self.triggered.add(Flag::OriginiumMode);
            if chimera {
                self.triggered.add(Flag::OriginiumAura);
            }
            record!(self.journal,"kind":"enemy_originium_mode","unit":format!("e:{}",e.spawn.ordinal),
                "active":mode.active);
        }
        Ok(())
    }
}
