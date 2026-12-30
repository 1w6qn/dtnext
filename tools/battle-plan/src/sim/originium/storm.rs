use super::*;
use crate::stage::enemy::Storm;

#[derive(Clone, Serialize)]
struct Trace {
    beacon: usize,
    goal: u16,
    path: Vec<u16>,
    next: usize,
}

impl Trace {
    fn valid(&self, world: &World, s: &Stage, actor: &Target) -> bool {
        if actor
            .track(s)
            .nodes
            .get(actor.node + 1)
            .is_some_and(|n| n.after == Timing::Unreachable)
        {
            return false;
        }
        world.active.iter().any(|e| {
            e.spawn.ordinal == self.beacon
                && e.hp > 0
                && e.beacon_locked(s)
                && e.cell(s) == self.goal
        })
    }
}

#[derive(Clone, Serialize)]
pub(super) struct Flow {
    since: u32,
    damage: i32,
    radius: f32,
    target_radius: f32,
    trace: Option<Trace>,
}

impl Flow {
    pub(super) fn stamp(&self, mut push: impl FnMut(u64)) {
        push((self.since as u64) << 32 | self.damage as u64);
        push((self.radius.to_bits() as u64) << 32 | self.target_radius.to_bits() as u64);
        if let Some(trace) = &self.trace {
            push(trace.beacon as u64);
            push(trace.goal as u64);
            push(trace.next as u64);
            push(trace.path.len() as u64);
            for &cell in &trace.path {
                push(cell as u64);
            }
        } else {
            push(u64::MAX);
        }
    }
}

impl Target {
    pub(in crate::sim) fn beacon_locked(&self, s: &Stage) -> bool {
        matches!(
            s.enemies[self.spawn.enemy].abilities.originium,
            Some(Originium::Beacon)
        )
    }
}

impl World {
    fn storms<'a>(&'a self, s: &'a Stage) -> impl Iterator<Item = (Point, f32, i32, f32)> + 'a {
        self.active.iter().filter_map(move |e| {
            let Some(Originium::Storm(rule)) = s.enemies[e.spawn.enemy].abilities.originium else {
                return None;
            };
            if e.hp <= 0 || e.cell(s) == HIDDEN {
                return None;
            }
            let flow = e.originium.as_deref().and_then(|o| o.storm.as_deref());
            let radius = flow.map_or(rule.radius, |f| f.radius);
            let damage = flow.map_or(rule.damage, |f| f.damage);
            Some((e.position, radius, damage, rule.sp))
        })
    }

    pub(in crate::sim) fn storm_aura(&self, s: &Stage, cell: u16) -> Option<(i32, f32)> {
        if cell == HIDDEN {
            return None;
        }
        let center = s.board.center(cell);
        self.storms(s)
            .filter(|(p, radius, _, _)| p.distance2(center) <= (radius + 0.25).powi(2))
            .map(|(_, _, damage, sp)| (damage, sp))
            .max_by_key(|&(damage, _)| damage)
    }

    pub(super) fn in_storm(&self, s: &Stage, target: &Target) -> bool {
        self.storms(s)
            .any(|(p, radius, _, _)| target.overlaps(s, p, radius))
    }

    fn trace_beacon(&self, s: &Stage, i: usize, b: &Budget) -> Result<Option<Trace>> {
        // AdvancedSelectorWithTagAndBuffKey 的 CREATED_TIME_DES 先按创建时间倒序取一名，
        // TargetRootTileSelector 收到的是单一格。active 按注册顺序追加。
        let Some(beacon) = self
            .active
            .iter()
            .rfind(|e| e.hp > 0 && e.beacon_locked(s) && e.cell(s) != HIDDEN)
        else {
            return Ok(None);
        };
        let goal = beacon.cell(s);
        let actor = &self.active[i];
        let route = actor.track(s);
        let Some(mut path) = s.board.path(
            actor.cell(s),
            goal,
            route.air,
            route.diag,
            route.every_tile,
            b,
        )?
        else {
            return Ok(None);
        };
        if path.is_empty() {
            path.push(goal);
        }
        Ok(Some(Trace {
            beacon: beacon.spawn.ordinal,
            goal,
            path,
            next: 0,
        }))
    }

