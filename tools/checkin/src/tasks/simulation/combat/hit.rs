use super::{int, n, scale, Battle, Foe, Member, Unit};
use serde_json::Value;

pub(super) fn offensive(board: &Value) -> bool {
    [
        "atk",
        "attack@atk",
        "atk_scale",
        "attack@atk_scale",
        "damage_scale",
        "attack@damage_scale",
    ]
    .iter()
    .any(|&key| board[key].is_number())
}

fn stack(count: i64, step: f64, cap: f64) -> f64 {
    (count as f64 * step).min(if cap > 0.0 { cap } else { step })
}

fn count(board: &Value, base: &str, attack: &str, limit: i64) -> usize {
    (n(&board[base]).max(n(&board[attack])).round() as i64).clamp(1, limit) as usize
}

impl Unit {
    pub(super) fn power(&self, member: &Member, board: &Value, now: f64) -> f64 {
        let mut atk = member.stats.atk * (1.0 + self.stats.atk);
        let mut flat = self.aura_atk;
        let mut target_atk = n(&board["attack@atk"]);
        if n(&board["skill_atk_ramp_down"]) == target_atk
            || (member.token.is_none() && member.skill.description.contains("绑定"))
        {
            target_atk = 0.0;
        }
        for value in [n(&board["atk"]), target_atk] {
            if value.abs() <= 5.0 {
                atk *= (1.0 + value).max(0.0);
            } else {
                flat += value;
            }
        }
        let growth = stack(
            self.taken,
            n(&board["skill_atk_stack_per_hit"]),
            n(&board["skill_atk_stack_max"]),
        ) + stack(
            self.hits,
            n(&board["skill_atk_stack_on_attack_per_hit"]),
            n(&board["skill_atk_stack_on_attack_max"]),
        );
        let elapsed = if self.casting && self.until > self.started {
            ((now - self.started) / (self.until - self.started)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ramp = if member.token.is_none() && member.skill.description.contains("绑定") {
            0.0
        } else {
            n(&board["skill_atk_ramp"]) * elapsed
                + n(&board["skill_atk_ramp_down"]) * (1.0 - elapsed)
        };
        (atk * (1.0 + growth + ramp) + flat).max(0.0)
    }
}

impl Foe<'_> {
    fn priority(&self, kind: i64, now: f64) -> f64 {
        match kind {
            1 => self.hp / self.spec.stats.hp,
            2 => -self.def(now),
            3 => self.def(now),
            4 => {
                if self.spec.flying {
                    0.0
                } else {
                    1.0
                }
            }
            5 => -n(&self.spec.data["massLevel"]),
            6 => {
                if self.blocked.is_none() {
                    0.0
                } else {
                    1.0
                }
            }
            7 => {
                if self.status.sleep_until > now {
                    0.0
                } else {
                    1.0
                }
            }
            _ => 0.0,
        }
    }
}

impl Battle<'_> {
    pub(super) fn period(&self, id: usize) -> f64 {
        let unit = &self.units[id];
        let member = &self.roster[id];
        let board = unit.board(member, self.time);
        let bonus = n(&board["attack_speed"])
            + unit.stats.speed
            + stack(
                unit.hits,
                n(&board["skill_as_stack_on_attack_per_hit"]),
                n(&board["skill_as_stack_on_attack_max"]),
            )
            + stack(
                unit.hits,
                n(&board["skill_steal_as_per_hit"]),
                n(&board["skill_steal_as_max"]),
            );
        let mut stats = member.stats;
        let value = n(&board["interval_adjust_value"]);
        match int(&board["interval_adjust_kind"]) {
            1 if value > 0.0 => stats.interval *= value.clamp(0.05, 10.0),
            2 => stats.interval += value.clamp(-5.0, 5.0),
            _ => stats.interval += n(&board["base_attack_time"]),
        }
        stats.period(bonus).max(0.05)
    }

