use std::cmp::Ordering;

use crate::level::{Enemy, Stage, Waypoint};
use crate::model::{Action, Cell, Deploy, Goal};
use crate::roster::{DpUpkeep, Operator, SpType, Trigger};

const STEP: f64 = 0.25;
const MAX_SECONDS: usize = 3600;

#[derive(Clone, Copy, Default)]
pub enum Tactic {
    #[default]
    Immediate,
    HoldSkill { operator: usize, from: f64, until: f64 },
    Rotate { slot: usize, at: f64 },
}

pub struct Battle<'a> {
    pub stage: &'a Stage,
    pub feedback: &'a crate::feedback::Feedback,
    pub roster: &'a [Operator],
    pub upkeep: &'a [Option<DpUpkeep>],
    pub expected: usize,
    pub opening: &'a [Action],
    pub opening_cost: f32,
    pub crate_deadline: f64,
    max_actions: usize,
    max_seconds: f64,
    // 从每个检查点到终点的剩余路程，用于索敌和比较未通关候选。
    distance_left: Vec<Vec<f64>>,
}

pub struct Outcome {
    pub actions: Vec<Action>,
    pub killed: usize,
    pub leaked: usize,
    pub life: i32,
    pub finished: bool,
    pub seconds: f64,
    pub route_leaks: Vec<usize>,
    pub deployed: usize,
    damage_fraction: f64,
    pub(crate) first_leak: Option<f64>,
    pub(crate) first_leak_route: Option<usize>,
    pub(crate) dp_at_leak: f32,
}

impl Outcome {
    pub fn meets(&self, goal: Goal, expected: usize) -> bool {
        self.finished
            && self.life > 0
            && self.killed + self.leaked == expected
            && (goal == Goal::Clear || self.leaked == 0)
    }

    pub fn compare(&self, other: &Self, goal: Goal, expected: usize) -> Ordering {
        let met = self.meets(goal, expected);
        let other_met = other.meets(goal, expected);
        met.cmp(&other_met)
            .then_with(|| self.finished.cmp(&other.finished))
            .then_with(|| self.life.cmp(&other.life))
            .then_with(|| self.killed.cmp(&other.killed))
            .then_with(|| {
                if met && other_met {
                    other.deployed.cmp(&self.deployed)
                } else {
                    Ordering::Equal
                }
            })
            .then_with(|| self.damage_fraction.total_cmp(&other.damage_fraction))
            .then_with(|| {
                self.first_leak
                    .unwrap_or(f64::MAX)
                    .total_cmp(&other.first_leak.unwrap_or(f64::MAX))
            })
            .then_with(|| other.deployed.cmp(&self.deployed))
            .then_with(|| other.seconds.total_cmp(&self.seconds))
    }
}

struct Unit {
    choice: Deploy,
    range: Vec<Cell>,
    skill_range: Option<Vec<Cell>>,
    casts: usize,
    hp: f64,
    next_attack: f64,
    sp: f64,
    placed_at: f64,
    skill_until: f64,
    powered_strike: bool,
    upkeep: Option<ActiveUpkeep>,
}

struct ActiveUpkeep {
    cost: DpUpkeep,
    next: f64,
}

struct Mob<'a> {
    kind: &'a Enemy,
    route: usize,
    wave: usize,
    wave_start: f64,
    fragment_start: f64,
    blocks_wave: bool,
    next: usize,
    row: f64,
    col: f64,
    cell: Cell,
    hidden: bool,
    wait: f64,
    remaining: f64,
    hp: f64,
    blocker: Option<usize>,
    next_attack: f64,
}

