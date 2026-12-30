use super::*;
use crate::map::CARDINAL;
use frames::Flag;

const BLOCK_RADIUS2: f32 = 0.49999037;

fn limited(v: Point, maximum: f32) -> Point {
    let squared = v.row * v.row + v.col * v.col;
    if squared <= maximum * maximum {
        return v;
    }
    let length = squared.sqrt();
    Point {
        row: v.row / length * maximum,
        col: v.col / length * maximum,
    }
}

impl Target {
    pub(super) fn steer(
        &mut self,
        s: &Stage,
        to: Point,
        speed: f32,
        triggered: &mut frames::Triggered,
    ) {
        let speed = if self.wind.is_empty() {
            speed
        } else {
            speed * (1. + self.wind.iter().map(|b| b.delta).sum::<f32>()).max(0.)
        };
        let speed = speed * self.tersia_speed();
        let distance = self.position.distance2(to).sqrt();
        let desired = if distance <= 1e-5 {
            Point::default()
        } else {
            Point {
                row: (to.row - self.position.row) / distance * speed,
                col: (to.col - self.position.col) / distance * speed,
            }
        };
        let step = crate::stage::STEP_SECONDS as f32;
        if let Some(params) = s.enemies[self.spawn.enemy].motion.and_then(|m| m.steering) {
            triggered.add(Flag::Steering);
            if params.custom {
                triggered.add(Flag::ExtraSteering);
            }
            let factor = if s.rules.steering {
                params.factor
            } else {
                100.
            };
            let force = Point {
                row: (desired.row - self.velocity.row) * factor,
                col: (desired.col - self.velocity.col) * factor,
            };
            let force = if s.rules.steering {
                limited(force, params.max_force)
            } else {
                force
            };
            self.velocity = limited(
                Point {
                    row: self.velocity.row + step * force.row,
                    col: self.velocity.col + step * force.col,
                },
                speed,
            );
        } else {
            triggered.add(Flag::MissingSteering);
            self.velocity = desired;
        }
        self.position.row += step * self.velocity.row;
        self.position.col += step * self.velocity.col;
        triggered.add(Flag::Movement);
    }

    pub(super) fn enters_hole(&self, s: &Stage) -> bool {
        if self.air(s) || self.pending_born.is_some() {
            return false;
        }
        let track = self.track(s);
        let last = self.node + 1 == track.nodes.len();
        (track.nodes[self.node].cell != HIDDEN || last && track.end == TrackEnd::Exit)
            && self
                .position
                .cell(&s.board)
                .is_some_and(|cell| s.board.tiles[cell as usize].hole)
    }

    pub(super) fn cell(&self, s: &Stage) -> u16 {
        if self.pending_born.is_some() || self.track(s).nodes[self.node].cell == HIDDEN {
            HIDDEN
        } else {
            self.position.cell(&s.board).unwrap_or(HIDDEN)
        }
    }

    fn hit_radius(&self, s: &Stage) -> Option<f32> {
        s.enemies[self.spawn.enemy]
            .motion
            .and_then(|m| m.hitbox)
            .map(|h| h.radius)
    }

    pub(super) fn in_range(&self, s: &Stage, mask: &Mask) -> bool {
        let cell = self.cell(s);
        cell != HIDDEN
            && (mask.has(cell)
                || self
                    .hit_radius(s)
                    .is_some_and(|r| mask.intersects_disc(&s.board, self.position, r)))
    }

    pub(super) fn overlaps(&self, s: &Stage, center: Point, radius: f32) -> bool {
        self.position.distance2(center) <= (radius + self.hit_radius(s).unwrap_or_default()).powi(2)
    }

    // 常规仇恨过滤器在 0.1 格内保留细分，之外按十分格比较。相同档位沿用出场顺序。
    pub(super) fn distance_priority(&self, s: &Stage) -> i64 {
        if self.stationary_summon() || self.track(s).end != TrackEnd::Exit {
            return i64::MAX;
        }
        let d = self.remaining(s);
        let unit = i64::from(CARDINAL) * 100;
        if d.abs() <= unit {
            d
        } else {
            d.signum() * (unit + d.abs() / unit)
        }
    }

