use super::{array, n, s, scale, Battle, Foe, Status, TimedSkill, DT};
use serde_json::Value;

pub(super) struct Bonus {
    atk: f64,
    atk_flat: f64,
    damage: f64,
    pub def: f64,
    pub def_flat: f64,
    pub speed: f64,
    movement: f64,
    pub resistance: f64,
}

impl Default for Bonus {
    fn default() -> Self {
        Self {
            atk: 1.0,
            atk_flat: 0.0,
            damage: 1.0,
            def: 1.0,
            def_flat: 0.0,
            speed: 0.0,
            movement: 1.0,
            resistance: 0.0,
        }
    }
}

impl Bonus {
    fn apply(&mut self, skill: &Value) {
        let atk = n(&skill["atk"]);
        let def = n(&skill["def"]);
        if atk.abs() <= 5.0 {
            self.atk *= (1.0 + atk).max(0.0);
        } else {
            self.atk_flat += atk;
        }
        if def.abs() <= 5.0 {
            self.def *= (1.0 + def).max(0.0);
        } else {
            self.def_flat += def;
        }
        self.damage *= scale(&skill["atkScale"]).clamp(0.0, 10.0);
        self.speed += n(&skill["attackSpeed"]);
        self.movement *= scale(&skill["moveSpeed"]).clamp(0.05, 10.0);
        self.resistance = (self.resistance + n(&skill["damageResistance"])).clamp(0.0, 0.99);
    }
}

fn timed(raw: &'static Value, spawn: f64) -> Vec<TimedSkill> {
    array(raw)
        .iter()
        .map(|skill| TimedSkill {
            data: skill,
            ready: spawn + n(&skill["init"]).max(0.0),
            until: 0.0,
        })
        .collect()
}

impl Foe<'_> {
    fn update(&mut self, now: f64) {
        self.bonus = Bonus::default();
        self.hp = (self.hp + self.spec.regen * DT).min(self.spec.stats.hp);
        if self.status.silence_until > now {
            return;
        }
        for skill in &mut self.skills {
            if now >= skill.ready {
                let cooldown = n(&skill.data["cooldown"]);
                skill.ready = if cooldown > 0.0 {
                    now + cooldown
                } else {
                    f64::INFINITY
                };
                skill.until = now + skill.data["duration"].as_f64().unwrap_or(f64::INFINITY);
                self.status.free_until = self
                    .status
                    .free_until
                    .max(now + n(&skill.data["blockFreeSeconds"]));
            }
            if skill.until > now {
                self.bonus.apply(skill.data);
            }
        }
    }

    fn advance(&mut self, now: f64) -> bool {
        if self.blocked.is_some()
            || self.path.length <= 0.0
            || self.status.stun_until > now
            || self.status.sleep_until > now
            || self.status.root_until > now
        {
            return false;
        }
        let slow = (1.0 - self.status.slow.value(now)).clamp(0.1, 1.0);
        self.distance += self.spec.move_speed.max(0.1) * self.bonus.movement * 0.5 * slow * DT;
        self.refresh();
        self.distance >= self.path.length
    }
}

