use super::super::roster::Effect::*;
use super::{n, Battle, Order, DT};
use serde_json::Value;

#[derive(Default)]
pub(super) struct Passive {
    pub atk: f64,
    pub def: f64,
    pub speed: f64,
    pub sp: f64,
    pub regen: f64,
    pub healing: f64,
    pub reduction: f64,
    pub conceal: bool,
}

impl Battle<'_> {
    pub(super) fn refresh_talents(&mut self) {
        for unit in &mut self.units {
            unit.stats = Passive::default();
        }
        for id in 0..self.units.len() {
            if !self.units[id].active {
                continue;
            }
            let member = &self.roster[id];
            let elapsed = self.time - self.units[id].deployed;
            let cell = self.units[id].cell;
            let adjacent = self.units.iter().enumerate().any(|(other, u)| {
                other != id
                    && u.active
                    && (u.cell.0 - cell.0).abs() + (u.cell.1 - cell.1).abs() == 1
            });
            for &effect in &member.talents.effects {
                let unit = &mut self.units[id];
                let ratio = unit.hp / unit.max_hp;
                let stats = &mut unit.stats;
                match effect {
                    FirstAttack(bonus) if self.stats[id].spawns == 1 => stats.atk += bonus,
                    Conceal(duration) if elapsed < duration => stats.conceal = true,
                    DeployRegen(duration, bonus) if elapsed < duration => stats.sp += bonus,
                    SpUntilCast(casts, bonus) if unit.casts < casts => stats.sp += bonus,
                    KillAs(speed, count) => stats.speed += speed * unit.killed.min(count) as f64,
                    KillAtk(atk, count) => stats.atk += atk * unit.killed.min(count) as f64,
                    IdleShield(seconds, shield)
                        if self.time - unit.last_attack >= seconds && unit.shield <= 0.0 =>
                    {
                        unit.shield = unit.max_hp * shield;
                        unit.shield_until = f64::INFINITY;
                        unit.shield_decay = 0.0;
                    }
                    Regen(casting, percent) if unit.casting == casting => {
                        stats.regen += unit.max_hp * percent
                    }
                    SelfBlock(speed, atk) => {
                        if unit.occupied > 0 {
                            stats.atk += atk;
                        } else {
                            stats.speed += speed;
                        }
                    }
                    MultiBlock(percent) if unit.occupied >= 2 => {
                        stats.atk += percent;
                        stats.def += percent;
                    }
                    HpAtk(limit, bonus) if ratio > limit => stats.atk += bonus,
                    MissingHp {
                        max,
                        ratio: limit,
                        speed,
                    } if limit > 0.0 => {
                        let bonus = max * ((1.0 - ratio) / limit).clamp(0.0, 1.0);
                        if speed {
                            stats.speed += bonus;
                        } else {
                            stats.atk += bonus;
                        }
                    }
                    TimedSpeed(seconds, bonus, stacks) if seconds > 0.0 => {
                        stats.speed += (elapsed / seconds).floor().min(stacks) * bonus
                    }
                    Solo(percent) if !adjacent => {
                        stats.atk += percent;
                        stats.def += percent;
                    }
                    IntactSpeed(bonus) if !unit.damaged => stats.speed += bonus,
                    TimedBomb {
                        delay,
                        scale,
                        duration,
                        fragile,
                    } if elapsed >= delay => {
                        for index in 0..self.foes.len() {
                            if self.foes[index].cell.distance(cell) > 1 {
                                continue;
                            }
                            self.strike(id, index, member.stats.atk * scale, 0, &Value::Null);
                            self.foes[index]
                                .status
                                .fragile
                                .apply(self.time, fragile, duration);
                        }
                        self.retire(id, false);
                        break;
                    }
                    Aura { .. }
                    | AreaMelee(_)
                    | AreaSpeed(_)
                    | AreaGuard(..)
                    | HealAura(_)
                    | Shelter(..) => {
                        let direction = unit.direction;
                        let casting = unit.casting;
                        let mut attack = 0.0;
                        for (index, ally) in self.units.iter_mut().enumerate() {
                            if !ally.active {
                                continue;
                            }
                            let nearby = cell.distance(ally.cell) <= 1;
                            let stats = &mut ally.stats;
                            match effect {
                                Aura {
                                    role,
                                    atk,
                                    speed,
                                    regen,
                                } if self.roster[index].role == role => {
                                    stats.atk += atk;
                                    stats.speed += speed;
                                    stats.regen += regen;
                                }
                                AreaMelee(percent) if nearby && self.roster[index].melee() => {
                                    stats.atk += percent
                                }
                                AreaSpeed(speed) if nearby => stats.speed += speed,
                                AreaGuard(reduction, increment) if nearby => {
                                    stats.reduction = stats.reduction.max(reduction);
                                    attack += increment;
                                }
                                HealAura(bonus) => stats.healing = stats.healing.max(bonus),
                                Shelter(threshold, reduction)
                                    if ally.hp < ally.max_hp * threshold
                                        && member.covers(cell, direction, ally.cell, casting) =>
                                {
                                    stats.reduction = stats.reduction.max(reduction)
                                }
                                _ => {}
                            }
                        }
                        self.units[id].stats.atk += attack;
                    }
                    LowHpFragile(..) | AreaRes(_) | EnemySlow(..) => {
                        for enemy in &mut self.foes {
                            if enemy.hp <= 0.0 {
                                continue;
                            }
                            if let EnemySlow(speed, movement) = effect {
                                enemy.status.slow.apply(self.time, movement, DT * 2.0);
                                enemy.status.speed_down.apply(self.time, speed, DT);
                            } else if member.covers(cell, unit.direction, enemy.cell, unit.casting)
                            {
                                match effect {
                                    LowHpFragile(threshold, fragile)
                                        if enemy.hp < enemy.spec.stats.hp * threshold =>
                                    {
                                        enemy.status.fragile.apply(self.time, fragile, DT)
                                    }
                                    AreaRes(ratio) => enemy.status.res_down.apply(
                                        self.time,
                                        enemy.spec.stats.res * ratio,
                                        DT,
                                    ),
                                    _ => {}
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn deployment_cost(&self, order: Order) -> f64 {
        let first = self.stats[order.member].spawns == 0;
        let discount = if first {
            self.roster[order.member].talents.discount
        } else {
            0.0
        };
        (order.cost - discount).max(0.0)
    }

    pub(super) fn deploy_talents(&mut self, id: usize) {
        let member = &self.roster[id];
        let cell = self.units[id].cell;
        for &effect in &member.talents.effects {
            match effect {
                DeployShield { initial, .. } => {
                    self.units[id].shield = self.units[id].max_hp * initial;
                    self.units[id].shield_until = f64::INFINITY;
                }
                DeployHeal(ratio) => {
                    for ally in 0..self.units.len() {
                        self.heal(id, ally, member.stats.atk * ratio);
                    }
                }
                DeployBurst(scale, duration) => {
                    for index in 0..self.foes.len() {
                        let target = self.foes[index].cell;
                        if (cell.0 - target.0).abs() + (cell.1 - target.1).abs() <= 1 {
                            self.strike(id, index, member.stats.atk * scale, 2, &Value::Null);
                            self.stun(index, duration);
                        }
                    }
                }
                DeployStun(duration) => {
                    let nearest = (0..self.foes.len())
                        .filter(|&index| self.in_scope(id, index, 1, false))
                        .min_by_key(|&index| self.foes[index].cell.distance(cell));
                    if let Some(target) = nearest {
                        let center = self.foes[target].cell;
                        for index in 0..self.foes.len() {
                            if self.foes[index].cell.distance(center) <= 1 {
                                self.stun(index, duration);
                            }
                        }
                    }
                }
                DeployRandomSp(min, max) => {
                    let extra = min + ((max - min + 1.0).max(0.0) * self.random.draw()).floor();
                    self.units[id].gain(member, extra);
                }
                _ => {}
            }
        }
    }

    pub(super) fn cast_talents(&mut self, id: usize) {
        let member = &self.roster[id];
        for &effect in &member.talents.effects {
            if let CastBurst(ratio, all) = effect {
                let power = ratio * member.stats.atk;
                if all {
                    self.area(id, power, 1, 1, true);
                } else if let Some(index) = (0..self.foes.len())
                    .filter(|&i| self.in_scope(id, i, 1, false))
                    .min_by_key(|&i| self.foes[i].cell.distance(self.units[id].cell))
                {
                    self.strike(id, index, power, 0, &Value::Null);
                }
            }
        }
    }

    pub(super) fn defend_talents(&mut self, id: usize, damage: f64) {
        let member = &self.roster[id];
        for &effect in &member.talents.effects {
            match effect {
                HitSp { chance, sp, share } if chance >= 1.0 || self.random.draw() < chance => {
                    self.units[id].gain(member, sp);
                    if !share {
                        continue;
                    }
                    let nearby: Vec<_> = self
                        .units
                        .iter()
                        .enumerate()
                        .filter(|(i, u)| {
                            *i != id && u.active && u.cell.distance(self.units[id].cell) <= 1
                        })
                        .map(|(index, _)| index)
                        .collect();
                    if !nearby.is_empty() {
                        let ally = nearby[(self.random.draw() * nearby.len() as f64) as usize];
                        self.units[ally].gain(&self.roster[ally], sp);
                    }
                }
                HealOnHit(base, low) if damage > 0.0 => {
                    let unit = &self.units[id];
                    self.heal(
                        id,
                        id,
                        if unit.hp * 2.0 < unit.max_hp {
                            low
                        } else {
                            base
                        },
                    );
                }
                _ => {}
            }
        }
    }

    pub(super) fn kill_talents(&mut self, id: usize, index: usize) {
        let member = &self.roster[id];
        let unit = &mut self.units[id];
        unit.killed += 1;
        if member.talents.kill_sp > 0.0 {
            unit.gain(member, member.talents.kill_sp);
        }
        for &effect in &member.talents.effects {
            match effect {
                DeployShield { per_kill, cap, .. } if per_kill > 0.0 => {
                    unit.shield = (unit.shield + unit.max_hp * per_kill).min(unit.max_hp * cap);
                    unit.shield_until = f64::INFINITY;
                }
                KillHp(hp, count) if unit.killed <= count => {
                    unit.bonus_hp += hp;
                    unit.max_hp += hp;
                    unit.hp += hp;
                }
                _ => {}
            }
        }
        if let Some(owner) = member.token.and_then(|token| token.owner) {
            if self.roster[owner]
                .talents
                .effects
                .iter()
                .any(|effect| matches!(effect, KillAtk(..)))
            {
                self.units[owner].killed += 1;
            }
        }
        let center = self.foes[index].cell;
        let blocker = self.foes[index].blocked;
        for target in 0..self.units.len() {
            if !self.units[target].active {
                continue;
            }
            let nearby = self.units[target].cell.distance(center) <= 1;
            for &effect in &self.roster[target].talents.effects {
                match effect {
                    KillHeal(ratio) if nearby => {
                        self.heal(target, target, self.units[target].max_hp * ratio)
                    }
                    KillBlockedHeal(ratio) if blocker == Some(target) => {
                        self.heal(target, target, self.units[target].max_hp * ratio)
                    }
                    _ => {}
                }
            }
        }
    }

    pub(super) fn outgoing(
        &mut self,
        id: usize,
        index: usize,
        mut raw: f64,
        kind: i64,
    ) -> (f64, f64, f64) {
        let foe = &self.foes[index];
        let mut multiplier = 1.0;
        let mut pierce = 0.0;
        for &effect in &self.roster[id].talents.effects {
            match effect {
                HeavyPierce(weight, ratio)
                    if kind == 0 && n(&foe.spec.data["massLevel"]) >= weight =>
                {
                    pierce += ratio
                }
                ChancePierce(chance, ratio, flying)
                    if kind == 0
                        && ((flying && foe.spec.flying) || self.random.draw() < chance) =>
                {
                    pierce += ratio
                }
                VersusHp {
                    threshold,
                    bonus,
                    high,
                } => {
                    let ratio = foe.hp / foe.spec.stats.hp;
                    if (high && ratio > threshold) || (!high && ratio < threshold) {
                        multiplier *= 1.0 + bonus;
                    }
                }
                VersusBlocked(true, bonus) if foe.blocked.is_some() => multiplier *= 1.0 + bonus,
                VersusBlocked(false, bonus) if foe.blocked.is_none() => raw *= 1.0 + bonus,
                VersusOtherBlock(bonus) if foe.blocked != Some(id) => multiplier *= 1.0 + bonus,
                _ => {}
            }
        }
        (raw, multiplier, pierce)
    }

    pub(super) fn attack_talents(&mut self, id: usize, index: usize) -> f64 {
        let member = &self.roster[id];
        let unit = &mut self.units[id];
        let mut scale = 1.0;
        for &effect in &member.talents.effects {
            match effect {
                VersusFull(mult, sp) if self.foes[index].hp >= self.foes[index].spec.stats.hp => {
                    scale *= mult;
                    unit.gain(member, sp);
                }
                IdleAttack(seconds, mult) if self.time - unit.last_attack >= seconds => {
                    scale *= mult
                }
                PrimaryBlast { main, .. } => scale *= main,
                _ => {}
            }
        }
        scale
    }

    pub(super) fn hit_talents(&mut self, id: usize, index: usize, power: f64, primary: bool) {
        let member = &self.roster[id];
        let cell = self.foes[index].cell;
        for &effect in &member.talents.effects {
            match effect {
                DealSp(chance, sp) if self.random.draw() < chance => {
                    self.units[id].gain(member, sp)
                }
                PrimaryBlast {
                    chance,
                    blast,
                    stun,
                    ..
                } if primary => {
                    let board = self.units[id].board(member, self.time);
                    if self.random.draw() >= board["attack@prob"].as_f64().unwrap_or(chance) {
                        continue;
                    }
                    for target in 0..self.foes.len() {
                        if self.foes[target].cell.distance(cell) <= 1 {
                            self.strike(id, target, power * blast, 0, &Value::Null);
                            self.stun(target, stun);
                        }
                    }
                }
                _ if self.foes[index].hp <= 0.0 => continue,
                Hold(chance, seconds) if chance >= 1.0 || self.random.draw() < chance => {
                    if self.foes[index].spec.data["bindImmune"] != true {
                        let status = &mut self.foes[index].status;
                        status.root_until = status.root_until.max(self.time + seconds);
                    }
                }
                ResDown {
                    chance,
                    ratio,
                    seconds,
                } if chance >= 1.0 || self.random.draw() < chance => {
                    let foe = &mut self.foes[index];
                    foe.status
                        .res_down
                        .apply(self.time, ratio * foe.spec.stats.res, seconds);
                }
                Poison {
                    seconds,
                    flat,
                    ratio,
                    stacks,
                } => {
                    let foe = &mut self.foes[index];
                    if ratio > 0.0 && foe.blocked.is_some() {
                        continue;
                    }
                    let resist =
                        (foe.spec.stats.res - foe.status.res_down.value(self.time)).max(0.0);
                    let dose = (flat + power * ratio) * (1.0 - resist / 100.0).max(0.05);
                    let accumulated = (foe.status.dot.value(self.time) + dose).min(stacks * dose);
                    foe.status.dot.apply(self.time, accumulated, seconds);
                    foe.status.dot_by = id;
                }
                ExtraArts(mult) => self.strike(id, index, power * mult, 1, &Value::Null),
                IsolatedArts(mult)
                    if !self
                        .foes
                        .iter()
                        .enumerate()
                        .any(|(i, f)| i != index && f.hp > 0.0 && f.cell.distance(cell) <= 1) =>
                {
                    self.strike(id, index, power * mult, 1, &Value::Null)
                }
                DefArts(mult) => self.strike(
                    id,
                    index,
                    self.foes[index].def(self.time) * mult,
                    1,
                    &Value::Null,
                ),
                _ => {}
            }
        }
    }
}
