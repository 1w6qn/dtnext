use super::*;
use crate::stage::{
    STEP_SECONDS,
    enemy::{Orbit, Tersia},
};
use frames::Flag;
mod reunion;

#[derive(Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum State {
    Queen {
        since: u32,
        cast_until: u32,
        switch_at: u32,
        second: bool,
        facing: i8,
        ready: [u32; 6],
    },
    Amy {
        effect_at: u32,
    },
    Assassin {
        drift: Point,
    },
    Lramiy(reunion::Actor),
    Lrssia(reunion::Scene),
}

impl State {
    pub(super) fn new(role: Tersia, tick: u32) -> Box<Self> {
        Box::new(match role {
            Tersia::Queen { .. } => Self::Queen {
                since: tick,
                cast_until: 0,
                switch_at: NEVER,
                second: false,
                facing: -1,
                ready: [tick; 6],
            },
            Tersia::Amy { effect_initial, .. } => Self::Amy {
                effect_at: tick.saturating_add(effect_initial),
            },
            Tersia::Assassin { .. } => Self::Assassin {
                drift: Point::default(),
            },
            Tersia::Lramiy { capture } => Self::Lramiy(reunion::Actor::new(tick, capture)),
            Tersia::Lrssia { show, .. } => Self::Lrssia(reunion::Scene::new(tick, show)),
        })
    }

    pub(super) fn stamp(&self, push: &mut impl FnMut(u64)) {
        match *self {
            Self::Queen {
                since,
                cast_until,
                switch_at,
                second,
                facing,
                ready,
            } => {
                push(u64::from(since) << 32 | u64::from(cast_until));
                push(u64::from(switch_at) << 32 | u64::from(second) << 8 | u64::from(facing as u8));
                for pair in ready.chunks_exact(2) {
                    push(u64::from(pair[0]) << 32 | u64::from(pair[1]));
                }
            }
            Self::Amy { effect_at } => push(u64::from(effect_at)),
            Self::Assassin { drift } => {
                push(u64::from(drift.row.to_bits()) << 32 | u64::from(drift.col.to_bits()));
            }
            Self::Lramiy(ref actor) => actor.stamp(push),
            Self::Lrssia(ref scene) => scene.stamp(push),
        }
    }
}

impl Target {
    pub(super) fn tersia_busy(&self, tick: u32) -> bool {
        match self.tersia.as_deref() {
            Some(State::Queen { cast_until, .. }) => tick < *cast_until,
            Some(State::Assassin { drift }) => *drift != Point::default(),
            Some(State::Lramiy(actor)) => actor.busy(tick),
            Some(State::Lrssia(scene)) => scene.busy(tick),
            _ => false,
        }
    }
}

fn orb_center(origin: Point, orbit: Orbit, index: usize, elapsed: u32) -> Point {
    let offset = (index + 1) as f32 * (360. / f32::from(orbit.count));
    let degrees = offset + elapsed as f32 * STEP_SECONDS as f32 * orbit.angular_speed;
    let (sin, cos) = degrees.to_radians().sin_cos();
    let radius = if elapsed == 0 {
        orbit.initial_radius
    } else {
        orbit.radius
    };
    Point {
        row: origin.row + cos * radius,
        col: origin.col - sin * radius,
    }
}

fn recharge(seconds: f32) -> u32 {
    // 每次先判累计值是否已大于冷却时间，未满足时只累加一帧。
    ((f64::from(seconds) + 1e-5) / STEP_SECONDS).floor() as u32 + 2
}

fn impulse(origin: Point, facing: i8, target: Point, force: [f32; 2], multiplier: f32) -> Point {
    let row = target.row - origin.row;
    let col = target.col - origin.col;
    let distance = row.hypot(col);
    let forward = f32::from(facing);
    // 预制体刚体质量为 1，施力时乘关卡移动倍率与力的时间基准 0.02。
    let factor = 0.02 * multiplier;
    if distance > 0.25 && forward * col > row.abs() {
        Point {
            row: 0.,
            col: forward * force[0] * factor,
        }
    } else if distance > 0. {
        let velocity = force[1] * factor / distance;
        Point {
            row: row * velocity,
            col: col * velocity,
        }
    } else {
        Point::default()
    }
}

