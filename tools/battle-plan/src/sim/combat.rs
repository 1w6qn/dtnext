use super::*;
mod flight;
mod roadblock;
pub(super) use flight::{Flight, Windup};
use frames::Flag;
pub(super) use roadblock::Mark;
type Journal = Option<Vec<serde_json::Value>>;
use crate::roster::Operator;
use std::cmp::Reverse;

impl World {
    fn shelter(&self, s: &Stage, index: usize) -> (f32, i32) {
        let u = &self.units[index];
        let tr = s.ops[u.pick.op].traits.specialty;
        if self.tick < u.until {
            tr.active_shelter
        } else {
            tr.shelter
        }
        .unwrap_or_default()
    }
    pub(super) fn take_damage(&mut self, s: &Stage, j: usize, amount: Hp) {
        let u = &mut self.units[j];
        if u.switching() {
            return;
        }
        u.hp = u.hp.loss(amount);
        let Some(rule) = s.ops[u.pick.op].traits.last_stand else {
            return;
        };
        if u.last_stand_until.is_none() && u.hp.as_f32() <= u.max_hp as f32 * rule.threshold {
            let until = self.tick.saturating_add(rule.duration);
            u.last_stand_until = Some(until);
            u.hp =
                u.hp.max(1.into())
                    .heal(Hp::from(u.max_hp).scaled(rule.heal), u.max_hp);
            self.triggered.add(Flag::LastStand);
            record!(self.journal,"kind":"last_stand","unit":format!("a:{j}"),"hp":u.hp,"until":until);
        }
        if u.last_stand_until.is_some_and(|until| until > self.tick) {
            u.hp = u.hp.max(Hp::from(u.max_hp).scaled(rule.floor));
        }
    }

    pub(super) fn tick_objects(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        let enemies = self.active.len();
        self.advance_projectiles(s)?;
        self.advance_hostile_shots(s)?;
        self.update_routes(s, b)?;
        self.obstacle_blocks(s);
        self.enemy_medicine(s);
        if self.pollution.enemies {
            self.originium_tick(s, b)?;
        }
        let mut targets = Vec::new();
        let mut i = 0;
        // 单位按注册顺序更新。干员和敌人各自按创建顺序追加，当帧新生对象下帧才更新。
        for j in 0..=self.units.len() {
            while i < enemies && self.active[i].preceding_units <= j {
                if i != 0 && i & 127 == 0 && b.should_stop() {
                    bail!("interrupted")
                }
                if self.active[i].abilities.identification.is_some() {
                    self.identify(s, i);
                }
                if self.active[i].engagement.is_some() {
                    self.engage_miners(s, i);
                    self.dyegrd_tick(s, i)?;
                }
                if self.active[i].drama.is_some() {
                    self.drama_tick(s, i)?;
                }
                if self.active[i].tersia.is_some() {
                    self.tersia_tick(s, i)?;
                }
                self.move_enemy(s, i)?;
                let abilities = &s.enemies[self.active[i].spawn.enemy].abilities;
                if self.active[i].hp > 0
                    && abilities.drama.is_none()
                    && abilities.tersia.is_none()
                    && abilities.dyegrd.is_none()
                {
                    self.hostile_tick(s, i, &mut targets)?;
                }
                i += 1;
            }
            if j < self.units.len() {
                self.execute_aura(s, j)?;
                self.try_attack(s, b, j)?;
                self.block(s, j);
            }
        }
        if self.active.iter().any(|e| e.tersia.is_some()) {
            self.tersia_impacts(s)?;
        }
        self.summon_attacks(s)?;
        self.resolve_fission(s)?;
        self.resolve_dead_spawn(s)?;
        self.finish_kills(s);
        self.update_routes(s, b)
    }