impl Mob<'_> {
    fn travel(&mut self, battle: &Battle<'_>, now: f64) -> bool {
        let route = &battle.stage.routes[self.route].points;
        let step_end = now + STEP;
        let mut seconds = STEP;
        loop {
            if self.wait > 0.0 {
                let used = seconds.min(self.wait);
                self.wait -= used;
                seconds -= used;
                if self.wait > 0.0 {
                    return false;
                }
            }
            let Some(&point) = route.get(self.next) else {
                return true;
            };
            match point {
                Waypoint::Wait(wait) => self.wait = f64::from(wait),
                Waypoint::WaitUntil { clock, seconds: at } => {
                    let origin = clock.origin(self.wave_start, self.fragment_start);
                    // Absolute waits keep running while the enemy is blocked or attacking.
                    seconds = seconds.min(step_end - (origin + f64::from(at)));
                    if seconds < 0.0 {
                        return false;
                    }
                }
                // PRTS 作战机制 r441625「传送」：消失期间仍在本波中，不能被选中、
                // 阻挡或主动攻击。等待结束后在出口继续消耗本步剩余的移动时间。
                Waypoint::Disappear => {
                    self.hidden = true;
                    self.blocker = None;
                }
                Waypoint::Appear(cell) => {
                    self.hidden = false;
                    self.row = f64::from(cell.row);
                    self.col = f64::from(cell.col);
                    self.cell = cell;
                    self.remaining = battle.distance_left[self.route][self.next];
                }
                Waypoint::Move(cell) => {
                    let dy = f64::from(cell.row) - self.row;
                    let dx = f64::from(cell.col) - self.col;
                    let distance = if dy == 0.0 {
                        dx.abs()
                    } else if dx == 0.0 {
                        dy.abs()
                    } else {
                        dx.hypot(dy)
                    };
                    let speed = f64::from(self.kind.speed);
                    self.remaining = distance + battle.distance_left[self.route][self.next];
                    if distance > 0.0 && speed == 0.0 {
                        return false;
                    }
                    if distance > seconds * speed {
                        let fraction = seconds * speed / distance;
                        self.row += dy * fraction;
                        self.col += dx * fraction;
                        self.cell = Cell {
                            row: self.row.round() as i32,
                            col: self.col.round() as i32,
                        };
                        self.remaining -= seconds * speed;
                        return false;
                    }
                    self.row = f64::from(cell.row);
                    self.col = f64::from(cell.col);
                    self.cell = cell;
                    if distance > 0.0 {
                        seconds -= distance / speed;
                    }
                }
            }
            self.next += 1;
        }
    }
}

pub fn attack_cells(op: &Operator, deploy: Deploy) -> impl Iterator<Item = Cell> + '_ {
    oriented_cells(&op.range, deploy)
}

pub(crate) fn oriented_cells(offsets: &[Cell], deploy: Deploy) -> impl Iterator<Item = Cell> + '_ {
    offsets.iter().map(move |&offset| {
        let delta = deploy.direction.offset(offset);
        Cell {
            row: deploy.cell.row + delta.row,
            col: deploy.cell.col + delta.col,
        }
    })
}

impl<'a> Battle<'a> {
    pub fn new(
        stage: &'a Stage,
        roster: &'a [Operator],
        upkeep: &'a [Option<DpUpkeep>],
        max_actions: usize,
        max_seconds: f64,
        feedback: &'a crate::feedback::Feedback,
    ) -> Self {
        let distance_left = stage
            .routes
            .iter()
            .map(|route| {
                let mut suffix = vec![0.0; route.points.len()];
                let mut last: Option<Cell> = None;
                let mut distance = 0.0;
                for (i, point) in route.points.iter().enumerate().rev() {
                    if let Waypoint::Move(cell) | Waypoint::Appear(cell) = point {
                        if let Some(to) = last {
                            distance +=
                                f64::from(to.row - cell.row).hypot(f64::from(to.col - cell.col));
                        }
                        // 出口至后一格计入路程，入口至出口的瞬移不计。
                        last = matches!(point, Waypoint::Move(_)).then_some(*cell);
                    }
                    suffix[i] = distance;
                }
                suffix
            })
            .collect();
        Self {
            stage,
            feedback,
            roster,
            upkeep,
            opening: &[],
            opening_cost: 0.0,
            crate_deadline: 0.0,
            expected: stage.waves.iter().map(|w| w.spawns.len()).sum(),
            max_actions,
            max_seconds,
            distance_left,
        }
    }

