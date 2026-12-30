use super::plan::Order;
use super::stage::{Enemy, Route};
use super::{array, int, n, s, scale, Action, Cell, Context, Deployment, Member, Stage};
use anyhow::{ensure, Result};
use serde_json::Value;
use std::time::Instant;

mod enemies;
mod hit;
mod skills;
mod summons;
mod talents;

const DT: f64 = 0.5;

#[derive(Clone, Default)]
pub(super) struct Counters {
    pub spawns: i64,
    pub deaths: i64,
    pub withdrawals: i64,
    pub kills: i64,
    pub damage: f64,
    pub heal: f64,
    pub casts: i64,
    pub first: f64,
}

#[derive(Default)]
pub(super) struct EnemyCounters {
    pub encounters: i64,
    pub kills: i64,
}

struct Random(u32);

impl Random {
    fn draw(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let mut v = (self.0 ^ (self.0 >> 15)).wrapping_mul(self.0 | 1);
        v ^= v.wrapping_add((v ^ (v >> 7)).wrapping_mul(v | 61));
        (v ^ (v >> 14)) as f64 / 4_294_967_296.0
    }
}

#[derive(Default)]
struct Unit {
    active: bool,
    cell: Cell,
    direction: i32,
    deployed: f64,
    expires: Option<f64>,
    first_attack: bool,
    kills_on_cast: i64,
    stats: talents::Passive,
    last_attack: f64,
    killed: i64,
    damaged: bool,
    bonus_hp: f64,
    casts: i64,
    ready: f64,
    hp: f64,
    max_hp: f64,
    shield: f64,
    shield_until: f64,
    shield_decay: f64,
    next_attack: f64,
    stun_until: f64,
    counter_ready: f64,
    sp: f64,
    casts_left: i64,
    casting: bool,
    started: f64,
    until: f64,
    next_dot: f64,
    next_hot: f64,
    ammo: i64,
    hits: i64,
    taken: i64,
    charged: i64,
    occupied: i64,
    aura_atk: f64,
    aura_def: f64,
    aura_dodge: f64,
    conceal: bool,
}

impl Unit {
    fn board(&self, member: &Member, now: f64) -> &'static Value {
        if self.casting && self.until > now {
            member.skill.board
        } else {
            &Value::Null
        }
    }

    fn block(&self, member: &Member, now: f64) -> i64 {
        let board = self.board(member, now);
        if !self.active
            || self.stun_until > now
            || !member.melee()
            || n(&board["skill_block_none"]) > 0.0
        {
            return 0;
        }
        (member.block + int(&board["block_cnt"]) + int(&board["attack@block_cnt"])).max(0)
    }

    fn gain(&mut self, member: &Member, amount: f64) {
        if !self.casting && member.skill.kind != "PASSIVE" && member.skill.sp_cost > 0.0 {
            self.sp = (self.sp + amount).min(member.skill.sp_cost);
        }
    }
}

#[derive(Default)]
struct Debuff {
    amount: f64,
    until: f64,
}

impl Debuff {
    fn apply(&mut self, now: f64, amount: f64, duration: f64) {
        if duration > 0.0 && amount > 0.0 {
            self.amount = self.value(now).max(amount);
            self.until = self.until.max(now + duration);
        }
    }
    fn value(&self, now: f64) -> f64 {
        if self.until > now {
            self.amount
        } else {
            0.0
        }
    }
}

#[derive(Default)]
struct Status {
    slow: Debuff,
    weak: Debuff,
    fragile: Debuff,
    fragile_arts: Debuff,
    def_down: Debuff,
    res_down: Debuff,
    speed_down: Debuff,
    dot: Debuff,
    dot_by: usize,
    stun_until: f64,
    sleep_until: f64,
    root_until: f64,
    free_until: f64,
    cold_until: f64,
    silence_until: f64,
}

struct TimedSkill {
    data: &'static Value,
    ready: f64,
    until: f64,
}

struct Foe<'a> {
    spec: &'a Enemy,
    path: &'a Route,
    index: usize,
    kind: usize,
    hp: f64,
    encountered: bool,
    next_attack: f64,
    distance: f64,
    position: (f64, f64),
    cell: Cell,
    blocked: Option<usize>,
    skills: Vec<TimedSkill>,
    controls: Vec<TimedSkill>,
    status: Status,
    bonus: enemies::Bonus,
}