    fn settle(&mut self, s: &Stage, attack: Attack) -> Result<()> {
        let j = attack.index;
        let op = &s.ops[attack.op];
        if attack.killed
            && self.tick < self.units[j].until
            && let (Some(m), Some(spec)) = (&mut self.units[j].magazine, op.traits.hunter)
        {
            m.on_kill(spec);
        }
        for &amount in &attack.arts_heals {
            self.triggered.add(Flag::ArtsHeal);
            if let Some(idx) = attack.injured(s, self, &[]) {
                let ally = &mut self.units[idx];
                let before = ally.hp;
                ally.hp = ally.hp.heal(amount, ally.max_hp);
                record!(self.journal,"kind":"arts_heal","unit":format!("a:{j}"),"target":format!("a:{idx}"),"amount":ally.hp-before,"hp":ally.hp);
            }
        }
        if op.traits.specialty.fortress_melee {
            self.triggered.add(if attack.fortress_melee {
                Flag::FortressMelee
            } else {
                Flag::FortressRanged
            });
        }
        for &idx in &attack.status_hits {
            let e = &mut self.active[idx];
            if e.hp <= 0 {
                continue;
            }
            if attack.sluggish > 0 {
                self.triggered.add(Flag::Sluggish);
                e.slow_until = e.slow_until.max(self.tick.saturating_add(attack.sluggish));
                record!(self.journal,"kind":"sluggish","unit":format!("e:{}",e.spawn.ordinal),"until":e.slow_until);
            }
            if attack.bind > 0 {
                self.triggered.add(Flag::Bind);
                e.bound_until = e.bound_until.max(self.tick.saturating_add(attack.bind));
                record!(self.journal,"kind":"bind","unit":format!("e:{}",e.spawn.ordinal),"until":e.bound_until);
            }
            if attack.stun > 0 {
                e.stun(
                    s,
                    self.tick,
                    attack.stun,
                    &mut self.triggered,
                    &mut self.journal,
                );
            }
        }
        for &(target, arts) in &attack.element_hits {
            self.apply_necrosis(s, j, target, arts, 0.)?;
        }
        if let Some(primary) = attack.primary {
            if op.traits.arts_debuff.is_some() {
                self.triggered.add(Flag::ArtsDebuff);
            }
            if op.traits.mass_arts.is_some() {
                self.mass_arts(s, j, primary)?;
            }
            if attack.effect == Effect::Physical && op.traits.physical_dealt != 1. {
                self.triggered.add(Flag::PhysicalFactor);
            }
            self.extra_arts(s, j, primary, attack.panel)?;
        }
        if !attack.shocks.is_empty() {
            self.aftershocks(s, j, attack.panel, attack.afterimage_prob, &attack.shocks)?;
        }
        self.triggered.add(if attack.effect == Effect::Heal {
            Flag::Heal
        } else {
            Flag::Attack
        });
        if attack.effect != Effect::Heal && op.traits.strike_proc.is_some() {
            self.triggered.add(Flag::Proc);
        }
        if op.traits.deploy.arts_fragile.is_some() && attack.effect != Effect::Heal {
            self.triggered.add(Flag::ArtsFragile);
        }
        if attack.fast {
            self.triggered.add(Flag::Fast);
        }
        if attack.strike_skill {
            self.triggered.add(Flag::Strike);
        }
        if attack.all_targets {
            self.triggered.add(Flag::AllTargets);
        }
        if attack.splash {
            self.triggered.add(Flag::Splash);
        }
        if attack.near_hit {
            self.triggered.add(Flag::NearDamage);
        }
        if attack.effect == Effect::Physical && op.traits.defense_penetration > 0 {
            self.triggered.add(Flag::Penetration);
        }
        if attack.hit_air {
            self.triggered.add(Flag::AirDamage);
        }
        if attack.hit_blocked {
            self.triggered.add(Flag::BlockedDamage);
        }
        if attack.hit_primary {
            self.triggered.add(Flag::PrimaryDamage);
        }
        if op.traits.aftershock > 0. {
            self.triggered.add(Flag::Aftershock);
        }
        let heal = attack.recovery(op);
        if heal > 0 && self.units[j].hp > 0 {
            let actor = &mut self.units[j];
            let old = actor.hp;
            actor.hp = actor.hp.heal(heal, actor.max_hp);
            self.triggered.add(Flag::SelfHeal);
            record!(self.journal,"kind":"self_heal","unit":format!("a:{j}"),"amount":actor.hp-old,"hp":actor.hp);
        }
        self.units[j].drone_target = attack.drone_target;
        self.units[j].drone_stacks = attack.drone_stacks;

        self.grant(attack.kill_dp);
        if attack.kill_dp != 0 {
            if attack.attack_dp {
                self.triggered.add(Flag::DpOnAttack);
            }
            record!(self.journal,"kind":"attack_dp","unit":format!("a:{j}"),"amount":attack.kill_dp);
        }
        Ok(())
    }