    pub fn run(&self, plan: &[Deploy]) -> Outcome {
        self.run_variant(plan, Tactic::Immediate)
    }

    pub fn run_variant(&self, plan: &[Deploy], tactic: Tactic) -> Outcome {
        let mut withdrawn = None;
        let stage = self.stage;
        let mut result = Outcome {
            actions: self.opening.to_vec(),
            killed: 0,
            leaked: 0,
            life: stage.life_points,
            finished: false,
            seconds: 0.0,
            route_leaks: vec![0; stage.routes.len()],
            deployed: 0,
            damage_fraction: 0.0,
            first_leak: None,
            first_leak_route: None,
            dp_at_leak: 0.0,
        };
        let mut units: Vec<Unit> = Vec::with_capacity(plan.len());
        let mut mobs = Vec::new();
        let mut dp = stage.initial_dp - self.opening_cost;
        let mut first_deploy = match self.opening.last() {
            Some(Action::Crate { at, .. }) => at + 0.5,
            _ => 0.5,
        };
        // 首波从其他线路到来时先保住开局，再在受影响的第一名敌人出生前用箱子改道。
        let mut pending = None;
        if let ([Action::Crate { cell, cost, .. }], Some(first)) = (self.opening, plan.first()) {
            let op = &self.roster[first.operator];
            let interval = f64::from(stage.dp_interval);
            let need = (op.cost as f32 + *cost as f32 - stage.initial_dp).max(0.0).ceil();
            if self.crate_deadline > 0.0 && interval > 0.0 && self.upkeep[first.operator].is_none()
                && f64::from(need) * interval + 1.0 < self.crate_deadline.min(self.max_seconds)
            {
                result.actions.clear();
                dp = stage.initial_dp;
                first_deploy = 0.5;
                pending = Some((*cell, *cost));
            }
        }
        let mut next_dp = f64::from(stage.dp_interval);
        let mut next_upkeep = f64::INFINITY;
        let mut wave_index = 0;
        let mut wave_start = 0.0;
        let mut next_spawn = 0;
        let mut transition_at = None;
        for tick in 0..=MAX_SECONDS * 4 {
            let now = tick as f64 * STEP;
            result.seconds = now;
            if let Some(wave) = stage.waves.get(wave_index) {
                while let Some(spawn) = wave.spawns.get(next_spawn) {
                    if f64::from(spawn.time) > now - wave_start + 1e-6 {
                        break;
                    }
                    let route = &stage.routes[spawn.route];
                    let Some(Waypoint::Move(start)) = route.points.first() else {
                        unreachable!()
                    };
                    let kind = &stage.enemies[&spawn.enemy];
                    mobs.push(Mob {
                        kind,
                        route: spawn.route,
                        wave: wave_index,
                        wave_start,
                        fragment_start: wave_start + f64::from(spawn.fragment_start),
                        blocks_wave: spawn.blocks_wave,
                        next: 1,
                        row: f64::from(start.row),
                        col: f64::from(start.col),
                        cell: *start,
                        hidden: matches!(route.points.get(1), Some(Waypoint::Disappear)),
                        wait: 0.0,
                        hp: f64::from(kind.hp),
                        remaining: self.distance_left[spawn.route][0],
                        blocker: None,
                        next_attack: now + f64::from(kind.interval) * 0.5,
                    });
                    next_spawn += 1;
                }
            }
            if stage.dp_interval > 0.0 && now + 1e-8 >= next_dp {
                let interval = f64::from(stage.dp_interval);
                let points = ((now + 1e-8 - next_dp) / interval).floor() + 1.0;
                dp = (dp + points as f32).min(stage.max_dp);
                next_dp += points * interval;
            }
            if now + 1e-8 >= next_upkeep {
                next_upkeep = f64::INFINITY;
                for unit in &mut units {
                    let Some(upkeep) = &mut unit.upkeep else {
                        continue;
                    };
                    if unit.hp <= 0.0 {
                        continue;
                    }
                    if now + 1e-8 >= upkeep.next {
                        // No simulated status consumes Lee's shield, so charge only its first purchase.
                        let amount = if let Some(cost) =
                            upkeep.cost.shield_cost.filter(|&cost| dp >= cost)
                        {
                            upkeep.cost.shield_cost = None;
                            cost
                        } else {
                            upkeep.cost.amount
                        };
                        if dp < amount {
                            unit.hp = 0.0;
                            continue;
                        }
                        dp -= amount;
                        upkeep.next += upkeep.cost.interval;
                    }
                    next_upkeep = next_upkeep.min(upkeep.next);
                }
            }
            if let Tactic::Rotate { slot, at } = tactic {
                if withdrawn.is_none() && now >= at {
                    let Some(unit) = units.get_mut(slot) else { break };
                    if unit.hp <= 0.0 || now > self.max_seconds || result.actions.len() >= self.max_actions {
                        break;
                    }
                    let choice = unit.choice;
                    let op = &self.roster[choice.operator];
                    // 保留索引以便清除阻挡关系。新部署重新初始化技能、仇恨顺序与持续扣费。
                    unit.hp = 0.0;
                    dp = (dp + (op.cost / 2) as f32).min(stage.max_dp);
                    withdrawn = Some(now);
                    result.actions.push(Action::Retreat { at: now, choice });
                    first_deploy = now + 0.5;
                }
            }
            // 同一刻只下一个干员，输出的顺序可按游戏内操作逐步执行。
            if let (Some((cell, cost)), Some(first)) = (pending, units.first()) {
                if now >= self.crate_deadline || now > self.max_seconds || result.actions.len() >= self.max_actions {
                    break;
                }
                if now >= first.placed_at + 0.5 && dp >= cost as f32 {
                    dp -= cost as f32;
                    result.actions.push(Action::Crate { at: now, cell, cost });
                    pending = None;
                    first_deploy = now + 0.5;
                }
            } else if let Some(&choice) = plan.get(units.len()) {
                let op = &self.roster[choice.operator];
                let repeat = matches!(tactic, Tactic::Rotate { .. }) && units.len() + 1 == plan.len();
                let cost = if repeat { op.cost * 3 / 2 } else { op.cost };
                let rested = !repeat || withdrawn.is_some_and(|at| now >= at + op.redeploy + 1.0);
                if rested && now >= first_deploy
                    && now <= self.max_seconds
                    && result.actions.len() < self.max_actions
                    && dp >= cost as f32
                    && self.feedback.ready(
                        result.actions.len(),
                        op,
                        false,
                        now,
                        stage.dp_interval,
                    )
                    && units.iter().filter(|u| u.hp > 0.0).count() < stage.deploy_limit
                {
                    dp -= cost as f32;
                    let upkeep = self.upkeep[choice.operator].map(|cost| {
                        let next = now + cost.interval;
                        next_upkeep = next_upkeep.min(next);
                        ActiveUpkeep { cost, next }
                    });
                    units.push(Unit {
                        choice,
                        range: attack_cells(op, choice).collect(),
                        skill_range: op.skill.as_ref().and_then(|s| s.range.as_deref())
                            .map(|range| oriented_cells(range, choice).collect()),
                        casts: 0,
                        hp: op.hp,
                        next_attack: now + op.attack_interval * 0.5,
                        sp: op.skill.as_ref().map_or(0.0, |s| s.initial_sp),
                        placed_at: now,
                        skill_until: -1.0,
                        powered_strike: false,
                        upkeep,
                    });
                    result.actions.push(Action::Deploy { at: now, choice, cost });
                }
            }
            self.allies_act(now, &mut units, &mut mobs, &mut dp, &mut result, tactic);
            self.enemies_act(now, &mut units, &mut mobs, dp, &mut result);
            if result.life <= 0 {
                break;
            }
            if let Some(wave) = stage.waves.get(wave_index) {
                let script_end = wave_start + f64::from(wave.duration);
                if next_spawn == wave.spawns.len() && now >= script_end {
                    let timed_out =
                        wave.max_wait >= 0.0 && now >= script_end + f64::from(wave.max_wait);
                    if timed_out || !mobs.iter().any(|m| m.wave == wave_index && m.blocks_wave) {
                        transition_at.get_or_insert(now + f64::from(wave.post_delay));
                    }
                    if transition_at.is_some_and(|at| now >= at) {
                        wave_index += 1;
                        wave_start = now;
                        next_spawn = 0;
                        transition_at = None;
                    }
                }
            }
            if wave_index == stage.waves.len() && mobs.is_empty() {
                result.finished = true;
                break;
            }
        }
        if pending.is_some() {
            result.finished = false;
            result.deployed = 0;
            return result;
        }
        result.deployed = units.len();
        result
    }

