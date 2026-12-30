use super::{hit::offensive, int, n, Battle, DT};
use serde_json::Value;

impl Battle<'_> {
    pub(super) fn heal_nearby(&mut self, id: usize, amount: f64, limit: usize) -> bool {
        let source = &self.units[id];
        let member = &self.roster[id];
        let mut targets: Vec<_> = self
            .units
            .iter()
            .enumerate()
            .filter_map(|(target, unit)| {
                if !unit.active || unit.hp >= unit.max_hp {
                    return None;
                }
                if target != id
                    && (!member.covers(source.cell, source.direction, unit.cell, source.casting)
                        || self.roster[target].class == "reaper"
                        || n(&unit.board(&self.roster[target], self.time)["skill_no_ally_heal"])
                            > 0.0)
                {
                    return None;
                }
                Some((target, unit.hp / unit.max_hp))
            })
            .collect();
        targets.sort_by(|a, b| a.1.total_cmp(&b.1));
        let chance = member.talents.extra_heal_chance;
        let limit = limit + usize::from(chance > 0.0 && self.random.draw() < chance);
        for &(target, _) in targets.iter().take(limit) {
            self.heal(id, target, amount);
            if member.talents.heal_sp > 0.0 {
                self.units[target].gain(&self.roster[target], member.talents.heal_sp);
            }
        }
        !targets.is_empty()
    }

    pub(super) fn in_scope(&self, id: usize, index: usize, scope: i64, ground: bool) -> bool {
        let unit = &self.units[id];
        let target = &self.foes[index];
        if target.hp <= 0.0 || (ground && target.spec.flying) {
            return false;
        }
        match scope {
            2 => unit.cell.distance(target.cell) <= 1,
            3 => target.blocked == Some(id),
            _ => {
                target.blocked == Some(id)
                    || self.roster[id].covers(unit.cell, unit.direction, target.cell, true)
            }
        }
    }

    pub(super) fn area(&mut self, id: usize, power: f64, kind: i64, scope: i64, ground: bool) {
        if power <= 0.0 {
            return;
        }
        for index in 0..self.foes.len() {
            if self.in_scope(id, index, scope, ground) {
                self.strike(id, index, power, kind, &Value::Null);
            }
        }
    }

    pub(super) fn auras(&mut self) {
        for unit in &mut self.units {
            unit.aura_atk = 0.0;
            unit.aura_def = 0.0;
            unit.aura_dodge = 0.0;
            unit.conceal = false;
        }
        for id in 0..self.units.len() {
            let unit = &self.units[id];
            if !unit.active {
                continue;
            }
            let member = &self.roster[id];
            let board = unit.board(member, self.time);
            let atk = n(&board["skill_ally_atk_flat_ratio"]) * member.stats.atk;
            let def = n(&board["skill_ally_def_ratio"]);
            let dodge = n(&board["skill_ally_dodge_physical"]);
            let conceal = n(&board["skill_ally_conceal"]) > 0.0;
            let global = member.talents.heal_aura * member.stats.atk;
            let nearby = if member.class == "bard" {
                unit.power(member, board, self.time) * 0.1
            } else {
                0.0
            };
            if atk > 0.0 || def > 0.0 || dodge > 0.0 || conceal || nearby > 0.0 || global > 0.0 {
                let (cell, direction, casting) = (unit.cell, unit.direction, unit.casting);
                for target in 0..self.units.len() {
                    let ally = &mut self.units[target];
                    if !ally.active {
                        continue;
                    }
                    let mut heal = global;
                    if member.covers(cell, direction, ally.cell, casting) {
                        ally.aura_atk = ally.aura_atk.max(atk);
                        ally.aura_def = ally.aura_def.max(def);
                        ally.aura_dodge = ally.aura_dodge.max(dodge);
                        ally.conceal |= conceal;
                        heal += nearby;
                    }
                    if heal > 0.0 {
                        self.heal(id, target, heal * DT);
                    }
                }
            }
            let fragile = n(&board["skill_fragile_ratio"]);
            let weak = n(&board["skill_weak_ratio"]);
            if fragile > 0.0 || weak > 0.0 {
                for index in 0..self.foes.len() {
                    if !self.in_scope(id, index, 1, false) {
                        continue;
                    }
                    let status = &mut self.foes[index].status;
                    let effect = if n(&board["skill_fragile_magic_only"]) > 0.0 {
                        &mut status.fragile_arts
                    } else {
                        &mut status.fragile
                    };
                    let remaining = self.units[id].until - self.time;
                    effect.apply(self.time, fragile, remaining);
                    status.weak.apply(self.time, weak, remaining);
                }
            }
        }
    }

    pub(super) fn cast(&mut self, id: usize) -> bool {
        let member = &self.roster[id];
        let skill = &member.skill;
        if skill.description.contains("绑定")
            && !member.talents.tokens.is_empty()
            && !self.has_bound_token(id)
        {
            return false;
        }
        let unit = &mut self.units[id];
        if !unit.active
            || unit.stun_until > self.time
            || (unit.casting && unit.until > self.time)
            || skill.kind == "PASSIVE"
            || skill.id.is_empty()
            || !skill.board.is_object()
        {
            return false;
        }
        let board = skill.board;
        let ammo = int(&board["skill_ammo"])
            .max(int(&board["attack@trigger_time"]))
            .max(0);
        let mut duration = skill.duration;
        if duration < 0.0 && n(&board["duration"]) > 0.0 {
            duration = n(&board["duration"]);
        }
        if duration == 0.0 && ammo > 0 {
            duration = -1.0;
        }
        unit.sp = 0.0;
        self.stats[id].casts += 1;
        unit.casts += 1;
        if duration == 0.0 {
            if offensive(board) || n(&board["skill_mode_heal"]) > 0.0 {
                self.attack(id, true);
            } else {
                self.dp = (self.dp + n(&board["cost"]).max(0.0)).min(self.stage.max_cost);
            }
        } else {
            unit.casting = true;
            unit.started = self.time;
            unit.until = if duration > 0.0 {
                self.time + duration
            } else {
                f64::INFINITY
            };
            unit.ammo = ammo;
            unit.hits = 0;
            unit.taken = 0;
            unit.counter_ready = 0.0;
            unit.next_dot =
                self.time + board["skill_dot_interval"].as_f64().unwrap_or(1.0).max(0.2);
            unit.next_hot = self.time + 1.0;
            let multiplier = (1.0 + n(&board["max_hp"])) * (1.0 + n(&board["attack@max_hp"]));
            let max = (member.stats.hp + unit.bonus_hp) * multiplier.clamp(0.1, 10.0);
            unit.hp = (unit.hp + max - unit.max_hp).clamp(1.0, max.max(1.0));
            unit.max_hp = max;
            let shield = n(&board["skill_shield_amount"]) * unit.max_hp;
            if shield > 0.0 {
                let seconds = board["skill_shield_seconds"]
                    .as_f64()
                    .filter(|&v| v > 0.0)
                    .unwrap_or(10.0);
                let until = if n(&board["skill_shield_until_end"]) > 0.0 && duration > 0.0 {
                    unit.until
                } else {
                    self.time + seconds
                };
                unit.shield = unit.shield.max(shield);
                unit.shield_until = unit.shield_until.max(until);
                unit.shield_decay = if n(&board["skill_shield_decay"]) > 0.0 {
                    shield / seconds.max(1.0)
                } else {
                    0.0
                };
            }
        }
        let sleep = n(&board["skill_sleep_at_start"]) > 0.0;
        let stun = n(&board["skill_aoe_stun_dot"]) > 0.0;
        if sleep || stun {
            let mut applied = false;
            for index in 0..self.foes.len() {
                if !self.in_scope(id, index, 1, false) {
                    continue;
                }
                let foe = &mut self.foes[index];
                if stun && foe.spec.data["stunImmune"] != true {
                    foe.status.stun_until = foe
                        .status
                        .stun_until
                        .max(self.time + if duration > 0.0 { duration } else { 10.0 });
                }
                if sleep
                    && (!applied || n(&board["skill_sleep_all"]) > 0.0)
                    && foe.spec.data["sleepImmune"] != true
                {
                    foe.status.sleep_until = foe
                        .status
                        .sleep_until
                        .max(self.time + n(&board["skill_sleep_seconds"]));
                    applied = true;
                }
            }
        }
        self.skill_summons(id);
        self.cast_talents(id);
        self.event("skill", member.inst, 1.0);
        true
    }

    fn expire(&mut self, id: usize) {
        let member = &self.roster[id];
        let board = member.skill.board;
        let power = self.units[id].power(member, board, self.time);
        self.area(
            id,
            power * n(&board["skill_end_burst_scale"]),
            int(&board["skill_end_burst_type"]),
            int(&board["skill_end_burst_scope"]),
            n(&board["skill_end_burst_ground_only"]) > 0.0,
        );
        let unit = &mut self.units[id];
        unit.casting = false;
        unit.max_hp = member.stats.hp + unit.bonus_hp;
        unit.hp = unit.hp.min(unit.max_hp);
        unit.stun_until = unit.stun_until.max(self.time + n(&board["skill_end_stun"]));
        if member.skill.kind == "BOUND" && self.stats[id].kills == unit.kills_on_cast {
            unit.hp = (unit.hp - unit.max_hp * n(&member.skill.raw["attack@hp_ratio"])).max(1.0);
        }
        self.dismiss_summons(id, true);
        if n(&board["skill_end_retreat"]) > 0.0 {
            self.retire(id, false);
        }
    }

    fn periodic(&mut self, id: usize) {
        let member = &self.roster[id];
        let unit = &self.units[id];
        let board = unit.board(member, self.time);
        let power = unit.power(member, board, self.time);
        let span = unit.until - unit.started;
        if span > 0.0 && span.is_finite() {
            self.dp = (self.dp + n(&board["skill_dp_total"]) * DT / span).min(self.stage.max_cost);
        }
        let interval = board["skill_dot_interval"].as_f64().unwrap_or(1.0).max(0.2);
        while self.units[id].next_dot <= self.time {
            self.units[id].next_dot += interval;
            self.area(
                id,
                power * n(&board["skill_dot_scale"]),
                int(&board["skill_dot_type"]),
                int(&board["skill_dot_scope"]),
                n(&board["skill_dot_ground_only"]) > 0.0,
            );
        }
        if self.units[id].next_hot <= self.time {
            self.units[id].next_hot += 1.0;
            self.area(id, power * n(&board["skill_true_dot_scale"]), 2, 1, false);
            self.area(id, power * n(&board["skill_aoe_dot_scale"]), 1, 1, false);
            let hot = n(&board["skill_hot_ratio"]);
            if hot > 0.0 {
                self.heal_nearby(
                    id,
                    hot * power,
                    int(&board["skill_hot_max_targets"]).clamp(1, 20) as usize,
                );
            }
        }
    }

    pub(super) fn update_skill(&mut self, id: usize, aura: f64) {
        if self.units[id].casting && self.time >= self.units[id].until {
            self.expire(id);
        }
        if !self.units[id].active {
            return;
        }
        let member = &self.roster[id];
        let unit = &mut self.units[id];
        let board = unit.board(member, self.time);
        unit.shield = if self.time >= unit.shield_until {
            0.0
        } else {
            (unit.shield - unit.shield_decay * DT).max(0.0)
        };
        let regen = member.hp_recovery
            + member.talents.regen
            + unit.stats.regen
            + (member.talents.hp_regen + n(&board["hp_recovery_per_sec_by_max_hp_ratio"]))
                * unit.max_hp;
        let loss = n(&board["skill_drain_flat_per_second"])
            + (n(&board["skill_self_drain_ratio"]) + n(&board["skill_drain_ratio_per_second"]))
                * unit.max_hp;
        unit.hp = (unit.hp - loss * DT).max(1.0);
        if regen > 0.0 {
            self.heal(id, id, regen * DT);
        }
        if self.units[id].casting {
            self.periodic(id);
            return;
        }
        let skill = &member.skill;
        let unit = &mut self.units[id];
        if unit.stun_until > self.time || skill.kind == "PASSIVE" || skill.sp_cost <= 0.0 {
            return;
        }
        if matches!(skill.sp_type, "INCREASE_WITH_TIME" | "" | "8") {
            unit.gain(member, (member.sp_recovery + aura + unit.stats.sp) * DT);
        }
        let manual = skill.kind != "AUTO";
        if unit.sp + 1e-9 >= skill.sp_cost
            && (!manual || unit.casts_left > 0)
            && self.cast(id)
            && manual
        {
            self.units[id].casts_left -= 1;
        }
    }
}