impl Battle<'_> {
    pub(super) fn spawn(&mut self) {
        while let Some(spawn) = self.stage.spawns.get(self.spawn_cursor) {
            if spawn.time > self.time + 1e-9 {
                break;
            }
            let spec = &self.stage.enemies[spawn.kind];
            let path = &self.stage.routes[spawn.route];
            let cell = path.points[0];
            self.foes.push(Foe {
                spec,
                path,
                index: self.spawn_cursor,
                kind: spawn.kind,
                hp: spec.stats.hp,
                encountered: false,
                next_attack: spec.stats.interval.max(0.5) * (0.5 + 0.5 * self.random.draw()),
                distance: 0.0,
                position: (cell.0 as f64, cell.1 as f64),
                cell,
                blocked: None,
                skills: timed(&spec.data["skills"], spawn.time),
                controls: timed(&spec.data["controlSkills"], spawn.time),
                status: Status::default(),
                bonus: Bonus::default(),
            });
            self.event("spawn", self.spawn_cursor as i64, 1.0);
            self.spawn_cursor += 1;
        }
    }

    pub(super) fn move_enemies(&mut self) {
        for index in 0..self.foes.len() {
            let enemy = &mut self.foes[index];
            enemy.update(self.time);
            if enemy.status.free_until > self.time {
                self.release(index);
            }
            let debuff = &self.foes[index].status;
            let dot = debuff.dot.value(self.time);
            if dot > 0.0 {
                self.damage(debuff.dot_by, index, dot * DT);
            }
            let enemy = &mut self.foes[index];
            if enemy.hp > 0.0 && enemy.advance(self.time) {
                self.missed += 1;
                self.life = (self.life - enemy.spec.life_loss).max(0);
                enemy.hp = 0.0;
                let serial = enemy.index;
                self.event("leak", serial as i64, 1.0);
            }
        }
    }

    pub(super) fn block(&mut self) {
        for index in 0..self.foes.len() {
            if let Some(id) = self.foes[index].blocked {
                let unit = &self.units[id];
                if unit.occupied > unit.block(&self.roster[id], self.time)
                    || self.foes[index].hp <= 0.0
                {
                    self.release(index);
                }
            }
        }
        let mut order: Vec<_> = (0..self.units.len())
            .filter(|&id| self.units[id].block(&self.roster[id], self.time) > 0)
            .collect();
        order.sort_by(|&a, &b| {
            (self.roster[a].role != "TANK")
                .cmp(&(self.roster[b].role != "TANK"))
                .then_with(|| self.units[a].deployed.total_cmp(&self.units[b].deployed))
        });
        for index in 0..self.foes.len() {
            let foe = &mut self.foes[index];
            if foe.hp <= 0.0
                || foe.spec.flying
                || foe.blocked.is_some()
                || foe.status.free_until > self.time
            {
                continue;
            }
            for &id in &order {
                let unit = &mut self.units[id];
                if unit.occupied >= unit.block(&self.roster[id], self.time) {
                    continue;
                }
                let dr = unit.cell.0 as f64 - foe.position.0;
                let dc = unit.cell.1 as f64 - foe.position.1;
                if dr * dr + dc * dc >= 0.499_990_37 {
                    continue;
                }
                foe.blocked = Some(id);
                foe.next_attack = foe.period(self.time);
                unit.occupied += 1;
                let serial = foe.index;
                self.encounter(index);
                self.event("block", self.roster[id].inst, serial as f64);
                break;
            }
        }
    }

    fn control(&mut self, index: usize) {
        let foe = &mut self.foes[index];
        if foe.hp <= 0.0 || foe.status.silence_until > self.time {
            return;
        }
        for skill in &mut foe.controls {
            if skill.ready > self.time {
                continue;
            }
            let period = n(&skill.data["period"]);
            skill.ready = if period > 0.0 {
                self.time + period
            } else {
                f64::INFINITY
            };
            let radius = n(&skill.data["radius"]);
            let stun = n(&skill.data["stunSeconds"]);
            for (id, unit) in self.units.iter_mut().enumerate() {
                let hit = if radius > 0.0 {
                    unit.cell.distance(foe.cell) as f64 <= radius
                } else {
                    foe.blocked == Some(id)
                };
                if unit.active && hit {
                    unit.stun_until = unit.stun_until.max(self.time + stun);
                }
            }
        }
    }

    fn target(&self, index: usize) -> Option<usize> {
        let foe = &self.foes[index];
        if let Some(id) = foe
            .blocked
            .filter(|&id| self.units[id].active && self.units[id].stun_until <= self.time)
        {
            return Some(id);
        }
        if foe.spec.range <= 0 {
            return None;
        }
        let mut target = None;
        let mut best = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for (id, unit) in self.units.iter().enumerate() {
            if !unit.active
                || unit.conceal
                || unit.stats.conceal
                || self.roster[id]
                    .token
                    .is_some_and(|t| t.untargetable || t.trap)
                || unit.cell.distance(foe.cell) > foe.spec.range
            {
                continue;
            }
            let board = unit.board(&self.roster[id], self.time);
            let priority = (n(&board["taunt_level"]), unit.deployed);
            if n(&board["skill_conceal"]) <= 0.0 && priority > best {
                target = Some(id);
                best = priority;
            }
        }
        target
    }

    fn enemy_hit(&mut self, index: usize, id: usize) {
        let outside = self.outside_host_range(id);
        let foe = &self.foes[index];
        let bonus = &foe.bonus;
        let member = &self.roster[id];
        let unit = &mut self.units[id];
        let board = unit.board(member, self.time);
        let dodge = 1.0 - (1.0 - member.talents.dodge) * (1.0 - unit.aura_dodge);
        if dodge > 0.0 && self.random.draw() < dodge {
            return;
        }
        let atk = (foe.spec.stats.atk * bonus.atk + bonus.atk_flat).max(0.0)
            * bonus.damage
            * (1.0 - foe.status.weak.value(self.time)).max(0.0);
        let ramp = if unit.casting && unit.until > unit.started {
            n(&board["skill_def_ramp"])
                * ((self.time - unit.started) / (unit.until - unit.started)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let step = n(&board["skill_steal_def_per_hit"]);
        let stolen = (step * unit.hits as f64).min(n(&board["skill_steal_def_max"]).max(step));
        let def = (member.stats.def
            * (1.0 + n(&board["def"]))
            * (1.0 + n(&board["attack@def"]))
            * (1.0 + ramp)
            + stolen)
            * (1.0 + unit.aura_def);
        let def = if outside {
            0.0
        } else {
            def * (1.0 + unit.stats.def)
        };
        let raw = (atk - def).max(0.05 * atk)
            * (1.0 - member.reduction)
            * (1.0 - unit.stats.reduction).max(0.0)
            * (1.0 - n(&board["skill_damage_reduction"]).clamp(0.0, 0.9));
        let absorbed = if unit.shield_until > self.time {
            unit.shield.min(raw)
        } else {
            0.0
        };
        unit.shield -= absorbed;
        let damage = raw - absorbed;
        unit.hp -= damage;
        unit.damaged |= damage > 0.0;
        if member.skill.sp_type == "INCREASE_WHEN_TAKEN_DAMAGE" {
            unit.gain(member, member.skill.sp_inc);
        }
        unit.taken += 1;
        let dead = unit.hp <= 0.0;
        let counter = if unit.counter_ready <= self.time {
            n(&board["skill_counter_scale"])
        } else {
            0.0
        };
        let serial = foe.index;
        self.encounter(index);
        self.event("attack", -(serial as i64), damage);
        if !dead {
            self.defend_talents(id, damage);
        }
        if counter > 0.0 && !dead {
            let stat = if n(&board["skill_counter_base_def"]) > 0.0 {
                def
            } else {
                member.stats.atk
            };
            let kind = n(&board["skill_counter_type"]) as i64;
            self.units[id].counter_ready = self.time + n(&board["skill_counter_cooldown"]);
            if n(&board["skill_counter_scope"]) == 2.0 {
                self.area(id, stat * counter, kind, 2, false);
            } else {
                self.strike(id, index, stat * counter, kind, &Value::Null);
            }
        }
        if dead {
            self.retire(id, true);
        }
    }

    pub(super) fn enemy_attacks(&mut self) {
        for index in 0..self.foes.len() {
            self.control(index);
        }
        for index in 0..self.foes.len() {
            let foe = &self.foes[index];
            if foe.hp <= 0.0
                || foe.status.stun_until > self.time
                || foe.status.sleep_until > self.time
                || foe.spec.stats.atk <= 0.0
                || foe.spec.stats.interval <= 0.0
                || s(&foe.spec.data["applyWay"]) == "NONE"
            {
                continue;
            }
            let Some(mut target) = self.target(index) else {
                continue;
            };
            self.foes[index].next_attack -= DT;
            for _ in 0..16 {
                let foe = &mut self.foes[index];
                if foe.hp <= 0.0 || foe.next_attack > 0.0 {
                    break;
                }
                foe.next_attack += foe.period(self.time);
                self.enemy_hit(index, target);
                let Some(next) = self.target(index) else {
                    break;
                };
                target = next;
            }
        }
    }
}