    pub(super) fn strike(&mut self, id: usize, index: usize, raw: f64, kind: i64, board: &Value) {
        let (adjusted, bonus, pierce) = self.outgoing(id, index, raw, kind);
        let raw = adjusted;
        let member = &self.roster[id];
        let enemy = &self.foes[index];
        let basic = match kind {
            2 => raw,
            1 => {
                let res = (enemy.spec.stats.res
                    - enemy.status.res_down.value(self.time)
                    - member.talents.res_pierce)
                    .clamp(0.0, 100.0);
                raw * (1.0 - res / 100.0)
            }
            _ => {
                let percent = (n(&board["def_penetrate"]) + member.talents.def_pierce + pierce)
                    .clamp(0.0, 1.0);
                let flat = n(&board["def_penetrate_fixed"])
                    .max(n(&board["attack@def_penetrate_fixed"]))
                    + member.talents.pierce;
                raw - (enemy.def(self.time) * (1.0 - percent) - flat).max(0.0)
            }
        };
        let mut fragile = enemy.status.fragile.value(self.time);
        if kind == 1 {
            fragile = fragile.max(enemy.status.fragile_arts.value(self.time));
        }
        let factor =
            member.damage * scale(&board["damage_scale"]) * scale(&board["attack@damage_scale"]);
        let resistance =
            (n(&enemy.spec.data["damageResistance"]) + enemy.bonus.resistance).clamp(0.0, 0.99);
        let damage = basic.max(raw * member.talents.min_damage.max(0.05))
            * (1.0 + fragile)
            * (1.0 - resistance)
            * factor
            * bonus;
        self.damage(id, index, damage);
    }

    fn targets(&self, id: usize, board: &Value) -> Vec<usize> {
        let unit = &self.units[id];
        let member = &self.roster[id];
        let group = matches!(member.class, "centurion" | "crusher" | "pusher")
            || n(&board["skill_mode_blocked_group"]) > 0.0
            || (board.is_object()
                && member.skill.kind == "BOUND"
                && member.skill.description.contains("攻击阻挡的所有敌人"));
        let min = n(&board["skill_target_min_hp_ratio"]);
        let max = scale(&board["skill_target_max_hp_ratio"]);
        let mut priority = int(&board["skill_target_priority"]);
        if priority == 0 {
            priority = match member.class {
                "longrange" => 3,
                "fastshot" => 4,
                _ => 0,
            };
        }
        let extend = int(&board["skill_range_extend_cells"]).clamp(0, 6) as i32;
        let mut list: Vec<_> = (0..self.foes.len())
            .filter(|&index| {
                let foe = &self.foes[index];
                let ratio = foe.hp / foe.spec.stats.hp;
                if foe.hp <= 0.0 || ratio < min || ratio > max {
                    return false;
                }
                if foe.blocked == Some(id) {
                    return true;
                }
                if board.is_object()
                    && member.skill.description.contains("仅选择")
                    && member.skill.description.contains("被阻挡的")
                    && foe.blocked.is_none()
                {
                    return false;
                }
                if let Some(owner) = member
                    .token
                    .filter(|t| t.inherit_range)
                    .and_then(|t| t.owner)
                {
                    let host = &self.units[owner];
                    return host.active
                        && self.roster[owner].covers(
                            host.cell,
                            host.direction,
                            foe.cell,
                            host.casting,
                        );
                }
                if group || (foe.spec.flying && (member.melee() || member.class == "bombarder")) {
                    return false;
                }
                let step = super::Cell(0, 1).rotate(unit.direction - 1);
                (0..=extend).any(|offset| {
                    let from =
                        super::Cell(unit.cell.0 + step.0 * offset, unit.cell.1 + step.1 * offset);
                    member.covers(from, unit.direction, foe.cell, board.is_object())
                })
            })
            .collect();
        list.sort_by(|&a, &b| {
            let (a, b) = (&self.foes[a], &self.foes[b]);
            (a.blocked != Some(id))
                .cmp(&(b.blocked != Some(id)))
                .then_with(|| {
                    a.priority(priority, self.time)
                        .total_cmp(&b.priority(priority, self.time))
                })
                .then_with(|| b.progress().total_cmp(&a.progress()))
                .then(a.index.cmp(&b.index))
        });
        let mut max = count(board, "max_target", "attack@max_target", 20);
        if group
            || n(&board["skill_mode_group_all"]) > 0.0
            || matches!(member.class, "splashcaster" | "reaperrange" | "stalker")
            || (member.class == "fortress" && unit.occupied == 0)
        {
            max = 20;
        } else if member.class == "chain" {
            max = max.max(3);
        } else if member.class == "reaper" {
            max = max.max(member.block as usize);
        }
        list.truncate(max);
        list
    }