    fn remaining(&self, s: &Stage) -> i64 {
        let nodes = &self.track(s).nodes;
        if let Some(n) = nodes.get(self.node + 1)
            && n.after == Timing::Unreachable
        {
            return (self.position.distance2(n.destination).sqrt() * 1e6).round() as i64;
        }
        let Some(to) = nodes
            .get(self.node + 1)
            .filter(|n| matches!(n.after, Timing::Travel(_)))
        else {
            return i64::from(nodes[self.node].remaining) * 1000;
        };
        let p = self.position;
        let d = to.destination;
        let len = p.distance2(d).sqrt();
        let Some(cell) = p.cell(&s.board) else {
            return (len * 1e6).round() as i64;
        };
        let center = s.board.center(cell);
        let projection = if len == 0. {
            0.
        } else {
            ((center.row - p.row) * (d.row - p.row) + (center.col - p.col) * (d.col - p.col)) / len
        };
        let tiles = (center.row - d.row).abs() + (center.col - d.col).abs();
        i64::from(to.remaining) * 1000
            + ((tiles + projection) * CARDINAL as f32 * 1000.).round() as i64
    }

    pub(super) fn advance_route(
        &mut self,
        s: &Stage,
        t: u32,
        barriers: &BTreeMap<u16, Hp>,
        journal: &mut Option<Vec<serde_json::Value>>,
        triggered: &mut frames::Triggered,
    ) {
        let custom = self.detour.clone();
        let track = custom.as_deref().unwrap_or(&s.tracks[self.spawn.track]);
        while self.movement <= t && self.node + 1 < track.nodes.len() {
            let n = &track.nodes[self.node + 1];
            match n.after {
                Timing::Travel(_) => {
                    if s.enemies[self.spawn.enemy].rooted {
                        self.movement = u32::MAX;
                        break;
                    }
                    if s.enemies[self.spawn.enemy].escort() && self.cell(s) != HIDDEN {
                        let stop = barriers.iter().find_map(|(&cell, &hp)| {
                            let wall = &s.rules.roadblocks[&cell];
                            (hp > 0
                                && self.position.distance2(s.board.center(cell))
                                    <= (wall.stop_radius + 0.1).powi(2))
                            .then_some(cell)
                        });
                        if self.stopped_by != stop {
                            if let Some(cell) = self.stopped_by {
                                record!(*journal,"kind":"roadblock_release","unit":format!("b:{cell}"),"target":format!("e:{}",self.spawn.ordinal));
                            }
                            if let Some(cell) = stop {
                                triggered.add(Flag::BarrierStop);
                                record!(*journal,"kind":"roadblock_stop","unit":format!("b:{cell}"),"target":format!("e:{}",self.spawn.ordinal));
                            }
                            self.stopped_by = stop;
                        }
                        if stop.is_some() {
                            self.movement = t.saturating_add(1);
                            break;
                        }
                    }
                    let speed = (if t < self.slow_until { 0.2 } else { 1. })
                        * (1. + self.doll_slow).max(0.);
                    let def = &s.enemies[self.spawn.enemy];
                    let scale = def
                        .abilities
                        .bomb
                        .filter(|_| t >= self.abilities.accelerate_at)
                        .map_or(1., |b| b.speed_scale);
                    let destination = track.nodes[n.guide].destination;
                    if self.position.distance2(n.destination) > n.reach * n.reach {
                        self.steer(
                            s,
                            destination,
                            self.originium_speed(s) * speed * scale,
                            triggered,
                        );
                        let left = self.position.distance2(n.destination);
                        let passed = self.node + 1 < n.guide && {
                            let delta = Point {
                                row: destination.row - n.destination.row,
                                col: destination.col - n.destination.col,
                            };
                            (self.position.row - n.destination.row) * delta.row
                                + (self.position.col - n.destination.col) * delta.col
                                >= 0.
                        };
                        if !passed && left > n.reach * n.reach {
                            self.movement = t.saturating_add(1);
                            break;
                        }
                    }
                }
                Timing::Unreachable => {
                    self.velocity = Point::default();
                    self.movement = NEVER;
                    break;
                }
                Timing::Jump => {
                    triggered.add(Flag::Teleport);
                    if n.cell != HIDDEN {
                        self.velocity = Point::default();
                        self.position = n.destination;
                    }
                }
                _ => {
                    triggered.add(Flag::Wait);
                }
            }
            self.node += 1;
            if let TrackEnd::Patrol { restart } = track.end
                && self.node + 1 == track.nodes.len()
            {
                self.node = restart;
            }
            self.movement = self.next(s, t);
            if self.movement == NEVER {
                self.velocity = Point::default();
            }
            record!(*journal,"kind":"waypoint","unit":format!("e:{}",self.spawn.ordinal),"node":self.node);
        }
    }
}