    pub(super) fn finish_kills(&mut self, s: &Stage) {
        self.remove_orphaned_fragments(s);
        if self.pollution.enemies {
            for i in 0..self.active.len() {
                let e = &self.active[i];
                if e.hp == 0 && e.abilities.revive_until.is_none() && !e.has_next_phase(s) {
                    self.originium_death(s, i);
                }
            }
        }
        let required_total = self.required_total(s);
        for e in &mut self.active {
            if e.hp != 0 || e.abilities.revive_until.is_some() {
                continue;
            }
            e.cancel_enemy_attack(&mut self.journal, "death");
            e.obstacle = None;
            if let Some(k) = e.blocked.take() {
                self.units[k].used -= s.enemies[e.spawn.enemy].block;
            }
            if e.has_next_phase(s)
                && let Some(revive) = s.enemies[e.spawn.enemy].abilities.revive
            {
                let until = self.tick.saturating_add(revive.duration);
                e.abilities.revive_until = Some(until);
                e.blocked_at = NEVER;
                e.movement = e.movement.saturating_add(revive.duration);
                self.triggered.add(Flag::Revive);
                record!(self.journal,"kind":"reviving","unit":format!("e:{}",e.spawn.ordinal),"until":until);
                continue;
            }
            if let Some(crate::stage::enemy::NeutralRule::Civilian { penalty }) =
                s.enemies[e.spawn.enemy].neutral
            {
                self.resolved_required += usize::from(e.required(s));
                self.civilian_casualties += 1;
                self.civilian_life_lost += penalty;
                self.lives = self.lives.saturating_sub(penalty);
                self.triggered.add(Flag::CivilianDeath);
                record!(self.journal,"kind":"civilian_death","unit":format!("e:{}",e.spawn.ordinal),"life":penalty);
                continue;
            }
            if let Some(crate::stage::enemy::Drama::Talulah { penalty, .. }) =
                s.enemies[e.spawn.enemy].abilities.drama
            {
                self.lives = self.lives.saturating_sub(penalty);
                self.triggered.add(Flag::DramaPenalty);
                record!(self.journal,"kind":"drama_death","unit":format!("e:{}",e.spawn.ordinal),"life":penalty);
            }
            self.triggered.add(Flag::Kill);
            if let Some(rule) = &s.rules.environment.death_blast {
                let blast = explosions::Explosion {
                    due: self.tick,
                    source: e.spawn.ordinal,
                    position: [e.position.row, e.position.col],
                    power: e.power(s, rule.scale),
                    radius: rule.radius,
                    cold: 0,
                };
                let slot = self.explosions.partition_point(|p| p.due <= blast.due);
                self.explosions.insert(slot, blast);
                self.triggered.add(Flag::DeathBlast);
                record!(self.journal,"kind":"death_blast","unit":format!("e:{}",e.spawn.ordinal),"power":blast.power,"radius":blast.radius);
            }
            if let Some(boom) = s.enemies[e.spawn.enemy].abilities.boom {
                let blast = explosions::Explosion {
                    due: self.tick.saturating_add(boom.delay),
                    source: e.spawn.ordinal,
                    position: [e.position.row, e.position.col],
                    power: e.power(s, boom.scale),
                    radius: boom.radius,
                    cold: boom.cold,
                };
                let slot = self.explosions.partition_point(|p| p.due <= blast.due);
                self.explosions.insert(slot, blast);
                self.triggered.add(Flag::Boom);
                record!(self.journal,"kind":"enemy_boom_queued","unit":format!("e:{}",e.spawn.ordinal),"due":blast.due);
            }
            if e.required(s) {
                self.resolved_required += 1;
                self.required_kills += 1;
                self.last_required_kill = Some(self.tick);
                if self.resolved_required == required_total {
                    if s.identity.finish_clock == crate::FinishClock::LastKill {
                        self.triggered.add(Flag::VictoryDelay);
                        record!(self.journal,"kind":"victory_countdown","due":self.tick.saturating_add(FPS-1));
                    }
                }
            }
            self.kills += 1;
            record!(self.journal,"kind":"kill","unit":format!("e:{}",e.spawn.ordinal));
            if let Some(cell) = e.summons.as_ref().and_then(|d| d.tree) {
                self.reinforcements.tree_cells.remove(&cell);
                record!(self.journal,"kind":"tree_cleared","unit":format!("e:{}",e.spawn.ordinal),"position":s.board.rc(cell));
            }
            self.dp = (self.dp + s.rules.on_kill).min(self.dp_cap);
        }
        if self.has_civilians {
            for i in 0..self.active.len() {
                if self.active[i].hp <= 0 && self.active[i].engaged() {
                    self.engage_miners(s, i);
                }
            }
        }
        self.active
            .retain(|e| e.hp > 0 || e.abilities.revive_until.is_some());
    }

    pub(super) fn defense(&self, s: &Stage, index: usize) -> i32 {
        let u = &self.units[index];
        let op = &s.ops[u.pick.op];
        let bonus = match op.skill {
            Some(Skill::Window { defense, .. }) if self.tick < u.until => defense,
            Some(Skill::Toggle { defense, .. }) if u.toggle => defense,
            _ => 0.,
        };
        let scale = if s.board.tiles[u.pick.cell as usize].corrosion {
            0.5
        } else {
            1.
        };
        let flat = s.board.tiles[u.pick.cell as usize].terrain.defense;
        ((((op.defense + flat) as f32 + u.armor_loss.delta() - u.afflictions.armor_loss as f32)
            * (1.
                + op.talents.defense_ratio(
                    bonus
                        + u.substitute(op).map_or(0., |d| d.defense)
                        + u.battle_bonus(op).defense
                        + u.song.defense_ratio
                        + self.shelter(s, index).0,
                ))
            + u.song.defense as f32)
            * scale
            * u.afflictions.multiplier(self.tick))
        .max(0.)
        .round() as i32
    }