    pub(in crate::sim) fn storm_movement(&mut self, s: &Stage, i: usize) -> bool {
        let e = &mut self.active[i];
        let Some(trace) = e
            .originium
            .as_deref_mut()
            .and_then(|o| o.storm.as_deref_mut())
            .and_then(|f| f.trace.as_mut())
        else {
            return false;
        };
        e.movement = e.movement.max(self.tick.saturating_add(1));
        // TracePositionCursor.CheckReached 使用 0.05 格，选格器的 0.3 仅用于搜索。
        let step = e.stats.speed * crate::stage::STEP_SECONDS as f32;
        let reach2 = 0.05_f32.powi(2).max(step.powi(2));
        while let Some(&cell) = trace.path.get(trace.next) {
            let point = s.board.center(cell);
            if e.position.distance2(point) > reach2 {
                e.steer(s, point, e.stats.speed, &mut self.triggered);
                return true;
            }
            trace.next += 1;
        }
        e.velocity = Point::default();
        true
    }

    pub(super) fn storm_tick(
        &mut self,
        s: &Stage,
        i: usize,
        rule: Storm,
        b: &Budget,
    ) -> Result<()> {
        let e = &mut self.active[i];
        if e.cell(s) == HIDDEN {
            return Ok(());
        }
        let center = e.position;
        let ordinal = e.spawn.ordinal;
        let mut flow = e
            .originium
            .as_deref_mut()
            .and_then(|o| o.storm.take())
            .unwrap_or_else(|| {
                Box::new(Flow {
                    since: self.tick,
                    damage: rule.damage,
                    radius: rule.radius,
                    target_radius: rule.radius,
                    trace: None,
                })
            });
        self.triggered.add(Flag::StormAura);
        let elapsed = self.tick.saturating_sub(flow.since);
        // TraceTargetAbility 保留仍能追踪且位于原格的目标，只有失效才再次寻路。
        if health::periodic(elapsed, 2.)
            && !flow
                .trace
                .as_ref()
                .is_some_and(|trace| trace.valid(self, s, &self.active[i]))
        {
            flow.trace = self.trace_beacon(s, i, b)?;
            if let Some(trace) = &flow.trace {
                self.triggered.add(Flag::StormTrace);
                record!(self.journal,"kind":"storm_trace","unit":format!("e:{ordinal}"),
                    "target":format!("e:{}",trace.beacon),"cell":trace.goal);
            }
        }
        // stormCtrl 切回 0 模式，计数仅含实际发生切换的地块。
        let mut drained = 0_i32;
        if health::periodic(elapsed, 1.) {
            for (cell, tile) in s.board.tiles.iter().enumerate() {
                let cell = cell as u16;
                // FindTilesInCircleByMapPos 按格心与风暴根位置间的距离做 MathUtil.LE。
                if tile.terrain.pollution.is_some_and(|p| p.mutable)
                    && health::fixed(center.distance2(s.board.center(cell)).sqrt())
                        - health::fixed(flow.radius)
                        < health::EPSILON
                    && self.drain_pollution(cell)
                {
                    drained += 1;
                }
            }
        }
        // killLrboom 立即触发 stormCtrl，并在 InstantKill 前禁止 lrboom[triggerTile]。
        let mut consumed = 0_i32;
        for target in &mut self.active {
            if target.hp > 0
                && matches!(
                    s.enemies[target.spawn.enemy].abilities.originium,
                    Some(Originium::Bug)
                )
                && target.cell(s) != HIDDEN
                && target.overlaps(s, center, flow.radius)
            {
                target.originium.get_or_insert_default().consumed = true;
                target.hp = Hp::ZERO;
                consumed += 1;
                record!(self.journal,"kind":"storm_consume","unit":format!("e:{ordinal}"),
                    "target":format!("e:{}",target.spawn.ordinal));
            }
        }
        let count = drained + consumed;
        if count > 0 {
            self.triggered.add(Flag::StormGrowth);
            flow.target_radius =
                (flow.target_radius + rule.radius_step * count as f32).min(rule.max_radius);
            flow.damage = flow
                .damage
                .saturating_add(rule.damage_step.saturating_mul(count))
                .min(rule.max_damage);
            record!(self.journal,"kind":"storm_growth","unit":format!("e:{ordinal}"),
                "tiles":drained,"consumed":consumed,"damage":flow.damage,
                "radius":flow.radius,"target_radius":flow.target_radius);
        }
        // ctrl_radius 独立于伤害，按每次触发追加 unit_radius，最后一次只补余量。
        if flow.radius < flow.target_radius && health::periodic(elapsed, 0.03) {
            flow.radius = (flow.radius + 0.0083).min(flow.target_radius);
        }
        self.active[i].originium.get_or_insert_default().storm = Some(flow);
        Ok(())
    }
}