impl Foe<'_> {
    fn progress(&self) -> f64 {
        self.distance / self.path.length.max(1.0)
    }

    fn refresh(&mut self) {
        self.position = self.path.position(self.distance);
        self.cell = Cell(
            self.position.0.round() as i32,
            self.position.1.round() as i32,
        );
    }

    fn def(&self, now: f64) -> f64 {
        (self.spec.stats.def * self.bonus.def + self.bonus.def_flat
            - self.status.def_down.value(now))
        .max(0.0)
    }

    fn period(&self, now: f64) -> f64 {
        self.spec
            .stats
            .period(self.bonus.speed - self.status.speed_down.value(now))
    }
}

pub(super) struct Battle<'a> {
    pub stage: &'a Stage,
    pub roster: &'a [Member],
    pub deployment: &'a Deployment,
    pub stats: Vec<Counters>,
    pub enemy_stats: Vec<EnemyCounters>,
    pub events: Vec<(f64, &'static str, i64, f64)>,
    pub kills: i64,
    pub missed: i64,
    pub life: i64,
    pub time: f64,
    pub skipped: usize,
    pub action_cursor: usize,
    pub executed: Vec<(f64, Order)>,
    units: Vec<Unit>,
    foes: Vec<Foe<'a>>,
    spawn_cursor: usize,
    random: Random,
    dp: f64,
    last_cost: f64,
    stopwatch: f64,
    next_order: f64,
    waiting: Option<f64>,
    satisfied: Option<f64>,
}

impl<'a> Battle<'a> {
    pub fn new(
        stage: &'a Stage,
        roster: &'a [Member],
        deployment: &'a Deployment,
        seed: u32,
    ) -> Self {
        Self {
            stage,
            roster,
            deployment,
            stats: roster.iter().map(|_| Counters::default()).collect(),
            units: roster.iter().map(|_| Unit::default()).collect(),
            enemy_stats: stage
                .enemies
                .iter()
                .map(|_| EnemyCounters::default())
                .collect(),
            foes: Vec::new(),
            events: Vec::new(),
            kills: 0,
            missed: 0,
            life: stage.life,
            time: 0.0,
            skipped: 0,
            action_cursor: 0,
            spawn_cursor: 0,
            executed: Vec::new(),
            random: Random(if seed == 0 { 0x9e37_79b9 } else { seed }),
            dp: stage.initial_cost,
            last_cost: stage.initial_cost,
            stopwatch: 0.0,
            next_order: 0.0,
            waiting: None,
            satisfied: None,
        }
    }

    pub fn unfinished(&self) -> usize {
        self.stage
            .spawns
            .len()
            .saturating_sub((self.kills + self.missed) as usize)
    }

    pub fn win(&self) -> bool {
        self.life > 0 && self.unfinished() == 0
    }

    pub fn perfect(&self) -> bool {
        self.win() && self.missed == 0 && self.life == self.stage.life
    }

    pub fn score(&self) -> i64 {
        i64::from(self.perfect()) * 1_000_000_000
            + i64::from(self.win()) * 100_000_000
            + self.life * 1_000_000
            + self.kills * 1000
            - self.missed * 100_000
            - self.executed.len() as i64 * 10
    }

    fn event(&mut self, kind: &'static str, id: i64, value: f64) {
        self.events.push((self.time, kind, id, value));
    }

    fn retire(&mut self, id: usize, death: bool) {
        let member = &self.roster[id];
        let unit = &mut self.units[id];
        if !unit.active {
            return;
        }
        unit.active = false;
        unit.ready = self.time + member.respawn;
        if death {
            self.stats[id].deaths += 1;
        } else {
            self.stats[id].withdrawals += 1;
            self.dp = (self.dp + (member.cost / 2.0).floor()).min(self.stage.max_cost);
        }
        for foe in &mut self.foes {
            if foe.blocked == Some(id) {
                foe.blocked = None;
            }
        }
        self.event(if death { "death" } else { "withdraw" }, member.inst, 1.0);
        self.on_departure(id, death);
    }