    pub(super) fn hurt(
        &mut self,
        s: &Stage,
        source: usize,
        j: usize,
        effect: Effect,
        scale: f32,
    ) -> Result<bool> {
        let e = &self.active[source];
        self.enemy_hit(
            s,
            e.spawn.ordinal,
            e.ground_cell(s),
            j,
            effect,
            e.power(s, scale),
        )
    }

    pub(super) fn enemy_hit(
        &mut self,
        s: &Stage,
        ordinal: usize,
        origin: u16,
        j: usize,
        effect: Effect,
        power: i32,
    ) -> Result<bool> {
        if self.units[j].switching() {
            return Ok(false);
        }
        let defense = self.defense(s, j);
        let guard = self.flying_guard(s, j).1;
        let u = &mut self.units[j];
        let op = &s.ops[u.pick.op];
        self.triggered.add(Flag::Retaliation);
        let (name, flag, dodge) = if effect == Effect::Physical {
            let bonus = match op.skill {
                Some(Skill::Toggle { physical_dodge, .. }) if u.toggle => physical_dodge,
                Some(Skill::Window { physical_dodge, .. }) if self.tick < u.until => physical_dodge,
                _ => 0.,
            };
            (
                "physical_dodge",
                Flag::Dodge,
                1. - (1. - op.traits.physical_dodge) * (1. - bonus),
            )
        } else {
            let bonus = match op.skill {
                Some(Skill::Window { arts_dodge, .. }) if self.tick < u.until => arts_dodge,
                _ => 0.,
            };
            (
                "arts_dodge",
                Flag::ArtsDodge,
                1. - (1. - op.traits.arts_dodge) * (1. - bonus),
            )
        };
        if dodge > 0. {
            self.triggered.add(flag);
            if self.rng.check(name, j, ordinal, dodge)? {
                record!(self.journal,"kind":"dodge","unit":format!("a:{j}"),"source":format!("e:{ordinal}"),"effect":effect);
                return Ok(false);
            }
        }
        let factor = s.board.layer_damage(origin, u.pick.cell);
        if factor != 1. {
            self.triggered.add(Flag::Highland);
        }
        let doll = u.substitute(op);
        let res = op.res + doll.map_or(0, |d| d.res) + self.shelter(s, j).1;
        let protection = guard.min(doll.map_or(1., |d| d.damage_taken));
        let mut hit = damage(power, defense, res, effect)
            .scaled(factor)
            .scaled(protection);
        if effect == Effect::Physical && op.traits.physical_taken != 1. {
            self.triggered.add(Flag::PhysicalFactor);
            hit = hit.scaled(op.traits.physical_taken);
        }
        self.take_damage(s, j, hit);
        record!(self.journal,"kind":"hit","unit":format!("e:{ordinal}"),"target":format!("a:{j}"),"effect":effect,"amount":hit,"hp":self.units[j].hp);
        if hit > 0 && self.on_hologram_hit(s, j, ordinal) {
            return Ok(true);
        }
        if self.units[j].hp == 0 {
            self.defeat_operator(s, j);
        } else {
            self.gain_charge(s, j, true);
        }
        Ok(true)
    }

    pub(super) fn defeat_operator(&mut self, s: &Stage, j: usize) {
        if self.units[j].hp == 0 && self.try_substitute(s, j) {
            return;
        }
        self.deaths += 1;
        self.first_death.get_or_insert(Incident {
            tick: self.tick,
            index: j,
            hp: Hp::ZERO,
        });
        self.triggered.add(Flag::Death);
        record!(self.journal,"kind":"death","unit":format!("a:{j}"));
        self.remove_operator(s, j);
    }
}

// 未找到目标时不消耗技力和冷却。一次攻击内所有命中共享浮游单元的叠层。
#[derive(Clone)]
struct Attack {
    base_attack_time: f32,
    op: usize,
    speed: f32,
    index: usize,
    mask: Mask,
    near: Option<(Mask, f32)>,
    near_all: bool,
    near_hit: bool,
    hit_air: bool,
    hit_blocked: bool,
    hit_primary: bool,
    power: i32,
    panel: i32,
    radius: f32,
    air: bool,
    afterimage_prob: f32,
    shocks: Vec<(usize, Hp)>,
    element_hits: Vec<(usize, Hp)>,
    status_hits: Vec<usize>,
    sluggish: u32,
    stun: u32,
    bind: u32,
    killed: bool,
    all_targets: bool,
    fortress_melee: bool,
    arts_heals: Vec<Hp>,
    ignore_ranged_penalty: bool,
    attack_dp: bool,
    primary: Option<usize>,
    cooldown: u32,
    targets: u8,
    times: i32,
    effect: Effect,
    next_sp: u32,
    drone_target: Option<usize>,
    drone_stacks: u8,
    kill_dp: i32,
    strike_skill: bool,
    heal_below: Option<f32>,
    hit_count: i32,
    skill_heal: i32,
    splash: bool,
    fast: bool,
    weaken: Option<(f32, u32)>,
    tick: u32,
}