impl World {
    pub(super) fn tersia_tick(&mut self, s: &Stage, i: usize) -> Result<()> {
        let source = &self.active[i];
        let Some(role) = s.enemies[source.spawn.enemy].abilities.tersia else {
            return Ok(());
        };
        if source.hp <= 0 || source.cell(s) == HIDDEN {
            return Ok(());
        }
        let t = self.tick;
        let ordinal = source.spawn.ordinal;
        match role {
            Tersia::Queen {
                meet_radius,
                check_interval,
                meet_cast,
                switch_delay,
                ..
            } => {
                let Some(State::Queen {
                    since,
                    switch_at,
                    second,
                    ..
                }) = source.tersia.as_deref()
                else {
                    bail!("missing_tersia_queen_state")
                };
                // 检查器只要求技能未激活，显式触发不以初始冷却到期替代相遇。
                let meets = !*second
                    && *switch_at == NEVER
                    && health::periodic(t.saturating_sub(*since), check_interval)
                    && self.active.iter().any(|target| {
                        matches!(target.tersia.as_deref(), Some(State::Amy { .. }))
                            && target.hp > 0
                            && target.cell(s) != HIDDEN
                            && source.position.distance2(target.position)
                                <= meet_radius.powi(2) + 1e-5
                    });
                let Some(State::Queen {
                    since,
                    cast_until,
                    switch_at,
                    second,
                    ready,
                    ..
                }) = self.active[i].tersia.as_deref_mut()
                else {
                    unreachable!()
                };
                if meets {
                    *cast_until = t.saturating_add(meet_cast);
                    *switch_at = cast_until.saturating_add(
                        ((f64::from(switch_delay) - 1e-5) / STEP_SECONDS).ceil() as u32,
                    );
                    record!(self.journal,"kind":"tersia_meet","unit":format!("e:{ordinal}"),
                        "cast_until":*cast_until,"switch_at":*switch_at);
                } else if !*second && t >= *switch_at {
                    *second = true;
                    *since = t;
                    *ready = [t; 6];
                    self.triggered.add(Flag::TersiaSwitch);
                    record!(self.journal,"kind":"tersia_switch","unit":format!("e:{ordinal}"));
                }
            }
            Tersia::Amy {
                effect_cooldown, ..
            } => {
                let Some(State::Amy { effect_at }) = self.active[i].tersia.as_deref_mut() else {
                    bail!("missing_tersia_amy_state")
                };
                if t >= *effect_at {
                    // 此配置的 AmyEffect 只有表现，不能据此结束等待或令角色退场。
                    *effect_at = t.saturating_add(effect_cooldown);
                    record!(self.journal,"kind":"amy_effect","unit":format!("e:{ordinal}"));
                }
            }
            Tersia::Assassin { .. } => {
                let e = &mut self.active[i];
                let Some(State::Assassin { drift }) = e.tersia.as_deref_mut() else {
                    bail!("missing_tersia_assassin_state")
                };
                let speed = drift.row.hypot(drift.col);
                if speed == 0. {
                    return Ok(());
                }
                let dt = STEP_SECONDS as f32;
                let reduced = speed - 9.81 * 0.5 * dt;
                if reduced <= 0.1 {
                    *drift = Point::default();
                    return Ok(());
                }
                drift.row *= reduced / speed;
                drift.col *= reduced / speed;
                // 用可通行格和当前箱子近似刚体碰壁，不跨墙。接触法线与退场帧仍待实测。
                let walkable = |p: Point| {
                    p.cell(&s.board).is_some_and(|cell| {
                        s.board.tiles[usize::from(cell)].walk
                            && !self.obstacles.active.contains_key(&cell)
                    })
                };
                let x = Point {
                    col: e.position.col + drift.col * dt,
                    ..e.position
                };
                if walkable(x) {
                    e.position = x
                } else {
                    drift.col = 0.
                }
                let y = Point {
                    row: e.position.row + drift.row * dt,
                    ..e.position
                };
                if walkable(y) {
                    e.position = y
                } else {
                    drift.row = 0.
                }
            }
            Tersia::Lramiy { capture } => self.reunion_actor(s, i, capture)?,
            Tersia::Lrssia { show, .. } => self.reunion_scene(s, i, show)?,
        }
        Ok(())
    }