    fn deploy(&mut self, order: Order) -> bool {
        let id = order.member;
        if self.units[id].active
            || self.units.iter().any(|u| u.active && u.cell == order.cell)
            || (self.roster[id].token.is_none()
                && self
                    .units
                    .iter()
                    .zip(self.roster)
                    .filter(|(unit, member)| unit.active && member.token.is_none())
                    .count()
                    >= self.stage.limit)
        {
            return false;
        }
        let member = &self.roster[id];
        let skill = &member.skill;
        let deployed = if self.deployment.replay {
            order.time
        } else {
            self.time
        };
        let casts_left = match order
            .usage
            .or(skill.usage)
            .unwrap_or(i64::from(self.deployment.automatic))
        {
            0 => 0,
            2 => {
                if order.usage.is_some() {
                    order.times
                } else {
                    skill.times
                }
            }
            _ => i64::MAX,
        };
        let passive = skill.kind == "PASSIVE";
        self.units[id] = Unit {
            active: true,
            cell: order.cell,
            direction: order.direction,
            deployed,
            first_attack: true,
            last_attack: deployed,
            casts_left,
            hp: member.stats.hp,
            max_hp: member.stats.hp,
            sp: skill.sp_init,
            next_attack: member.stats.period(0.0) * (0.3 + 0.4 * self.random.draw()),
            casting: passive,
            started: deployed,
            until: if passive { f64::INFINITY } else { 0.0 },
            next_hot: deployed + 1.0,
            next_dot: deployed + 1.0,
            ..Unit::default()
        };
        self.dp = (self.dp - self.deployment_cost(order)).max(0.0);
        let stats = &mut self.stats[id];
        if stats.spawns == 0 {
            stats.first = deployed;
        }
        stats.spawns += 1;
        if member.talents.deploy_heal > 0.0 {
            for i in 0..self.units.len() {
                self.heal(id, i, member.talents.deploy_heal);
            }
        }
        self.deploy_talents(id);
        self.on_arrival(id);
        true
    }

    fn orders(&mut self) {
        while let Some(&order) = self.deployment.actions.get(self.action_cursor) {
            if order.time.max(self.next_order) > self.time + 1e-9 {
                break;
            }
            let id = order.member;
            let started = *self.waiting.get_or_insert(self.time);
            let t = order.trigger;
            let delta = self.dp - self.last_cost;
            let ready = self.deployment.replay
                || (self.kills >= t.kills
                    && self.dp + 1e-9 >= t.cost.max(self.deployment_cost(order))
                    && !(t.delta > 0.0 && delta < t.delta || t.delta < 0.0 && delta > t.delta)
                    && self.time - self.stopwatch >= t.elapsed
                    && t.cooling.is_none_or(|count| {
                        self.units
                            .iter()
                            .filter(|unit| !unit.active && unit.ready > self.time)
                            .count()
                            == count
                    })
                    && (order.kind != Action::Deploy || self.units[id].ready <= self.time)
                    && (order.kind != Action::Skill
                        || self.units[id].sp + 1e-9 >= self.roster[id].skill.sp_cost));
            if !ready {
                self.satisfied = None;
                if !t
                    .timeout
                    .is_some_and(|timeout| self.time - started >= timeout)
                {
                    break;
                }
                self.skipped += 1;
            } else {
                if self.time < *self.satisfied.get_or_insert(self.time) + t.delay {
                    break;
                }
                let executed = match order.kind {
                    Action::Deploy => self.deploy(order),
                    Action::Skill => self.cast(id),
                    Action::Retreat => {
                        let active = self.units[id].active;
                        self.retire(id, false);
                        active
                    }
                    Action::Reset => {
                        self.stopwatch = self.time;
                        true
                    }
                    Action::Usage => {
                        self.units[id].casts_left = match order.usage.unwrap_or(0) {
                            0 => 0,
                            2 => order.times,
                            _ => i64::MAX,
                        };
                        true
                    }
                };
                if executed {
                    self.executed.push((self.time, order));
                    self.next_order = self.time + t.post_delay;
                } else {
                    self.skipped += 1;
                }
                self.last_cost = self.dp;
            }
            self.action_cursor += 1;
            self.waiting = None;
            self.satisfied = None;
        }
    }

    fn release(&mut self, index: usize) {
        if let Some(id) = self.foes[index].blocked.take() {
            self.units[id].occupied = (self.units[id].occupied - 1).max(0);
        }
    }