    fn displacement(&mut self, index: usize, board: &Value) {
        let foe = &self.foes[index];
        if foe.spec.flying {
            return;
        }
        let mass = n(&foe.spec.data["massLevel"]);
        let shift = if let Some(force) = board["skill_push_cells"].as_f64() {
            match (force - mass).floor() as i64 {
                ..=-3 => 0.0,
                -2 => -0.12,
                -1 => -0.44,
                0 => -1.7,
                1 => -2.14,
                2 => -2.96,
                _ => -3.53,
            }
        } else {
            board["skill_pull_cells"]
                .as_f64()
                .filter(|&force| force - mass > -3.0)
                .unwrap_or(0.0)
        };
        if shift != 0.0 {
            self.release(index);
            let foe = &mut self.foes[index];
            foe.distance = (foe.distance + shift).clamp(0.0, foe.path.length);
            foe.refresh();
        }
    }

    pub(super) fn inflict(&mut self, id: usize, index: usize, power: f64, board: &Value) {
        let foe = &mut self.foes[index];
        let now = self.time;
        let status = &mut foe.status;
        let stun = n(&board["stun"]).max(n(&board["attack@stun"]));
        if stun > 0.0
            && foe.spec.data["stunImmune"] != true
            && self.random.draw() < scale(&board["attack@prob"])
        {
            status.stun_until = status.stun_until.max(now + stun);
        }
        if foe.spec.data["sleepImmune"] != true
            && n(&board["skill_sleep_on_hit_chance"]) > 0.0
            && self.random.draw() < n(&board["skill_sleep_on_hit_chance"])
        {
            status.sleep_until = status
                .sleep_until
                .max(now + n(&board["skill_sleep_on_hit_seconds"]));
        }
        let cold = n(&board["skill_cold_seconds"]);
        if cold > 0.0 && foe.spec.data["coldImmune"] != true {
            if status.cold_until > now && foe.spec.data["frozenImmune"] != true {
                status.stun_until = status.stun_until.max(now + cold);
            }
            status.cold_until = now + cold;
            status.speed_down.apply(now, 30.0, cold);
        }
        let sluggish = n(&board["sluggish"]).max(n(&board["attack@sluggish"]));
        let bind = if foe.spec.data["bindImmune"] == true {
            0.0
        } else {
            n(&board["skill_bind_seconds"])
        };
        status.root_until = status.root_until.max(now + sluggish.max(bind));
        let duration = board["attack@duration"]
            .as_f64()
            .or_else(|| board["duration"].as_f64())
            .unwrap_or(1.0);
        status.slow.apply(now, -n(&board["move_speed"]), duration);
        if self.roster[id].class == "slower" {
            status.slow.apply(now, 0.8, 0.8);
        }
        status
            .speed_down
            .apply(now, -n(&board["attack@attack_speed"]), duration);
        status.weak.apply(
            now,
            n(&board["skill_enemy_atk_down_ratio"]),
            n(&board["skill_enemy_atk_down_seconds"]),
        );
        status
            .weak
            .apply(now, n(&board["skill_weak_ratio"]), duration);
        let fragile = if n(&board["skill_fragile_magic_only"]) > 0.0 {
            &mut status.fragile_arts
        } else {
            &mut status.fragile
        };
        fragile.apply(now, n(&board["skill_fragile_ratio"]), duration);
        let def = n(&board["enemy_def_debuff"]).abs();
        let res = n(&board["enemy_res_debuff"]).abs();
        status.def_down.apply(
            now,
            if def <= 1.0 {
                def * foe.spec.stats.def
            } else {
                def
            },
            n(&board["enemy_def_debuff_seconds"]),
        );
        status.res_down.apply(
            now,
            if res <= 1.0 {
                res * foe.spec.stats.res
            } else {
                res
            },
            n(&board["enemy_res_debuff_seconds"]),
        );
        let dot = n(&board["skill_target_dot_scale"]) * power;
        if dot > 0.0 {
            let limit = int(&board["skill_target_dot_max_stacks"]).max(1) as f64;
            status.dot.apply(
                now,
                (status.dot.value(now) + dot).min(limit * dot),
                n(&board["skill_target_dot_seconds"]),
            );
            status.dot_by = id;
        }
        self.displacement(index, board);
    }