    pub(super) fn tersia_impacts(&mut self, s: &Stage) -> Result<()> {
        let t = self.tick;
        for i in 0..self.active.len() {
            let source = &self.active[i];
            if let Some(Tersia::Lrssia { show, .. }) =
                s.enemies[source.spawn.enemy].abilities.tersia
            {
                self.reunion_shields(s, i, show)?;
                continue;
            }
            let Some(Tersia::Queen {
                first,
                second,
                push_force,
                move_multiplier,
                ..
            }) = s.enemies[source.spawn.enemy].abilities.tersia
            else {
                continue;
            };
            if source.hp <= 0 || source.cell(s) == HIDDEN {
                continue;
            }
            let Some(&State::Queen {
                since,
                second: switched,
                mut ready,
                mut facing,
                ..
            }) = source.tersia.as_deref()
            else {
                bail!("missing_tersia_queen_state")
            };
            if source.velocity.col.abs() > 1e-5 {
                facing = if source.velocity.col > 0. { 1 } else { -1 };
            }
            let origin = source.position;
            let ordinal = source.spawn.ordinal;
            let elapsed = t.saturating_sub(since);
            let orbit = if switched { second } else { first };
            let power = source.power(s, orbit.scale);
            self.triggered.add(Flag::TersiaOrbit);
            if elapsed == 0 {
                record!(self.journal,"kind":"tersia_orbit","unit":format!("e:{ordinal}"),
                    "second":switched,"count":orbit.count,"radius":orbit.radius);
            }
            for (index, due) in ready.iter_mut().enumerate().take(usize::from(orbit.count)) {
                if *due > t {
                    continue;
                }
                let center = orb_center(origin, orbit, index, elapsed);
                // 只豁免隐匿。TargetOptions 仍过滤 INVINCIBLE，阿米娅不消耗微尘冷却。
                let Some((_, target)) = self.active.iter_mut().enumerate().find(|(j, e)| {
                    *j != i
                        && matches!(e.tersia.as_deref(), Some(State::Assassin { .. }))
                        && e.hp > 0
                        && e.cell(s) != HIDDEN
                        && e.position.distance2(center) <= (orbit.hit_radius + 0.1).powi(2)
                }) else {
                    continue;
                };
                *due = t.saturating_add(recharge(orbit.hit_cooldown));
                self.triggered.add(Flag::TersiaHit);
                let before = target.hp;
                target.lose_hp(s, target.single_damage(s, Hp::from(power)));
                record!(self.journal,"kind":"tersia_hit","unit":format!("e:{ordinal}"),"orb":index,
                    "target":format!("e:{}",target.spawn.ordinal),"damage":before-target.hp,
                    "hp":target.hp,"ready":*due);
                if target.hp > 0
                    && let Some(State::Assassin { drift }) = target.tersia.as_deref_mut()
                {
                    let impulse =
                        impulse(origin, facing, target.position, push_force, move_multiplier);
                    if impulse != Point::default() {
                        *drift = drift.translated(impulse);
                        target.velocity = Point::default();
                        if let Some(blocker) = target.blocked {
                            self.units[blocker].used -= s.enemies[target.spawn.enemy].block;
                        }
                        target.release(t);
                        self.triggered.add(Flag::TersiaPush);
                        record!(self.journal,"kind":"tersia_push","unit":format!("e:{ordinal}"),
                            "target":format!("e:{}",target.spawn.ordinal),"impulse":impulse);
                    }
                }
            }
            if let Some(State::Queen {
                ready: timers,
                facing: direction,
                ..
            }) = self.active[i].tersia.as_deref_mut()
            {
                *timers = ready;
                *direction = facing;
            }
        }
        self.tersia_release(s);
        Ok(())
    }

    fn tersia_release(&mut self, s: &Stage) {
        for i in 0..self.active.len() {
            let source = &self.active[i];
            if source.hp > 0 || source.tersia.is_none() {
                continue;
            }
            // 刺客在 ON_OWNER_FINISH 检查同名目标。阿米娅由独立的放行 buff 结束触发，
            // 其 1 格范围只属于失血判定，与放行无关。
            match s.enemies[source.spawn.enemy].abilities.tersia {
                Some(Tersia::Assassin { release_radius, .. }) => {
                    if self.active.iter().any(|e| {
                        e.hp > 0
                            && e.cell(s) != HIDDEN
                            && s.enemies[e.spawn.enemy].id == "enemy_1419_mmcike"
                            && e.position.distance2(source.position) <= release_radius.powi(2)
                    }) {
                        continue;
                    }
                }
                Some(Tersia::Amy { .. }) => {}
                _ => continue,
            }
            // ReleaseWave 只放行当前在场的波次对象。后续预约、歼敌计数和最终胜负独立处理。
            let wave = source.wave;
            let ordinal = source.spawn.ordinal;
            let mut cleared = 0;
            for e in &mut self.active {
                if e.wave == wave && e.spawn.gate {
                    e.spawn.gate = false;
                    cleared += 1;
                }
            }
            if cleared > 0 {
                self.triggered.add(Flag::TersiaRelease);
                record!(self.journal,"kind":"tersia_release","unit":format!("e:{ordinal}"),
                    "wave":wave,"cleared":cleared);
            }
        }
    }
}