    fn encounter(&mut self, index: usize) {
        let enemy = &mut self.foes[index];
        if !enemy.encountered {
            self.enemy_stats[enemy.kind].encounters += 1;
            enemy.encountered = true;
        }
    }

    fn damage(&mut self, id: usize, index: usize, amount: f64) {
        if self.foes[index].hp <= 0.0 || !amount.is_finite() || amount <= 0.0 {
            return;
        }
        self.encounter(index);
        let enemy = &mut self.foes[index];
        let member = &self.roster[id];
        enemy.hp -= amount;
        enemy.status.sleep_until = 0.0;
        if member.talents.silence > 0.0 && enemy.spec.data["silenceImmune"] != true {
            enemy.status.silence_until = self.time + member.talents.silence;
        }
        self.stats[id].damage += amount;
        let killed = enemy.hp <= 0.0;
        self.event("attack", member.inst, amount);
        if killed {
            self.kills += 1;
            self.dp = (self.dp + 1.0).min(self.stage.max_cost);
            self.stats[id].kills += 1;
            self.enemy_stats[self.foes[index].kind].kills += 1;
            self.kill_talents(id, index);
            self.release(index);
            self.event("kill", self.foes[index].index as i64, member.inst as f64);
        }
    }

    fn heal(&mut self, healer: usize, target: usize, amount: f64) {
        let board = self.units[healer].board(&self.roster[healer], self.time);
        let amount = amount
            * self.roster[healer].healing
            * (1.0 + self.roster[healer].talents.heal_output)
            * (1.0 + self.roster[target].talents.heal_taken + self.units[target].stats.healing);
        let unit = &mut self.units[target];
        if !unit.active
            || amount <= 0.0
            || (target != healer
                && (self.roster[target].class == "reaper"
                    || n(&unit.board(&self.roster[target], self.time)["skill_no_ally_heal"]) > 0.0))
        {
            return;
        }
        let actual = amount.min((unit.max_hp - unit.hp).max(0.0));
        unit.hp += actual;
        self.stats[healer].heal += actual;
        let limit = n(&board["skill_overheal_shield_max_ratio"])
            .max(self.roster[target].talents.shield_cap)
            * unit.max_hp;
        if limit > unit.shield && amount > actual {
            unit.shield = (unit.shield + amount - actual).min(limit);
            unit.shield_until = unit.shield_until.max(self.time + 10.0);
        }
    }

    pub fn run(&mut self, ctx: &Context, timeout: Option<Instant>) -> Result<()> {
        let mut order = Vec::new();
        for tick in 0..=(self.stage.horizon / DT).ceil() as usize {
            ensure!(
                timeout.is_none_or(|deadline| Instant::now() < deadline),
                "战斗模拟达到超时时间"
            );
            if tick % 120 == 0 {
                ctx.checkpoint()?;
            }
            self.time = (tick as f64 * DT).min(self.stage.horizon);
            self.expire_tokens();
            self.orders();
            self.dp = (self.dp + DT / self.stage.cost_interval).min(self.stage.max_cost);
            self.spawn();
            self.move_enemies();
            self.block();
            self.check_traps();
            self.refresh_talents();
            self.auras();
            self.enemy_attacks();
            let aura = self
                .units
                .iter()
                .enumerate()
                .filter(|(_, u)| u.active)
                .map(|(i, _)| self.roster[i].talents.sp_aura)
                .fold(0.0_f64, f64::max);
            order.clear();
            order.extend((0..self.units.len()).filter(|&i| self.units[i].active));
            order.sort_by(|&a, &b| self.units[a].deployed.total_cmp(&self.units[b].deployed));
            for &id in &order {
                self.update_skill(id, aura);
                if !self.units[id].active || self.units[id].stun_until > self.time {
                    continue;
                }
                self.units[id].next_attack -= DT;
                if self.units[id].next_attack <= 0.0 {
                    let period = self.period(id);
                    self.units[id].next_attack += period;
                    self.attack(id, false);
                }
            }
            self.foes.retain(|e| e.hp > 0.0);
            if self.life <= 0 || self.unfinished() == 0 {
                break;
            }
        }
        Ok(())
    }
}