    fn extra(&mut self, id: usize, index: usize, power: f64, board: &Value) {
        let scale = n(&board["skill_extra_magic_hit_scale"]);
        if scale > 0.0 {
            self.strike(id, index, power * scale, 1, &Value::Null);
        }
        let scale = n(&board["skill_extra_hit_scale"]);
        let target = &self.foes[index];
        let threshold = n(&board["skill_extra_hit_ratio"]);
        let above = n(&board["skill_extra_hit_above"]) > 0.0;
        if scale <= 0.0
            || (threshold > 0.0
                && if above {
                    target.hp < threshold * target.spec.stats.hp
                } else {
                    target.hp > threshold * target.spec.stats.hp
                })
        {
            return;
        }
        let kind = int(&board["skill_extra_hit_type"]);
        for _ in 0..int(&board["skill_extra_hit_count"]).clamp(1, 5) {
            self.strike(id, index, power * scale, kind, &Value::Null);
        }
    }

    fn swing(&mut self, id: usize, board: &Value, mut power: f64) -> bool {
        let member = &self.roster[id];
        let class = member.class;
        let targets = self.targets(id, board);
        if targets.is_empty() {
            if class == "mystic" {
                self.units[id].charged = (self.units[id].charged + 1).min(3);
            }
            return false;
        }
        let kind = if n(&board["skill_damage_true"]) > 0.0 {
            2
        } else if n(&board["skill_arts"]) > 0.0
            || member.role == "CASTER"
            || (class == "artsprotector" && board.is_object())
            || matches!(
                class,
                "artsfghter"
                    | "slower"
                    | "underminer"
                    | "blessing"
                    | "summoner"
                    | "incantationmedic"
            )
        {
            1
        } else {
            0
        };
        let mut times = if offensive(board) {
            count(board, "times", "attack@times", 10)
        } else {
            1
        };
        if matches!(class, "sword" | "bombarder") {
            times = times.max(2);
        }
        if member.talents.double_chance > 0.0 && self.random.draw() < member.talents.double_chance {
            times *= 2;
        }
        if class == "mystic" {
            times += self.units[id].charged as usize;
            self.units[id].charged = 0;
        }
        let deploy_only = board.is_object() && member.skill.description.contains("出现时会对附近");
        if !deploy_only {
            power *= scale(&board["atk_scale"]) * scale(&board["attack@atk_scale"]);
        }
        if board.is_object() {
            power *= scale(&member.skill.raw["attack@atk_scale_3"]);
        }
        let mut hits = 0;
        let previous = self.stats[id].damage;
        let center = self.foes[targets[0]].cell;
        let primary = self.attack_talents(id, targets[0]);
        for (rank, &index) in targets.iter().enumerate() {
            let foe = &self.foes[index];
            let mut raw = if rank == 0 { power * primary } else { power };
            if foe.spec.flying {
                raw *= 1.0 + member.talents.vs_flying;
            }
            if class == "instructor" && foe.blocked.is_none() {
                raw *= 1.2;
            }
            if class == "chain" {
                raw *= 0.85_f64.powi(rank as i32);
            }
            if class == "reaperrange" && self.units[id].cell.distance(foe.cell) <= 1 {
                raw *= 1.5;
            }
            for hit in 0..times {
                if self.foes[index].hp <= 0.0 {
                    break;
                }
                let mut dealt = raw;
                if class == "bombarder" && hit == 1 {
                    dealt *= 0.5;
                }
                if member.talents.crit_chance > 0.0
                    && self.random.draw() < member.talents.crit_chance
                {
                    dealt *= member.talents.crit_scale;
                }
                self.strike(id, index, dealt, kind, board);
                self.hit_talents(id, index, power, rank == 0 && hit == 0);
                hits += 1;
                if self.foes[index].hp > 0.0 {
                    self.extra(id, index, power, board);
                }
                if self.foes[index].hp > 0.0 {
                    if !deploy_only
                        && !(board.is_object()
                            && member.skill.description.contains("部署后")
                            && member.skill.description.contains("周围敌人"))
                    {
                        self.inflict(id, index, power, board);
                    }
                }
            }
        }
        let splash = n(&board["skill_splash_scale"]).max(if class == "hammer" { 0.5 } else { 0.0 });
        if splash > 0.0 {
            let radius = 1 + int(&board["skill_splash_radius_bonus"]) as i32;
            for index in 0..self.foes.len() {
                let foe = &self.foes[index];
                if foe.hp > 0.0
                    && !targets.contains(&index)
                    && center.distance(foe.cell) <= radius
                    && (!foe.spec.flying || !member.melee())
                {
                    self.strike(id, index, power * splash, kind, board);
                }
            }
        }
        self.hit_summons(id, center);
        let damage = self.stats[id].damage - previous;
        let ally_heal = power * n(&board["skill_heal_ally_on_hit_atk_ratio"])
            + if class == "incantationmedic" {
                damage * 0.5
            } else {
                0.0
            };
        if ally_heal > 0.0 {
            self.heal_nearby(id, ally_heal, 1);
        }
        let unit = &mut self.units[id];
        unit.hits += hits;
        unit.last_attack = self.time;
        if member.talents.attack_sp > 0.0 {
            unit.gain(member, member.talents.attack_sp);
        }
        let drain_base = if n(&board["skill_drain_attack_on_max_hp"]) > 0.0 {
            unit.max_hp
        } else {
            unit.hp
        };
        unit.hp = (unit.hp - n(&board["skill_drain_ratio_per_attack"]) * drain_base).max(1.0);
        let restored = damage
            * (n(&board["attack@atk_to_hp_recovery_ratio"])
                + n(&board["skill_heal_self_damage_ratio_per_attack"]))
            + power * n(&board["skill_heal_self_atk_ratio_per_attack"])
            + unit.max_hp * n(&board["skill_heal_self_max_hp_ratio_per_attack"])
            + if class == "reaper" {
                50.0 * hits as f64
            } else {
                0.0
            };
        self.heal(id, id, restored);
        true
    }