impl Unit {
    pub(super) fn attack_panel(
        &self,
        op: &Operator,
        trained: f32,
        branch: f32,
        bonus: f32,
        tick: u32,
    ) -> f32 {
        let attack_bonus = self.attack_bonus
            + self.substitute(op).map_or(0., |d| d.attack)
            + branch
            + self.storage.liberation(op, tick)
            + trained
            + self.infection.map_or(0., |e| e.attack)
            + self.song.attack_ratio;
        op.attack as f32 * (1. + op.talents.attack_ratio(attack_bonus + bonus))
            + self.song.attack as f32
    }
}

impl Attack {
    fn prepare(
        s: &Stage,
        index: usize,
        u: &Unit,
        op: &Operator,
        tick: u32,
        allow_strike: bool,
    ) -> Result<Self> {
        let (trained, speed) = u.training(op, tick);
        let branch = u.battle_bonus(op);
        let speed = speed
            + u.storage.speed(op)
            + branch.speed
            + s.board.tiles[u.pick.cell as usize]
                .terrain
                .gazebo
                .map_or(0., |g| g.speed);
        let panel_at = |bonus| u.attack_panel(op, trained, branch.attack, bonus, tick);
        let mut power = panel_at(0.).round() as i32;
        let mut panel = power;
        let mut radius = 1.;
        let doll = u.substitute(op);
        let mut air = doll.map_or(op.air, |d| d.air);
        let mut afterimage_prob = op.traits.afterimage.map_or(0., |m| m.prob);
        let fast = op.traits.speed_above_half != 0. && u.hp.times(2) > u.max_hp;
        let slow = u.slows.iter().map(|(_, d)| *d).fold(0f32, f32::min)
            - if u.chill.cold_until > tick { 30. } else { 0. };
        let bonus_speed = op.attack_speed
            + speed
            + slow
            + u.infection.map_or(0., |e| e.speed)
            + if fast { op.traits.speed_above_half } else { 0. };
        let scaled_speed = |bonus: f32| (bonus_speed + bonus) * (1. + u.frost_speed_ratio);
        let attack_speed = scaled_speed(0.);
        let mut cooldown = if fast
            || slow != 0.
            || speed != 0.
            || u.infection.is_some()
            || u.frost_speed_ratio != 0.
        {
            crate::roster::period(op.base_attack_time, attack_speed.max(20.))?
        } else {
            op.interval
        };
        let mut actual_speed = attack_speed;
        let mut base_attack_time = op.base_attack_time;
        let mut targets = op.hits;
        let mut times = i32::from(op.traits.hits);
        let mut next_sp = u.sp;
        let mut effect = if let Some(d) = doll {
            d.effect
        } else if op.kind == "artsprotector" && tick < u.until {
            Effect::Arts
        } else {
            op.effect
        };
        let mut skill_dp = 0;
        let mut skill_heal = 0;
        let mut all_targets =
            op.traits.all_targets || (op.traits.specialty.shelter.is_some() && tick < u.until);
        let mut ignore_ranged_penalty = false;
        let mut strike_skill = false;
        let mut heal_below = None;
        let mut mask = u.mask;
        let mut sluggish = op.traits.sluggish;
        let mut stun = 0;
        match op.skill {
            Some(Skill::Window {
                attack: bonus,
                speed,
                targets: limit,
                times: multi,
                effect: override_effect,
                attack_time,
                attack_scale,
                shadow,
                all_targets: all,
                can_hit_air,
                ignore_ranged_penalty: ignore,
                dp_per_attack,
                attacks_by_block,
                sluggish: slow,
                ..
            }) if tick < u.until => {
                all_targets |= all;
                air |= can_hit_air;
                ignore_ranged_penalty = ignore;
                skill_dp = dp_per_attack;
                sluggish = sluggish.max(slow);
                panel = panel_at(bonus).round() as i32;
                if let Some(cast) = shadow {
                    radius = cast.radius;
                    air = true;
                    afterimage_prob = cast.prob;
                }
                power = (panel_at(bonus) * attack_scale).round() as i32;
                targets = if attacks_by_block {
                    u.block.max(1)
                } else {
                    limit.unwrap_or(targets)
                };
                times = multi.map_or(times, i32::from);
                effect = override_effect.unwrap_or(effect);
                if effect == Effect::Heal && op.kind == "blessing" {
                    power = (power as f32 * op.traits.skill_heal_scale).round() as i32;
                }
                actual_speed = scaled_speed(speed);
                base_attack_time += attack_time;
                cooldown = crate::roster::period(base_attack_time, actual_speed.max(20.))?;
            }
            Some(Skill::Toggle {
                attack,
                speed,
                attacks_by_block,
                ..
            }) if u.toggle => {
                power = panel_at(attack).round() as i32;
                actual_speed = scaled_speed(speed);
                cooldown = crate::roster::period(op.base_attack_time, actual_speed.max(20.))?;
                if attacks_by_block {
                    targets = u.block.max(1);
                }
            }
            Some(Skill::Strike {
                scale,
                required,
                times: n,
                targets: q,
                dp,
                self_heal_ratio,
                ref range,
                all_targets: all,
                heal_below: threshold,
                self_heal,
                effect: override_effect,
                time_charge,
                charge_frames,
                sluggish: slow,
                stun: stun_time,
                ..
            }) if allow_strike && u.sp >= if time_charge { charge_frames } else { required } => {
                strike_skill = true;
                if let Some(offsets) = range {
                    mask = s.board.mask(u.pick.cell, u.pick.dir, offsets);
                }
                heal_below = threshold;
                all_targets |= all;
                effect = override_effect.unwrap_or(effect);
                sluggish = sluggish.max(slow);
                stun = stun_time;
                power = (power as f32 * scale).round() as i32;
                targets = targets.max(q);
                times = i32::from(n);
                next_sp -= if time_charge { charge_frames } else { required };
                skill_dp = dp;
                skill_heal =
                    self_heal.saturating_add((u.max_hp as f32 * self_heal_ratio).round() as i32);
            }
            Some(Skill::Strike {
                time_charge: false,
                hurt_charge: false,
                required,
                max_charges,
                ..
            }) if allow_strike => {
                next_sp = (next_sp + 1).min(required.saturating_mul(u32::from(max_charges)))
            }
            _ => {}
        }
        Ok(Self {
            op: u.pick.op,
            speed: actual_speed.clamp(20., 600.),
            base_attack_time,
            index,
            mask,
            heal_below,
            near: u.near,
            near_all: tick < u.until
                && matches!(op.skill, Some(Skill::Window { near_all: true, .. })),
            near_hit: false,
            hit_air: false,
            hit_blocked: false,
            hit_primary: false,
            panel,
            radius,
            air,
            afterimage_prob,
            shocks: Vec::new(),
            element_hits: Vec::new(),
            status_hits: Vec::new(),
            all_targets,
            fortress_melee: op.traits.specialty.fortress_melee && u.used > 0,
            arts_heals: Vec::new(),
            ignore_ranged_penalty,
            sluggish,
            stun,
            bind: op
                .traits
                .hunter
                .and_then(|spec| spec.window)
                .filter(|_| tick < u.until)
                .map_or(0, |w| w.bind),
            killed: false,
            attack_dp: skill_dp != 0,
            primary: None,
            power,
            cooldown,
            targets,
            times,
            effect,
            next_sp,
            drone_target: u.drone_target,
            drone_stacks: u.drone_stacks,
            kill_dp: skill_dp,
            hit_count: 0,
            skill_heal,
            splash: false,
            fast,
            weaken: None,
            tick,
            strike_skill,
        })
    }

