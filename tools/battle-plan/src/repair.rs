//! Counterexample-guided neighbourhood. The first enemy that got through
//! supplies its path, estimated exposure windows, armor and arrival deadline.
//! A patch changes a slot, not the entire squad; simulation is still the
//! authority on the chronology, including skips caused by waiting for DP.
use super::*;
use crate::stage::{Timing, move_frames};

struct Window {
    cell: u16,
    open: u32,
    close: u32,
}

#[derive(Default)]
pub(super) struct Advice {
    windows: Vec<Window>,
    arrivals: Vec<u32>,
    deadline: u32,
    lost: Option<usize>,
}

impl Advice {
    pub fn capture(
        s: &Stage,
        start: &World,
        w: &World,
        focus: Option<&Focus>,
        outcome: &Outcome,
    ) -> Self {
        let mut me = Self::default();
        let (Some(f), Some(leak)) = (focus, outcome.first_leak) else {
            return me;
        };
        if leak.tick <= start.tick {
            return me;
        }
        me.deadline = leak.tick;
        me.arrivals = w.units[start.units.len()..]
            .iter()
            .map(|u| u.deployed)
            .collect();
        me.lost = outcome
            .first_death
            .filter(|d| d.tick < leak.tick)
            .and_then(|d| d.index.checked_sub(start.units.len()));
        let tr = &s.tracks[f.spawn.track];
        let e = &s.enemies[f.spawn.enemy];
        let mut close = leak.tick;
        // Reconstruct the most urgent interval first. Absolute waits and blocked
        // time are uncertain, so they give no extra credit in this heuristic.
        for pair in tr.nodes.windows(2).rev().take(256) {
            let time = match pair[1].after {
                Timing::Travel(d) => move_frames(d, e),
                Timing::Wait(t) => t,
                _ => 0,
            };
            let open = close.saturating_sub(time);
            if time != 0 && pair[0].cell != HIDDEN {
                me.windows.push(Window {
                    cell: pair[0].cell,
                    open,
                    close,
                })
            }
            close = open;
            if close <= start.tick {
                break;
            }
        }
        me
    }
    pub fn variant(
        &self,
        job: &Job,
        source: &[Pick],
        focus: &Focus,
        rng: &mut Rng,
        b: &Budget,
    ) -> Option<Vec<Pick>> {
        if self.windows.is_empty() || source.is_empty() {
            return None;
        }
        let s = &job.prep.stage;
        let active = self
            .arrivals
            .partition_point(|&t| t <= self.deadline)
            .max(1)
            .min(source.len());
        let roll = rng.next();
        let index = match roll % 7 {
            0 => 0,
            1 => active - 1,
            2 if self.lost.is_some_and(|k| k < active) => self.lost.unwrap(),
            _ => rng.next() as usize % active,
        };
        let old = source[index];
        let initial = job.world.tick;
        let deploy = self.arrivals.get(index).copied().unwrap_or(initial + 1);
        let floor = if index == 0 {
            initial + 1
        } else {
            self.arrivals[index - 1] + 1
        };
        let enemy = &s.enemies[focus.spawn.enemy];
        let flight = s.tracks[focus.spawn.track].air;
        let mut banned = job.world.disabled.clone();
        let mut tiles = job.world.blocked;
        for u in job.world.units.iter().filter(|u| u.hp > 0) {
            tiles.add(u.pick.cell)
        }
        for (i, p) in source.iter().enumerate().take(active) {
            if i != index {
                banned[p.op] = true;
                tiles.add(p.cell)
            }
        }
        let mut best = 0.;
        let mut replacement = None;
        let hold_weight = if roll & 4 == 0 { 1.8 } else { 0.65 };
        let variance = if roll & 1 == 0 { 0.55 } else { 0.16 };
        for (j, row) in job.prep.rows.iter().enumerate() {
            if j & 63 == 0 && b.should_stop() {
                return None;
            }
            let p = row.pick;
            if p == old || banned[p.op] || tiles.has(p.cell) {
                continue;
            }
            let op = &s.ops[p.op];
            if op.effect == Effect::Heal || flight && !op.air {
                continue;
            }
            let arrive = if index == 0 {
                let delay = (op.cost - job.world.dp).max(0) as u32;
                if delay > 0 && s.rules.interval >= crate::stage::MAX_TIME {
                    continue;
                }
                (initial / s.rules.interval + delay)
                    .saturating_mul(s.rules.interval)
                    .max(floor)
            } else {
                let diff = i64::from(op.cost) - i64::from(s.ops[old.op].cost);
                (i64::from(deploy) + diff * i64::from(s.rules.interval.min(2 * FPS)))
                    .clamp(i64::from(floor), i64::from(u32::MAX)) as u32
            };
            if arrive >= self.deadline {
                continue;
            }
            let mut exposure = 0;
            let mut holds = false;
            for window in &self.windows {
                if window.close <= arrive {
                    break;
                }
                if row.mask.has(window.cell) {
                    exposure += window.close - window.open.max(arrive);
                }
                if !flight
                    && window.cell == p.cell
                    && op.block >= enemy.block.max(enemy.required_block)
                {
                    holds = true
                }
            }
            if exposure == 0 && !holds {
                continue;
            }
            let scale = if holds { 1. } else { op.traits.non_blocked };
            let hit = damage(
                (op.attack as f32 * scale).round() as i32,
                enemy.defense,
                enemy.res,
                op.effect,
            ) as f32;
            let attacks = exposure.div_ceil(op.interval) as f32;
            let trade = if holds {
                let taken = damage(enemy.attack, op.defense, op.res, enemy.effect).max(1);
                let lifetime =
                    (op.hp as f32 / taken as f32 * enemy.interval as f32).min((12 * FPS) as f32);
                (lifetime / op.interval as f32 + 1.) * hold_weight
            } else {
                0.
            };
            let rate = f32::from(op.traits.hits)
                + op.traits.aftershock
                + op.traits.drone.map_or(0., |f| f.initial + f.step);
            let damage = (attacks + trade) * hit * rate;
            let chance = (damage / (enemy.hp as f32)).min(1.55);
            let durability = if holds {
                (f32::from(op.block) * 0.18).min(0.6)
            } else {
                0.
            };
            let fit = chance
                + durability
                + 0.1 * row.value
                + if flight && op.air_first { 0.15 } else { 0. };
            let value =
                fit * (1. + variance * (rng.fraction() * 2. - 1.)) / (1. + op.cost as f32 * 0.012);
            if value > best {
                best = value;
                replacement = Some(p)
            }
        }
        let p = replacement?;
        let mut trial = source.to_vec();
        trial[index] = p;
        // A reserve operator or cell may have been promoted into this slot.
        trial.truncate(active);
        trial.extend(
            source[active..]
                .iter()
                .copied()
                .filter(|v| v.op != p.op && v.cell != p.cell),
        );
        Some(trial)
    }
}