    pub(super) fn attack(&mut self, id: usize, instant: bool) {
        let member = &self.roster[id];
        let unit = &self.units[id];
        let board = if instant {
            member.skill.board
        } else {
            unit.board(member, self.time)
        };
        if member.class == "bard"
            || member
                .token
                .is_some_and(|token| token.barrier || token.trap)
        {
            return;
        }
        let power = unit.power(member, board, self.time);
        let heal = (member.role == "MEDIC" && member.class != "incantationmedic")
            || n(&board["skill_mode_heal"]) > 0.0
            || (member.class == "blessing" && board.is_object());
        let active = if heal {
            let base = if member.class == "ringhealer" { 3 } else { 1 };
            let max = count(board, "max_target", "attack@max_target", 20).max(base);
            let multiplier = (1.0 + n(&board["heal_scale"]))
                * (1.0 + n(&board["attack@heal_scale"]))
                * if member.class == "blessing" {
                    0.75
                } else {
                    1.0
                };
            self.heal_nearby(id, power * multiplier, max)
        } else {
            self.swing(id, board, power)
        };
        if active && !instant {
            let unit = &mut self.units[id];
            if member.skill.sp_type == "INCREASE_WHEN_ATTACK" {
                unit.gain(member, member.skill.sp_inc);
            }
            if unit.casting && unit.ammo > 0 {
                unit.ammo -= 1;
                if unit.ammo == 0 {
                    unit.until = self.time;
                }
            }
        }
    }
}