    fn recovery(&self, op: &Operator) -> i32 {
        let triggers = if op.kind == "reaper" {
            self.hit_count.min(i32::from(op.block))
        } else {
            self.hit_count
        };
        self.skill_heal
            .saturating_add(op.traits.self_heal.saturating_mul(triggers))
    }

    fn heal(&self, s: &Stage, units: &mut [Unit], idx: usize, journal: &mut Journal) {
        let op = &s.ops[self.op];
        let origin = units[self.index].pick.cell;
        let v = &mut units[idx];
        let scale = if s.board.distance2(v.pick.cell, origin) > 4 {
            op.traits.distant_heal
        } else {
            1.
        };
        let before = v.hp;
        v.hp = v.hp.heal(
            Hp::from(self.power).scaled(scale).times(self.times),
            v.max_hp,
        );
        record!(*journal,"kind":"heal","unit":format!("a:{}",self.index),"target":format!("a:{idx}"),"amount":v.hp-before,"hp":v.hp);
        if let Some(talent) = op.traits.healing_over_time {
            v.add_healing(self.index, talent, self.power, self.tick);
        }
    }

    fn next_target(
        &self,
        s: &Stage,
        world: &World,
        picked: &[Mark],
        b: &Budget,
    ) -> Result<Option<Mark>> {
        let op = &s.ops[self.op];
        let mut best = None;
        let air_only = world.units[self.index].blocks_air(s);
        if !air_only && !self.fortress_melee {
            for (&cell, &hp) in &world.barriers {
                if hp <= 0 || !self.mask.has(cell) || picked.contains(&Mark::Barrier(cell)) {
                    continue;
                }
                let d = &s.rules.roadblocks[&cell];
                let priority = if op.kind == "longrange" {
                    i64::from(d.defense)
                } else {
                    0
                };
                let key = (
                    NEVER,
                    op.air_first,
                    priority,
                    Reverse(d.taunt),
                    i64::MAX,
                    usize::from(cell),
                    Mark::Barrier(cell),
                );
                if best.is_none_or(|prev| key < prev) {
                    best = Some(key);
                }
            }
        }
        for (i, e) in world.active.iter().enumerate() {
            if i != 0 && i & 255 == 0 && b.should_stop() {
                bail!("interrupted")
            }
            if !e.targetable(s, self.tick)
                || air_only && !e.air(s)
                || picked.contains(&Mark::Unit(e.spawn.ordinal))
            {
                continue;
            }
            if self.fortress_melee && e.blocked != Some(self.index) {
                continue;
            }
            if e.blocked != Some(self.index)
                && (!e.in_range(s, &self.mask) || e.air(s) && !self.air)
            {
                continue;
            }
            let def = &s.enemies[e.spawn.enemy];
            let priority = match op.kind.as_str() {
                "longrange" => i64::from(e.defense(s)),
                "siegesniper" => -i64::from(def.mass),
                _ => 0,
            };
            let key = (
                if e.blocked == Some(self.index) {
                    e.blocked_at
                } else {
                    NEVER
                },
                op.air_first && !e.air(s),
                priority,
                Reverse(def.taunt),
                e.distance_priority(s),
                i,
                Mark::Unit(e.spawn.ordinal),
            );
            if best.is_none_or(|old| key < old) {
                best = Some(key)
            }
        }
        Ok(best.map(|key| key.6))
    }

