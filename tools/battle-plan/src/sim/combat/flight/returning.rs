use super::*;
use crate::roster::timing::Arc;

#[derive(Clone, Copy, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
enum Phase {
    Pending { input: Point },
    Outbound { input: Option<Point> },
    Inbound { first_step: u32 },
}

#[derive(Clone, Copy, Serialize)]
pub(super) struct Trip {
    #[serde(flatten)]
    phase: Phase,
    expires: u32,
    inverse: bool,
    curved: bool,
}

impl Trip {
    pub(super) fn stamp(self, push: &mut impl FnMut(u64)) {
        let (phase, point) = match self.phase {
            Phase::Pending { input } => (1, Some(input)),
            Phase::Outbound { input } => (2, input),
            Phase::Inbound { first_step } => (3 | u64::from(first_step) << 32, None),
        };
        push(phase | (self.inverse as u64) << 3 | (self.curved as u64) << 4);
        push(u64::from(self.expires));
        if let Some(p) = point {
            push(u64::from(p.row.to_bits()) << 32 | u64::from(p.col.to_bits()));
        }
    }

    pub(super) fn describe(self, row: &mut serde_json::Value) {
        if matches!(self.phase, Phase::Pending { .. }) {
            row["scheduled_release"] = row["released"].take();
        }
        if matches!(self.phase, Phase::Inbound { .. }) {
            row["original_target"] = row["target"].take();
            row["target"] = row["unit"].clone();
        }
        row["returning"] = serde_json::json!(self);
    }
}

impl World {
    pub(super) fn launch_returning(
        &mut self,
        s: &Stage,
        attack: &Attack,
        n: Mark,
        origin: Point,
        speed: f32,
        arc: Option<Arc>,
        input: Option<Point>,
    ) -> Result<()> {
        let spec = s.timings[attack.op]
            .returning
            .context("missing_returning_projectile")?;
        let endpoint = attack
            .destination(s, self, n)
            .map(|(_, p)| p)
            .or(input)
            .context("missing_launch_target")?;
        let lifetime = crate::stage::frames(spec.life_time)?;
        let mut shot = Flight {
            attack: attack.clone(),
            ordinal: n,
            visited: Vec::new(),
            initial_power: attack.power,
            path: projectile::Path::new(origin, speed, arc.map(|a| (a, endpoint))),
            returning: Some(Trip {
                phase: Phase::Outbound { input },
                expires: self.tick.saturating_add(lifetime),
                inverse: false,
                curved: arc.is_some(),
            }),
        };
        self.triggered.add(Flag::LoopReturn);
        record!(self.journal,"kind":"projectile","unit":format!("a:{}",attack.index),
            "target":attack.name(n),"speed":speed);
        if arc.is_some() {
            let extra = spec
                .additional_delay
                .context("missing_extra_projectile_delay")?;
            let tick = self
                .tick
                .saturating_add(crate::stage::frames(extra)?.max(1));
            self.triggered.add(Flag::CurvedShot);
            // 两枚同一次攻击共用当次暴击判定，各只有一次命中。第二枚延迟发射，不能提前合并伤害。
            shot.attack.times = 1;
            self.projectiles.push(shot.clone());
            shot.attack.tick = tick;
            shot.attack.kill_dp = 0;
            shot.attack.skill_heal = 0;
            shot.path = projectile::Path::new(origin, speed, None);
            shot.returning = Some(Trip {
                phase: Phase::Pending {
                    input: input.unwrap_or(endpoint),
                },
                expires: tick.saturating_add(lifetime),
                inverse: true,
                curved: true,
            });
            record!(self.journal,"kind":"projectile_scheduled","unit":format!("a:{}",attack.index),
                "target":attack.name(n),"release":tick);
        }
        self.projectiles.push(shot);
        Ok(())
    }

    // 返回 true 时保留原队列槽位，确保多枚弹体同帧按发射顺序结算。
    pub(super) fn advance_returning(
        &mut self,
        s: &Stage,
        i: usize,
        mut trip: Trip,
    ) -> Result<bool> {
        let shot = &self.projectiles[i];
        let j = shot.attack.index;
        if self.tick >= trip.expires {
            record!(self.journal,"kind":"projectile_expired","unit":format!("a:{j}"));
            return Ok(false);
        }
        let actor = &self.units[j];
        let origin = s.board.center(actor.pick.cell);
        let profile = s.timings[shot.attack.op];
        let spec = profile.returning.context("missing_returning_projectile")?;
        let (speed, arc) = if trip.curved {
            (profile.skill_projectile_speed, profile.skill_projectile_arc)
        } else {
            (profile.projectile_speed, None)
        };
        let speed = speed.context("missing_returning_speed")?;
        let input = match trip.phase {
            Phase::Pending { input } => {
                if actor.hp <= 0 {
                    return Ok(false);
                }
                if self.tick < shot.attack.tick {
                    return Ok(true);
                }
                let endpoint = shot
                    .attack
                    .destination(s, self, shot.ordinal)
                    .map_or(input, |(_, p)| p);
                record!(self.journal,"kind":"projectile","unit":format!("a:{j}"),
                    "target":shot.attack.name(shot.ordinal),"speed":speed,"additional":true);
                let shot = &mut self.projectiles[i];
                shot.path = projectile::Path::new(origin, speed, arc.map(|a| (a, endpoint)));
                shot.path.invert_arc();
                trip.phase = Phase::Outbound { input: Some(input) };
                shot.returning = Some(trip);
                return Ok(true);
            }
            Phase::Inbound { first_step } => {
                if actor.hp <= 0 {
                    return Ok(false);
                }
                if self.tick < first_step || !self.projectiles[i].path.advance(origin) {
                    return Ok(true);
                }
                record!(self.journal,"kind":"projectile_recovered","unit":format!("a:{j}"));
                return Ok(false);
            }
            Phase::Outbound { input } => input,
        };
        let target = shot.attack.destination(s, self, shot.ordinal);
        let point = target.map(|(_, p)| p).or(input);
        if let Some(p) = point
            && !self.projectiles[i].path.advance(p)
        {
            return Ok(true);
        }
        if let Some((idx, _)) = target {
            let mut attack = self.projectiles[i].attack.clone();
            attack.apply(s, self, idx)?;
            self.settle(s, attack)?;
        } else {
            record!(self.journal,"kind":"miss","unit":format!("a:{j}"),
                "target":self.projectiles[i].attack.name(self.projectiles[i].ordinal),"reason":"lost_target");
        }
        if self.units[j].hp <= 0 {
            return Ok(false);
        }
        // 无指定落点的追踪弹在丢失目标时从最后位置折返，首个返程步的帧相位待实测。
        let shot = &mut self.projectiles[i];
        let start = point.unwrap_or_else(|| shot.path.position());
        let speed = speed * spec.speed_scale;
        let first_step = self
            .tick
            .saturating_add(((spec.delay * FPS as f32).ceil() as u32).max(1));
        shot.path = projectile::Path::new(start, speed, arc.map(|a| (a, origin)));
        if trip.inverse {
            shot.path.invert_arc();
        }
        trip.phase = Phase::Inbound { first_step };
        shot.returning = Some(trip);
        record!(self.journal,"kind":"projectile_return","unit":format!("a:{j}"),
            "first_step":first_step,"speed":speed);
        Ok(true)
    }
}
