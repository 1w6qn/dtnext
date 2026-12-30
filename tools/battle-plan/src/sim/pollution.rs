use super::*;
use frames::Flag;

#[derive(Clone, Default)]
pub(super) struct Field {
    pub enemies: bool,
    active: Mask,
    mutable: Mask,
    has_tiles: bool,
}

impl Field {
    pub fn initial(s: &Stage) -> Self {
        let mut field = Field {
            enemies: s.enemies.iter().any(|e| e.abilities.originium.is_some()),
            ..Default::default()
        };
        for (cell, t) in s.board.tiles.iter().enumerate() {
            if let Some(tile) = t.terrain.pollution {
                field.has_tiles = true;
                if tile.initial {
                    field.active.add(cell as u16)
                }
                if tile.mutable {
                    field.mutable.add(cell as u16)
                }
            }
        }
        field
    }

    pub fn enabled(&self) -> bool {
        self.has_tiles || self.enemies
    }
    pub fn stamp(&self, push: &mut impl FnMut(u64)) {
        if self.has_tiles {
            for cell in self.active.cells() {
                push(u64::from(cell));
            }
        }
    }

    pub fn view(&self, s: &Stage) -> serde_json::Value {
        serde_json::json!({
            "active":self.active.cells().map(|c|s.board.rc(c)).collect::<Vec<_>>(),
            "mutable":self.mutable.cells().map(|c|s.board.rc(c)).collect::<Vec<_>>(),
            "damage":s.rules.pollution.as_ref().map(|p|p.damage),
            "sp_modifier":s.rules.pollution.as_ref().map(|p|p.sp)
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Sources {
    tile: Option<(i32, f32)>,
    storm: Option<(i32, f32)>,
    aura: Option<(i32, f32)>,
}

#[derive(Clone, Copy, Default, Serialize)]
pub(super) struct Exposure {
    tile_since: Option<u32>,
    aura_since: Option<u32>,
    storm_since: Option<u32>,
    progress_raw: i64,
    #[serde(skip)]
    hold: bool,
}

impl Exposure {
    pub fn active(self) -> bool {
        self.tile_since.is_some()
            || self.aura_since.is_some()
            || self.storm_since.is_some()
            || self.progress_raw != 0
    }

    pub fn stamp(self, push: &mut impl FnMut(u64)) {
        if self.active() {
            push(
                u64::from(self.tile_since.unwrap_or(NEVER)) << 32
                    | u64::from(self.aura_since.unwrap_or(NEVER)),
            );
            push(u64::from(self.storm_since.unwrap_or(NEVER)));
            push(self.progress_raw as u64);
        }
    }

    fn pulse(since: &mut Option<u32>, value: Option<(i32, f32)>, tick: u32, period: f32) -> i32 {
        let Some((damage, _)) = value else {
            *since = None;
            return 0;
        };
        let start = since.get_or_insert(tick.saturating_sub(1));
        if health::periodic(tick - *start, period) {
            damage
        } else {
            0
        }
    }

    fn update(&mut self, tick: u32, sources: Sources, charging: bool) -> i32 {
        let Sources { tile, storm, aura } = sources;
        let storm_hit = Self::pulse(&mut self.storm_since, storm, tick, 1.);
        let tile_hit = Self::pulse(&mut self.tile_since, tile, tick, 1.);
        let aura_hit = Self::pulse(&mut self.aura_since, aura, tick, 0.5);
        let scale = tile
            .map_or(0., |p| p.1)
            .min(aura.map_or(0., |p| p.1))
            .min(storm.map_or(0., |p| p.1));
        self.hold = false;
        if !charging {
            self.progress_raw = 0;
        } else if scale < 0. {
            self.progress_raw += (health::UNIT + health::fixed(scale)).max(0);
            if self.progress_raw + health::EPSILON >= health::UNIT {
                self.progress_raw = (self.progress_raw - health::UNIT).max(0);
            } else {
                self.hold = true;
            }
        }
        // 同值时奇美拉优先于风暴，风暴优先于地形。未胜出的来源仍然独立计时。
        [(tile, tile_hit), (storm, storm_hit), (aura, aura_hit)]
            .into_iter()
            .filter_map(|(src, hit)| src.map(|(power, _)| (power, hit)))
            .max_by_key(|v| v.0)
            .map_or(0, |v| v.1)
    }
}

impl Unit {
    pub(super) fn pollution_hold(&self) -> bool {
        self.contamination.hold
    }

    fn charging(&self, s: &Stage, tick: u32) -> bool {
        if self.doll.is_some() || self.toggle || self.until != 0 || tick <= self.deployed {
            return false;
        }
        let op = &s.ops[self.pick.op];
        if op.kind == "duelist" && self.used == 0 {
            return false;
        }
        if let Some(income) = &op.income {
            return self.income >= tick && !(self.deployed + 1 == tick && income.first == 0);
        }
        match op.skill {
            Some(Skill::Strike {
                time_charge: true,
                charge_frames,
                max_charges,
                ..
            }) => self.sp < charge_frames.saturating_mul(u32::from(max_charges)),
            Some(
                Skill::Window {
                    charge_kind: None,
                    on_deploy: false,
                    first,
                    ..
                }
                | Skill::SelfHeal { first, .. }
                | Skill::Toggle { first, .. },
            ) => {
                self.skill_ready >= tick
                    && self.skill_ready != NEVER
                    && !(tick == self.deployed + 1 && first == 0)
            }
            _ => false,
        }
    }
}

impl World {
    pub(super) fn pollution_at(&self, cell: u16) -> bool {
        self.pollution.active.has(cell)
    }

    pub(super) fn ignite_pollution(&mut self, cell: u16) {
        if !self.pollution.mutable.has(cell) || self.pollution_at(cell) {
            return;
        }
        self.pollution.active.add(cell);
        self.triggered.add(Flag::PollutionSpread);
        record!(self.journal,"kind":"pollution_spread","cell":cell);
    }

    pub(super) fn drain_pollution(&mut self, cell: u16) -> bool {
        if !self.pollution.mutable.has(cell) || !self.pollution_at(cell) {
            return false;
        }
        self.pollution.active.remove(cell);
        record!(self.journal,"kind":"pollution_drained","cell":cell);
        true
    }

    fn radiation(&self, s: &Stage, cell: u16, previous: Exposure) -> Sources {
        // GlobalAuraAbility 的 PeriodicTimer 首次直接扫描，此后归零并重新装入完整周期。
        let period = (0.1_f64 / crate::stage::STEP_SECONDS).ceil() as u32;
        let on_tile = if self.tick.saturating_sub(1).is_multiple_of(period) {
            self.pollution_at(cell)
        } else {
            previous.tile_since.is_some()
        };
        let tile = s
            .rules
            .pollution
            .as_ref()
            .filter(|_| on_tile)
            .map(|p| (p.damage, p.sp));
        Sources {
            tile,
            storm: self.storm_aura(s, cell),
            aura: self.originium_aura(s, cell),
        }
    }

    pub(super) fn pollution_tick(&mut self, s: &Stage) {
        if !self.pollution.enabled() {
            return;
        }
        if self.pollution.has_tiles {
            self.triggered.add(Flag::Pollution);
        }
        for j in 0..self.units.len() {
            let u = &self.units[j];
            if u.hp <= 0 || u.deployed >= self.tick {
                continue;
            }
            let sources = self.radiation(s, u.pick.cell, u.contamination);
            let charging = u.charging(s, self.tick);
            let u = &mut self.units[j];
            let hit = u.contamination.update(self.tick, sources, charging);
            if u.pollution_hold() {
                self.triggered.add(Flag::PollutionSp);
                if s.ops[u.pick.op].income.is_some() {
                    u.income = u.income.saturating_add(1)
                } else if u.skill_ready != NEVER {
                    u.skill_ready = u.skill_ready.saturating_add(1)
                }
            }
            if hit > 0 && !u.switching() {
                self.triggered.add(Flag::PollutionDamage);
                self.terrain_damage(s, j, hit, "pollution_damage");
            }
        }
        for i in 0..self.summons.len() {
            let v = &self.summons[i];
            if v.hp <= 0 || v.deployed >= self.tick {
                continue;
            }
            let sources = self.radiation(s, v.cell, v.contamination);
            let v = &mut self.summons[i];
            let hit = v
                .contamination
                .update(self.tick, sources, v.ready >= self.tick);
            if v.contamination.hold {
                self.triggered.add(Flag::PollutionSp);
                v.ready = v.ready.saturating_add(1);
            }
            if hit > 0 {
                self.triggered.add(Flag::PollutionDamage);
                v.hurt(i, hit, "pollution_damage", &mut self.journal);
            }
        }
    }
}