    fn proc(&mut self, op: &Operator, rng: &mut effects::Chance, enemy: Mark) -> Result<()> {
        if let Some(p) = &op.traits.strike_proc
            && (p.prob >= 1. - 1e-5 || rng.check("attack_proc", self.index, enemy, p.prob)?)
        {
            self.power = (self.power as f32 * p.scale).round() as i32;
            if p.duration > 0 && p.enemy_attack != 0. {
                self.weaken = Some((p.enemy_attack, p.duration));
            }
        }
        Ok(())
    }

    fn impact(&mut self, s: &Stage, idx: usize, w: &mut World) -> Result<()> {
        let op = &s.ops[self.op];
        if op.aoe && !self.all_targets && !self.fortress_melee {
            let center = w.active[idx].position;
            for other in 0..w.active.len() {
                let e = &w.active[other];
                if other == idx
                    || (e.targetable(s, self.tick)
                        && e.overlaps(s, center, self.radius)
                        && (!e.air(s) || self.air))
                {
                    let scale = if other == idx {
                        1.
                    } else {
                        self.splash = true;
                        op.traits.splash_scale.unwrap_or(1.)
                    };
                    self.hit(s, w, other, scale, other == idx)?;
                }
            }
        } else {
            self.hit(s, w, idx, 1., !self.all_targets)?;
        }
        Ok(())
    }

    fn scaled_power(
        &mut self,
        op: &Operator,
        cell: u16,
        air: bool,
        blocked: bool,
        blocked_here: bool,
        area_scale: f32,
        primary: bool,
    ) -> i32 {
        let scale = if blocked_here || self.ignore_ranged_penalty {
            1.
        } else {
            op.traits.non_blocked
        };
        let near = if let Some((mask, ratio)) = self.near
            && (self.near_all || mask.has(cell))
        {
            self.near_hit = true;
            ratio
        } else {
            1.
        };
        let mut scaled = self.power as f32 * scale * area_scale * near;
        if let Some(hunter) = op.traits.hunter {
            scaled *= hunter.scale;
        }
        if air && op.traits.air_damage != 1. {
            self.hit_air = true;
            scaled *= op.traits.air_damage;
        }
        if blocked && op.traits.blocked_damage != 1. {
            self.hit_blocked = true;
            scaled *= op.traits.blocked_damage;
        }
        if primary && op.traits.primary_damage != 1. {
            self.hit_primary = true;
            (scaled * op.traits.primary_damage).round() as i32
        } else {
            scaled.round() as i32
        }
    }