impl Unit {
    pub(super) fn blocks_air(&self, s: &Stage) -> bool {
        let op = &s.ops[self.pick.op];
        op.kind == "skybreaker" || op.traits.flight_block_radius.is_some()
    }
    pub(super) fn exposed_to(&self, s: &Stage, enemy: &Target) -> bool {
        !self.blocks_air(s) || enemy.air(s)
    }
}
impl World {
    pub(super) fn block(&mut self, s: &Stage, j: usize) {
        let u = &mut self.units[j];
        let air = u.blocks_air(s);
        let radius_sq = if air {
            let scale = s.ops[u.pick.op]
                .traits
                .flight_block_radius
                .unwrap_or_default();
            (0.8944 * (1. + scale)).powi(2)
        } else {
            BLOCK_RADIUS2
        };
        let age = self.tick - u.deployed;
        if age == 0
            || !(age - 1).is_multiple_of(3)
            || u.hp <= 0
            || u.block == 0
            || !air && s.board.tiles[u.pick.cell as usize].no_ground_block
        {
            return;
        }
        for e in &mut self.active {
            let def = &s.enemies[e.spawn.enemy];
            if e.blocked() || e.air(s) != air || def.unblockable || e.identified() || e.hp <= 0 {
                continue;
            }
            let cell = e.cell(s);
            if cell == HIDDEN || !air && s.board.tiles[cell as usize].no_ground_block {
                continue;
            }
            let from = &s.board.tiles[u.pick.cell as usize];
            let to = &s.board.tiles[cell as usize];
            if !air
                && s.board.highland.is_some()
                && from.fortification != to.fortification
                && !to.stairs
            {
                continue;
            }
            self.triggered.add(Flag::BlockPoll);
            let center = s.board.center(u.pick.cell);
            let d2 = center.distance2(e.position);
            if d2 > radius_sq {
                continue;
            }
            if def.required_block > 1 {
                self.triggered.add(Flag::EnemyMinBlock);
            }
            if u.block < def.required_block || u.block.saturating_sub(u.used) < def.block {
                continue;
            }
            if age == 1 && d2 > 1e-10 && d2 < 0.25 {
                e.position = center.towards(e.position, 0.5 / d2.sqrt());
                self.triggered.add(Flag::Displace);
                record!(self.journal,"kind":"push_on_deploy","unit":format!("a:{j}"),"target":format!("e:{}",e.spawn.ordinal));
            }
            if u.used > 0 {
                self.triggered.add(Flag::MultiBlock);
            }
            u.used += def.block;
            if def.abilities.invisible && e.abilities.visible_until <= self.tick {
                record!(self.journal,"kind":"reveal","unit":format!("e:{}",e.spawn.ordinal));
            }
            e.blocked = Some(j);
            e.blocked_at = self.tick;
            if air {
                self.triggered.add(Flag::AirBlock);
                if s.ops[u.pick.op].traits.flight_block_radius.is_some() {
                    self.triggered.add(Flag::FlightBlock);
                }
            }
            self.triggered.add(Flag::Blocking);
            record!(self.journal,"kind":"block","unit":format!("a:{j}"),"target":format!("e:{}",e.spawn.ordinal));
        }
    }
}
