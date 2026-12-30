use super::super::roster::TokenTrigger;
use super::{n, Action, Battle, Cell, Order, DT};
use serde_json::Value;

impl Battle<'_> {
    fn token_cell(
        &self,
        owner: usize,
        child: usize,
        target: Option<Cell>,
        adjacent: bool,
    ) -> Option<Cell> {
        let host = &self.units[owner];
        let position = self.roster[child].position;
        let allowed = |cell| {
            self.stage.allows(cell, position)
                && !self.units.iter().any(|u| u.active && u.cell == cell)
        };
        if let Some(cell) = target {
            return allowed(cell).then_some(cell);
        }
        let mut best = None;
        for row in 0..self.stage.rows {
            for col in 0..self.stage.cols {
                let cell = Cell(row, col);
                let distance = (row - host.cell.0).abs() + (col - host.cell.1).abs();
                let in_range = if adjacent {
                    distance == 1
                } else {
                    self.roster[owner].covers(host.cell, host.direction, cell, host.casting)
                };
                if !in_range || !allowed(cell) {
                    continue;
                }
                let nearest = self
                    .foes
                    .iter()
                    .filter(|f| f.hp > 0.0 && !f.spec.flying)
                    .map(|f| f.cell.distance(cell))
                    .min()
                    .unwrap_or(i32::MAX);
                let key = (nearest, distance, cell);
                if best.is_none_or(|current| key < current) {
                    best = Some(key);
                }
            }
        }
        best.map(|(_, _, cell)| cell)
    }

    fn summon(&mut self, owner: usize, trigger: TokenTrigger, target: Option<Cell>) {
        let Some(plan) = self.roster[owner].summon.as_ref() else {
            return;
        };
        let host = &self.units[owner];
        let count = match trigger {
            TokenTrigger::Deploy if plan.deploy => 1,
            TokenTrigger::Skill if plan.skill == Some(trigger) => plan.count,
            TokenTrigger::Hit
                if (host.first_attack && plan.first_hit)
                    || (host.casting && plan.skill == Some(trigger)) =>
            {
                1
            }
            _ => return,
        };
        let direction = host.direction;
        if let Some(cell) = target {
            if let Some(&id) = plan
                .units
                .iter()
                .find(|&&id| self.units[id].active && self.units[id].cell == cell)
            {
                self.units[id].expires = self.roster[id]
                    .token
                    .filter(|t| t.lifetime > 0.0)
                    .map(|t| self.time + t.lifetime);
                return;
            }
        }
        for _ in 0..count {
            let Some(&id) = plan.units.iter().find(|&&id| !self.units[id].active) else {
                break;
            };
            let Some(cell) = self.token_cell(owner, id, target, plan.adjacent) else {
                break;
            };
            if !self.deploy(Order {
                kind: Action::Deploy,
                time: self.time,
                member: id,
                cell,
                direction,
                cost: 0.0,
                usage: Some(0),
                times: 0,
                trigger: Default::default(),
            }) {
                break;
            }
        }
    }

    pub(super) fn hit_summons(&mut self, id: usize, center: Cell) {
        self.summon(id, TokenTrigger::Hit, Some(center));
        self.units[id].first_attack = false;
    }

    pub(super) fn has_bound_token(&self, host: usize) -> bool {
        self.roster.iter().enumerate().any(|(id, member)| {
            self.units[id].active
                && member
                    .token
                    .is_some_and(|t| t.linked && t.owner == Some(host))
        })
    }

    pub(super) fn outside_host_range(&self, id: usize) -> bool {
        let Some(owner) = self.roster[id]
            .token
            .filter(|t| t.linked)
            .and_then(|t| t.owner)
        else {
            return false;
        };
        let unit = &self.units[owner];
        !unit.active
            || !self.roster[owner].covers(
                unit.cell,
                unit.direction,
                self.units[id].cell,
                unit.casting,
            )
    }

    pub(super) fn skill_summons(&mut self, id: usize) {
        self.summon(id, TokenTrigger::Skill, None);
        if !self.roster[id].skill.description.contains("绑定") {
            return;
        }
        let until = self.units[id].until;
        for (index, child) in self.roster.iter().enumerate() {
            if child.skill.kind == "BOUND"
                && child.token.is_some_and(|token| token.owner == Some(id))
                && self.units[index].active
            {
                let unit = &mut self.units[index];
                unit.casting = true;
                unit.started = self.time;
                unit.until = until;
                unit.kills_on_cast = self.stats[index].kills;
                unit.next_hot = self.time + 1.0;
                unit.next_dot = self.time + 1.0;
            }
        }
    }

    pub(super) fn on_arrival(&mut self, id: usize) {
        let member = &self.roster[id];
        let Some(token) = member.token else {
            self.summon(id, TokenTrigger::Deploy, None);
            return;
        };
        if token.lifetime > 0.0 {
            self.units[id].expires = Some(self.time + token.lifetime);
        }
        let owner = token.owner.unwrap_or(id);
        self.event("summon", member.inst, self.roster[owner].inst as f64);
        if !token.appear {
            return;
        }
        let skill = &member.skill;
        let power = self.roster[owner].stats.atk * n(&skill.raw["atk_scale"]);
        let kind = if skill.description.contains("真实伤害") {
            2
        } else if skill.description.contains("法术伤害") {
            1
        } else {
            0
        };
        let cell = self.units[id].cell;
        for index in 0..self.foes.len() {
            let foe = &self.foes[index];
            if foe.hp <= 0.0 || cell.distance(foe.cell) > 1 {
                continue;
            }
            if skill.description.contains("周围四格")
                && (cell.0 - foe.cell.0).abs() + (cell.1 - foe.cell.1).abs() > 1
            {
                continue;
            }
            if power > 0.0 {
                self.strike(id, index, power, kind, &Value::Null);
            }
            self.stun(index, n(&skill.raw["stun"]));
        }
    }

    pub(super) fn stun(&mut self, index: usize, seconds: f64) {
        let foe = &mut self.foes[index];
        if seconds > 0.0 && foe.spec.data["stunImmune"] != true {
            foe.status.stun_until = foe.status.stun_until.max(self.time + seconds);
        }
    }

    fn vanish(&mut self, id: usize) {
        if !self.units[id].active {
            return;
        }
        self.units[id].active = false;
        self.units[id].expires = None;
        for foe in &mut self.foes {
            if foe.blocked == Some(id) {
                foe.blocked = None;
            }
        }
        self.event("dismiss", self.roster[id].inst, 1.0);
    }

    pub(super) fn dismiss_summons(&mut self, owner: usize, skill_end: bool) {
        if let Some(plan) = &self.roster[owner].summon {
            if !skill_end || !plan.keep {
                for &id in &plan.units {
                    self.vanish(id);
                }
            }
        }
        if !skill_end {
            for (id, member) in self.roster.iter().enumerate() {
                if member
                    .token
                    .is_some_and(|t| t.linked && t.owner == Some(owner))
                {
                    self.vanish(id);
                }
            }
        }
    }

    pub(super) fn expire_tokens(&mut self) {
        for id in 0..self.units.len() {
            if self.units[id].expires.is_some_and(|end| end <= self.time) {
                self.vanish(id);
            }
        }
    }

    pub(super) fn on_departure(&mut self, id: usize, dead: bool) {
        self.dismiss_summons(id, false);
        let Some(token) = self.roster[id].token else {
            return;
        };
        if !dead || token.death_damage <= 0.0 {
            return;
        }
        let cell = self.units[id].cell;
        for index in 0..self.foes.len() {
            let foe = &self.foes[index];
            if foe.hp > 0.0 && cell.distance(foe.cell) <= 1 {
                self.strike(id, index, token.death_damage, 2, &Value::Null);
                self.stun(index, token.death_stun);
            }
        }
    }

    pub(super) fn check_traps(&mut self) {
        for index in 0..self.foes.len() {
            if let Some(token) = self.foes[index]
                .blocked
                .and_then(|id| self.roster[id].token)
            {
                self.foes[index]
                    .status
                    .def_down
                    .apply(self.time, token.blocked_def_down, DT);
            }
        }
        for (id, member) in self.roster.iter().enumerate() {
            let Some(token) = member.token.filter(|t| t.trap) else {
                continue;
            };
            let unit = &self.units[id];
            if !unit.active {
                continue;
            }
            let cell = unit.cell;
            if !self
                .foes
                .iter()
                .any(|foe| foe.hp > 0.0 && !foe.spec.flying && foe.cell == cell)
            {
                continue;
            }
            let skill = &member.skill;
            let radius = skill.raw["projectile_range"].as_f64().unwrap_or(
                if skill.description.contains("周围") {
                    1.0
                } else {
                    0.0
                },
            );
            let power = self.roster[token.owner.unwrap_or(id)].stats.atk;
            let scale = n(&skill.raw["atk_scale"]);
            let kind = if skill.description.contains("法术伤害") {
                1
            } else {
                0
            };
            for index in 0..self.foes.len() {
                let foe = &self.foes[index];
                if foe.hp <= 0.0 || cell.distance(foe.cell) as f64 > radius {
                    continue;
                }
                if scale > 0.0 {
                    self.strike(id, index, power * scale, kind, &Value::Null);
                }
                self.inflict(id, index, power, skill.board);
                if skill.description.contains("脆弱") {
                    let duration = n(&skill.raw["sluggish"]).max(n(&skill.raw["duration"]));
                    self.foes[index].status.fragile.apply(
                        self.time,
                        n(&skill.raw["fake_damage_scale"]),
                        duration,
                    );
                }
            }
            self.vanish(id);
        }
    }
}