    fn hit(
        &mut self,
        s: &Stage,
        w: &mut World,
        index: usize,
        area_scale: f32,
        primary: bool,
    ) -> Result<()> {
        let units = &w.units;
        let e = &mut w.active[index];
        let journal = &mut w.journal;
        let op = &s.ops[self.op];
        let effect = self.effect;
        let d = e.stats;
        let attempts = self.times + i32::from(op.traits.drone.is_some());
        let mut first = 0;
        while first < attempts
            && !e.accepts_hit(
                s,
                self.tick,
                self.index,
                effect,
                &mut w.rng,
                &mut w.triggered,
                journal,
            )?
        {
            first += 1;
        }
        if first >= attempts {
            return Ok(());
        }
        if primary {
            self.primary = Some(e.spawn.ordinal);
            if op.traits.afterimage.is_some() {
                e.marked_by = Some(self.index);
                record!(*journal,"kind":"afterimage","unit":format!("a:{}",self.index),"target":format!("e:{}",e.spawn.ordinal));
            }
        }
        e.debuff(op, self.index, self.tick, journal);
        if let Some((duration, scale)) = op.traits.deploy.arts_fragile {
            let until = self.tick.saturating_add(duration);
            e.weaken_damage(talents::Weakness {
                source: self.index,
                arts: true,
                until,
                scale,
            });
            record!(*journal,"kind":"arts_fragile","unit":format!("a:{}",self.index),"target":format!("e:{}",e.spawn.ordinal),"scale":scale,"until":until);
        }
        if let Some((delta, duration)) = self.weaken
            && (e.weakened_until <= self.tick || delta <= e.attack_delta)
        {
            let until = self.tick.saturating_add(duration);
            e.attack_delta = delta;
            e.weakened_until = until;
            record!(*journal,"kind":"attack_modifier","unit":format!("e:{}",e.spawn.ordinal),"delta":delta,"until":until);
        }
        let air = e.air(s);
        let tile = &s.board.tiles[units[self.index].pick.cell as usize];
        let tile_scale = tile
            .terrain
            .gazebo
            .filter(|_| air)
            .map_or(1., |g| g.air_scale);
        let power = self.scaled_power(
            op,
            e.cell(s),
            air,
            e.blocked(),
            e.blocked == Some(self.index),
            area_scale * tile_scale,
            primary,
        );
        let defense = e.defense(s).saturating_sub(op.traits.defense_penetration);
        let hit = |power| {
            let raw = if effect == Effect::Arts {
                e.arts_damage(s, power)
            } else {
                damage(power, defense, d.res, effect)
            };
            let floor = Hp::from(power).scaled(op.traits.deploy.minimum_damage);
            e.incoming(
                s,
                units[self.index].pick.cell,
                units,
                self.tick,
                effect,
                if effect == Effect::Physical && op.traits.physical_dealt != 1. {
                    raw.max(floor).scaled(op.traits.physical_dealt)
                } else {
                    raw.max(floor)
                },
            )
        };
        let single = hit(power);
        let mut drone_hit = Hp::ZERO;
        if op.traits.aftershock > 0. {
            let extra = (power as f32 * op.traits.aftershock).round() as i32;
            self.shocks
                .push((index, damage(extra, defense, d.res, effect)));
        }
        if let Some(drone) = op.traits.drone {
            if self.drone_target != Some(e.spawn.ordinal) {
                self.drone_target = Some(e.spawn.ordinal);
                self.drone_stacks = 0;
            }
            let factor = (drone.initial + f32::from(self.drone_stacks) * drone.step).min(drone.max);
            let extra = (power as f32 * factor).round() as i32;
            drone_hit = hit(extra);
            self.drone_stacks = self.drone_stacks.saturating_add(1).min(drone.stacks);
        }
        let (value, hits) = if s.enemies[e.spawn.enemy].abilities.evade.is_some() {
            let mut total = Hp::ZERO;
            let mut hits = 0;
            for i in first..attempts {
                if e.hp <= 0 {
                    break;
                }
                if i != first
                    && !e.accepts_hit(
                        s,
                        self.tick,
                        self.index,
                        effect,
                        &mut w.rng,
                        &mut w.triggered,
                        journal,
                    )?
                {
                    continue;
                }
                let amount = if i < self.times {
                    hits += 1;
                    single
                } else {
                    drone_hit
                };
                total = total.plus(amount);
                e.lose_hp(s, amount);
            }
            (total, hits)
        } else {
            let value = single.times(self.times).plus(drone_hit);
            e.lose_hp(s, value);
            (value, self.times)
        };
        self.hit_count = self.hit_count.saturating_add(hits);
        if e.hp == 0 && !e.has_next_phase(s) {
            self.killed = true;
            self.kill_dp += op.traits.kill_dp
        }
        if op.traits.specialty.arts_heal_ratio > 0. {
            self.arts_heals
                .push(value.scaled(op.traits.specialty.arts_heal_ratio));
        }
        if self.stun > 0 || self.sluggish > 0 || self.bind > 0 {
            self.status_hits.push(index);
        }
        if e.hp > 0
            && (effect == Effect::Arts && op.traits.necrosis_ratio > 0.
                || op.traits.deploy.element_aura.is_some())
        {
            self.element_hits.push((index, value));
        }
        record!(*journal,"kind":"hit","unit":format!("a:{}",self.index),"target":format!("e:{}",e.spawn.ordinal),"effect":self.effect,"amount":value,"hits":hits,"strike":self.strike_skill,"hp":e.hp);
        Ok(())
    }
}