    fn allies_act(
        &self,
        now: f64,
        units: &mut [Unit],
        mobs: &mut [Mob<'_>],
        dp: &mut f32,
        out: &mut Outcome,
        tactic: Tactic,
    ) {
        for index in 0..units.len() {
            let unit = &mut units[index];
            if unit.hp <= 0.0 {
                continue;
            }
            let op = &self.roster[unit.choice.operator];
            let mut ready_skill = None;
            if let Some(skill) = &op.skill {
                if let Some(stance) = skill.stance.filter(|_| now < unit.skill_until) {
                    unit.hp = (unit.hp + stance.regen * op.hp * STEP).min(op.hp);
                }
                if now >= unit.skill_until && !unit.powered_strike {
                    if matches!(skill.sp_type, SpType::Time)
                        && now > unit.placed_at
                        && now > unit.skill_until
                    {
                        unit.sp += STEP;
                    }
                    if unit.sp >= skill.sp_cost
                        && (skill.trigger == Trigger::Auto
                            || (now <= self.max_seconds
                                && !matches!(tactic, Tactic::HoldSkill { operator, from, until }
                                    if operator == unit.choice.operator && now >= from && now < until)
                                && out.actions.len() < self.max_actions
                                && self.feedback.ready(
                                    out.actions.len(),
                                    op,
                                    true,
                                    now,
                                    self.stage.dp_interval,
                                )))
                    {
                        ready_skill = Some(skill);
                    }
                }
            }
            let attack_due = now >= unit.next_attack;
            // 架势无需等待目标，切换当帧起仅攻击阻挡的敌人。
            let sweeping = op.skill.as_ref().is_some_and(|s| {
                s.stance.is_some() && (now < unit.skill_until || ready_skill.is_some())
            });
            let needs_target = attack_due || ready_skill.is_some_and(|skill| skill.dp <= 0);
            let unit = &units[index];
            // 开技决策要能看见扩展范围里的目标，包括普攻范围外的第一波敌人。
            let armed = ready_skill.or_else(|| op.skill.as_ref().filter(|_| now < unit.skill_until));
            let range = armed.and(unit.skill_range.as_ref()).unwrap_or(&unit.range);
            let mut enemy_target = None;
            let mut additional = Vec::new();
            let mut heal_target = None;
            if needs_target && op.heals {
                heal_target = units
                    .iter()
                    .enumerate()
                    .filter(|(_, ally)| {
                        ally.hp > 0.0
                            && ally.hp < self.roster[ally.choice.operator].hp
                            && unit.range.contains(&ally.choice.cell)
                    })
                    .min_by(|(_, a), (_, b)| {
                        (a.hp / self.roster[a.choice.operator].hp)
                            .total_cmp(&(b.hp / self.roster[b.choice.operator].hp))
                    })
                    .map(|(i, _)| i);
            } else if needs_target && op.can_attack {
                let targets = mobs
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| {
                        m.hp > 0.0
                            && !m.hidden
                            && (m.blocker == Some(index)
                                || !sweeping && (op.hits_air || !self.stage.routes[m.route].flying)
                                    && range.contains(&m.cell))
                    })
                    .map(|(i, _)| i);
                let priority = |&i: &usize, &j: &usize| {
                    let (a, b) = (&mobs[i], &mobs[j]);
                    (b.blocker == Some(index))
                        .cmp(&(a.blocker == Some(index)))
                        .then_with(|| a.remaining.total_cmp(&b.remaining))
                        .then(i.cmp(&j))
                };
                let limit = if sweeping {
                    usize::MAX
                } else if op.sub_profession == "centurion" {
                    op.block.max(1) as usize
                } else {
                    armed.map_or(1, |s| s.max_targets)
                };
                if limit == 1 || !attack_due {
                    enemy_target = targets.min_by(priority);
                } else {
                    additional.extend(targets);
                    additional.sort_unstable_by(priority);
                    additional.truncate(limit);
                    enemy_target = additional.pop();
                }
            }
            let unit = &mut units[index];
            if let Some(skill) = ready_skill
                .filter(|skill| sweeping || skill.dp > 0 || skill.second_cast.is_some()
                    || skill.duration < 0.0 || heal_target.is_some() || enemy_target.is_some())
            {
                unit.sp = 0.0;
                unit.casts += 1;
                let permanent = sweeping || skill.duration < 0.0
                    || (unit.casts >= 2 && skill.second_cast.is_some());
                unit.skill_until = if permanent { f64::INFINITY } else { now + skill.duration };
                unit.powered_strike = !permanent && skill.duration == 0.0
                    && (skill.attack_scale != 1.0 || skill.atk_bonus != 0.0 || skill.hits > 1);
                *dp = (*dp + skill.dp as f32).min(self.stage.max_dp);
                if matches!(skill.trigger, Trigger::Manual) {
                    out.actions.push(Action::Skill {
                        at: now,
                        operator: unit.choice.operator,
                    });
                }
            }
            if !attack_due || (heal_target.is_none() && enemy_target.is_none()) {
                continue;
            }
            let active = op
                .skill
                .as_ref()
                .filter(|_| unit.powered_strike || now < unit.skill_until);
            let second = active.and_then(|s| s.second_cast).filter(|_| unit.casts >= 2);
            let attack = active.map_or(op.atk, |s| {
                op.atk * (1.0 + second.map_or(s.atk_bonus, |bonus| bonus.atk)) * s.attack_scale
            });
            let interval = active.map_or(op.attack_interval, |s| {
                let speed = second.map_or(s.attack_speed_bonus, |bonus| bonus.speed);
                op.attack_interval * op.attack_speed / (op.attack_speed + speed).clamp(10.0, 600.0)
            });
            let hits = active.map_or(1, |s| s.hits);
            unit.next_attack = next_attack(now, unit.next_attack, interval);
            unit.powered_strike = false;
            if let Some(skill) = &op.skill {
                if now >= unit.skill_until && matches!(skill.sp_type, SpType::Attack) {
                    unit.sp = (unit.sp + 1.0).min(skill.sp_cost);
                }
            }
            if let Some(i) = enemy_target {
                let mut strike = |m: &mut Mob<'_>| {
                    let damage = damage(attack, op.arts, m.kind.def.into(), m.kind.res.into())
                        * f64::from(hits);
                    out.damage_fraction += damage.min(m.hp) / f64::from(m.kind.hp);
                    m.hp -= damage;
                    if m.hp <= 0.0 {
                        out.killed += 1;
                        *dp = (*dp + self.stage.dp_per_kill).min(self.stage.max_dp);
                    }
                };
                strike(&mut mobs[i]);
                for target in additional {
                    strike(&mut mobs[target]);
                }
            } else if let Some(i) = heal_target {
                let max_hp = self.roster[units[i].choice.operator].hp;
                units[i].hp = (units[i].hp + attack * f64::from(hits)).min(max_hp);
            }
        }
    }

    fn enemies_act(
        &self,
        now: f64,
        units: &mut [Unit],
        mobs: &mut Vec<Mob<'_>>,
        dp: f32,
        out: &mut Outcome,
    ) {
        let mut blocked = [0; 13]; // 12 名干员加一次撤退后再部署。
        for m in mobs.iter_mut().filter(|m| m.hp > 0.0) {
            m.blocker = m.blocker.filter(|i| units[*i].hp > 0.0);
            if let Some(i) = m.blocker {
                blocked[i] += m.kind.block_cost;
            }
        }
        for m in mobs.iter_mut().filter(|m| m.hp > 0.0) {
            m.blocker = m.blocker.filter(|i| units[*i].hp > 0.0);
            if !m.hidden
                && m.blocker.is_none()
                && !self.stage.routes[m.route].flying
                && m.kind.block_cost > 0
            {
                for (i, unit) in units.iter().enumerate() {
                    let op = &self.roster[unit.choice.operator];
                    let extra = op.skill.as_ref().and_then(|s| s.stance)
                        .filter(|_| now < unit.skill_until).map_or(0, |s| s.block);
                    if unit.hp > 0.0
                        && op.block + extra - blocked[i] >= m.kind.block_cost
                        && unit.choice.cell == m.cell
                    {
                        m.blocker = Some(i);
                        blocked[i] += m.kind.block_cost;
                        break;
                    }
                }
            }
            let mut attacked = false;
            if !m.hidden && m.kind.atk > 0.0 && now >= m.next_attack {
                let target = m.blocker.or_else(|| {
                    if !m.kind.ranged {
                        return None;
                    }
                    units.iter().rposition(|u| {
                        u.hp > 0.0
                            && (f64::from(u.choice.cell.row) - m.row)
                                .hypot(f64::from(u.choice.cell.col) - m.col)
                                <= f64::from(m.kind.range)
                    })
                });
                if let Some(i) = target {
                    let unit = &mut units[i];
                    let op = &self.roster[unit.choice.operator];
                    let defense = op
                        .skill
                        .as_ref()
                        .filter(|_| now < unit.skill_until)
                        .map_or(op.def, |s| op.def * (1.0 + s.def_bonus));
                    unit.hp -= damage(m.kind.atk.into(), m.kind.arts, defense, op.res);
                    if let Some(skill) = &op.skill {
                        if matches!(skill.sp_type, SpType::Hit) && now >= unit.skill_until {
                            unit.sp = (unit.sp + 1.0).min(skill.sp_cost);
                        }
                    }
                    m.next_attack = next_attack(now, m.next_attack, f64::from(m.kind.interval));
                    attacked = true;
                }
            }
            if m.blocker.is_none() && !attacked && m.travel(self, now) {
                out.leaked += 1;
                out.route_leaks[m.route] += 1;
                if out.first_leak.is_none() {
                    out.first_leak = Some(now);
                    out.first_leak_route = Some(m.route);
                    out.dp_at_leak = dp;
                }
                out.life = (out.life - m.kind.life_loss).max(0);
                m.hp = 0.0;
            }
        }
        mobs.retain(|m| m.hp > 0.0);
    }
}

fn damage(attack: f64, arts: bool, defense: f64, res: f64) -> f64 {
    let reduced = if arts {
        attack * (1.0 - res / 100.0)
    } else {
        attack - defense
    };
    reduced.max(attack * 0.05)
}

// 连续攻击保留亚步长余量；脱战空等不能积攒下次攻击的时间。
fn next_attack(now: f64, due: f64, interval: f64) -> f64 {
    let start = if now - due < STEP { due } else { now };
    start + interval
}
