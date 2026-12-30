use super::*;
use crate::roster::ChargeKind;
use frames::Flag;

impl Unit {
    fn window_mask(&self, s: &Stage) -> Mask {
        let op = &s.ops[self.pick.op];
        let Some(Skill::Window {
            ref range,
            forward_extend,
            ..
        }) = op.skill
        else {
            return self.mask;
        };
        let offsets = range.as_ref().unwrap_or(&op.range);
        let mut mask = s.board.mask(self.pick.cell, self.pick.dir, offsets);
        if forward_extend != 0 {
            let (row, col) = s.board.rc(self.pick.cell);
            for &(dr, dc) in offsets {
                if offsets.iter().any(|&(r, c)| r == dr && c > dc) {
                    continue;
                }
                for d in 1..=forward_extend {
                    let (r, c) = self.pick.dir.rotate(dr, dc + i16::from(d));
                    if let Some(cell) = s.board.cell(row + r, col + c) {
                        mask.add(cell);
                    }
                }
            }
        }
        mask
    }
}

impl World {
    pub(super) fn start_skill_motion(&mut self, s: &Stage, i: usize) {
        self.interrupt_windup(i, "skill");
        let u = &mut self.units[i];
        if let Some(t) = s.timings[u.pick.op].skill_start {
            u.ready = u
                .ready
                .max(self.tick.saturating_add((t * FPS as f32).round() as u32));
        }
    }
    pub(super) fn gain_charge(&mut self, s: &Stage, i: usize, hurt: bool) {
        let u = &mut self.units[i];
        if u.hp <= 0 || u.doll.is_some() || self.tick < u.until {
            return;
        }
        let op = &s.ops[u.pick.op];
        let (limit, window) = match op.skill {
            Some(Skill::Window {
                charge_kind: Some(kind),
                ..
            }) if hurt == matches!(kind, ChargeKind::Hurt { .. }) => (kind.counts().1, true),
            Some(Skill::Strike {
                hurt_charge: true,
                required,
                max_charges,
                ..
            }) if hurt => (required.saturating_mul(u32::from(max_charges)), false),
            _ => return,
        };
        if u.sp >= limit {
            return;
        }
        u.sp += 1;
        if window && u.sp == limit {
            u.skill_ready = self.tick;
        }
        self.triggered.add(if hurt {
            Flag::HurtCharge
        } else {
            Flag::AttackCharge
        });
        record!(self.journal,"kind":"gain_sp","unit":format!("a:{i}"),"sp":u.sp,"source":if hurt{"hurt"}else{"attack"});
    }

    pub(super) fn recalculate_block(&mut self, s: &Stage, i: usize) {
        let flying = self.flying_guard(s, i).0;
        if flying != 0 {
            self.triggered.add(Flag::GuardFlying);
        }
        let u = &mut self.units[i];
        let op = &s.ops[u.pick.op];
        let (zero, bonus) = match op.skill {
            Some(Skill::Window {
                block, zero_block, ..
            }) if self.tick < u.until => (zero_block, block),
            Some(Skill::Toggle { block, .. }) if u.toggle => (false, block),
            _ => (false, 0),
        };
        let value =
            i16::from(op.block) + i16::from(bonus) + i16::from(u.song.block) + i16::from(flying);
        u.block = if u.doll.is_some()
            || zero
            || (op.traits.specialty.liberation.is_some() && self.tick >= u.until)
        {
            0
        } else {
            value.clamp(0, 255) as u8
        };
        self.update_blocking(s, i);
    }

    fn window_bonuses(&mut self, s: &Stage, i: usize) {
        let u = &mut self.units[i];
        let op = &s.ops[u.pick.op];
        let Some(Skill::Window {
            hp,
            regen_ratio,
            block,
            zero_block,
            ..
        }) = op.skill
        else {
            return;
        };
        if block != 0 || zero_block || op.traits.specialty.liberation.is_some() {
            self.triggered.add(Flag::SkillBlock);
            self.recalculate_block(s, i);
        }
        if hp != 0.
            || regen_ratio != 0.
            || op.traits.deploy.idle_regen != 0.
            || op.traits.deploy.idle_hp != 0.
        {
            self.triggered.add(Flag::SkillHealth);
            self.refresh_bonuses(s, i);
        }
        if op.traits.health_aura.is_some() {
            self.refresh_health_auras(s);
        }
        if op.traits.flying_guard.is_some() {
            self.refresh_flying_guard(s);
        }
        if op.traits.bard.is_some() {
            self.refresh_bards(s);
        }
    }

    pub(super) fn start_window(&mut self, s: &Stage, i: usize) {
        self.start_skill_motion(s, i);
        let u = &mut self.units[i];
        let op = &s.ops[u.pick.op];
        let Some(Skill::Window {
            charge,
            on_deploy,
            charge_kind,
            duration,
            dp,
            camouflage,
            ammo,
            shadow,
            automatic,
            ..
        }) = op.skill
        else {
            unreachable!()
        };
        let end = self.tick.saturating_add(duration);
        u.until = if duration == 0 { 0 } else { end };
        u.skill_ready = if on_deploy || charge_kind.is_some() {
            NEVER
        } else {
            end.saturating_add(charge)
        };
        if charge_kind.is_some() {
            u.sp = 0;
        }
        u.ammo = ammo;
        if let (Some(m), Some(spec)) = (&mut u.magazine, op.traits.hunter) {
            m.start(spec);
        }
        if duration > 0 {
            if op.traits.specialty.liberation.is_some() {
                u.storage.start(self.tick);
            }
            u.mask = u.window_mask(s);
        }
        if camouflage {
            self.triggered.add(Flag::Camouflage);
        }
        self.triggered.add(Flag::Window);
        if automatic {
            self.triggered.add(Flag::SkillAutomatic);
        }
        if ammo.is_some() {
            self.triggered.add(Flag::Ammo);
        }
        record!(self.journal,"kind":"skill","unit":format!("a:{i}"),"automatic":automatic,"until":(u.until!=NEVER).then_some(u.until),"next":(u.skill_ready!=NEVER).then_some(u.skill_ready),"ammo":ammo,"dp":dp);
        self.grant(dp);
        if duration > 0 {
            self.window_bonuses(s, i);
        }
        if let (Some(cast), Some(stats)) = (shadow, &op.traits.shadow) {
            self.summon_shadows(s, i, stats, cast.count, cast.first_sp);
        }
    }

    fn stop_window(&mut self, s: &Stage, i: usize, reason: &str) {
        self.interrupt_windup(i, "skill_end");
        let u = &mut self.units[i];
        let op = &s.ops[u.pick.op];
        let Some(Skill::Window {
            charge,
            charge_kind,
            on_deploy,
            ..
        }) = op.skill
        else {
            unreachable!()
        };
        u.mask = s.board.mask(u.pick.cell, u.pick.dir, &op.range);
        u.skill_ready = if on_deploy || charge_kind.is_some() {
            NEVER
        } else {
            self.tick.saturating_add(charge)
        };
        if op.traits.specialty.liberation.is_some() {
            u.storage.reset(self.tick);
        }
        if let (Some(m), Some(spec)) = (&mut u.magazine, op.traits.hunter) {
            let gain = m.finish(spec);
            if gain > 0 {
                self.triggered.add(Flag::HunterRefund);
                u.skill_ready = u.skill_ready.saturating_sub(gain).max(self.tick);
                record!(self.journal,"kind":"hunter_refund","unit":format!("a:{i}"),"sp":gain/FPS,"next":u.skill_ready);
            }
        }
        u.until = 0;
        u.ammo = None;
        record!(self.journal,"kind":"skill_end","unit":format!("a:{i}"),"reason":reason,"next":u.skill_ready);
        self.window_bonuses(s, i);
    }

    pub(super) fn skill_cycles(&mut self, s: &Stage) {
        for i in 0..self.units.len() {
            let u = &self.units[i];
            if u.hp == 0 || u.doll.is_some() {
                continue;
            }
            let op = &s.ops[u.pick.op];
            if op.kind == "duelist" && u.used == 0 && u.until == 0 {
                self.triggered.add(Flag::BlockCharge);
                if matches!(
                    op.skill,
                    Some(Skill::Strike {
                        time_charge: true,
                        ..
                    })
                ) {
                    continue;
                }
                let initially_full = matches!(
                    op.skill,
                    Some(
                        Skill::Window { first: 0, .. }
                            | Skill::SelfHeal { first: 0, .. }
                            | Skill::Toggle { first: 0, .. }
                    )
                ) && u.skill_ready == u.deployed + 1;
                if !initially_full && u.skill_ready >= self.tick {
                    self.units[i].skill_ready = u.skill_ready.saturating_add(1);
                    continue;
                }
            }
            if let Some(Skill::Strike {
                time_charge: true,
                charge_frames,
                max_charges,
                ..
            }) = op.skill
            {
                let limit = charge_frames.saturating_mul(u32::from(max_charges));
                if u.sp < limit && !u.pollution_hold() {
                    let sp = u.sp + 1;
                    self.units[i].sp = sp;
                    self.triggered.add(Flag::TimeCharge);
                    if sp.is_multiple_of(charge_frames) {
                        record!(self.journal,"kind":"charge","unit":format!("a:{i}"),"charges":sp/charge_frames);
                    }
                }
                continue;
            }
            if u.until > 0
                && let Some(Skill::Window {
                    periodic_dp: Some((points, seconds)),
                    duration,
                    ..
                }) = op.skill
            {
                let elapsed = duration.saturating_sub(u.until.saturating_sub(self.tick));
                let count = |t: u32| {
                    (((t as f64 + 0.5) / (f64::from(seconds) * f64::from(FPS))).floor() as u32)
                        .min(points)
                };
                let due = if self.tick == u.until {
                    points
                } else {
                    count(elapsed)
                };
                let amount = due.saturating_sub(count(elapsed.saturating_sub(1)));
                if amount > 0 {
                    self.grant(amount as i32);
                    self.triggered.add(Flag::PeriodicDp);
                    record!(self.journal,"kind":"periodic_dp","unit":format!("a:{i}"),"amount":amount,"dp":self.dp);
                }
            }
            let u = &self.units[i];
            if u.until > 0 && u.until == self.tick {
                self.stop_window(s, i, "duration");
            } else if u.skill_ready <= self.tick
                && u.chill.frozen_until <= self.tick
                && matches!(
                    s.ops[u.pick.op].skill,
                    Some(Skill::Window {
                        automatic: true,
                        ..
                    })
                )
            {
                self.start_window(s, i);
            }
        }
    }

    pub(super) fn consume_ammo(&mut self, s: &Stage, i: usize) {
        let Some(Skill::Window { ammo_cost, .. }) = s.ops[self.units[i].pick.op].skill else {
            return;
        };
        if let Some(n) = self.units[i].ammo.as_mut() {
            *n = n.saturating_sub(u32::from(ammo_cost));
            record!(self.journal,"kind":"ammo","unit":format!("a:{i}"),"left":*n);
            if *n == 0 {
                self.stop_window(s, i, "empty");
            }
        }
    }

    pub(super) fn use_skill(&mut self, s: &Stage, i: usize) -> Result<()> {
        let u = &self.units[i];
        let op = &s.ops[u.pick.op];
        ensure!(
            matches!(
                op.skill,
                Some(
                    Skill::Window {
                        automatic: false,
                        ..
                    } | Skill::Toggle { .. }
                        | Skill::SelfHeal { .. }
                )
            ),
            "not_manual_skill"
        );
        let stop =
            self.tick < u.until && matches!(op.skill, Some(Skill::Window { can_stop: true, .. }));
        ensure!(
            u.hp > 0
                && u.doll.is_none()
                && (stop || (self.tick >= u.chill.frozen_until && self.tick >= u.skill_ready))
                && u.deployed < self.tick,
            "skill_not_ready"
        );
        ensure!(
            self.activations.len() < MAX_ACTIVATIONS,
            "too_many_activations"
        );
        if stop {
            self.triggered.add(Flag::StopSkill);
            self.stop_window(s, i, "manual");
        } else if matches!(op.skill, Some(Skill::Window { .. })) {
            self.start_window(s, i);
        } else if let Some(Skill::SelfHeal { ratio, charge, .. }) = op.skill {
            let u = &mut self.units[i];
            let before = u.hp;
            u.hp = u.hp.heal(Hp::from(u.max_hp).scaled(ratio), u.max_hp);
            u.skill_ready = self.tick.saturating_add(charge);
            self.triggered.add(Flag::HealSkill);
            record!(self.journal,"kind":"skill_self_heal","unit":format!("a:{i}"),"next":u.skill_ready,"amount":u.hp-before,"hp":u.hp);
        } else {
            self.toggle(s, i)?;
        }
        self.activations.push(Activation {
            tick: self.tick,
            operator: op.predefined_key.as_ref().unwrap_or(&op.member.id).clone(),
        });
        Ok(())
    }

    pub(super) fn activate(&mut self, s: &Stage, tactics: Tactics) -> Result<()> {
        for (i, u) in self.units.iter().enumerate() {
            if u.hp <= 0 || u.doll.is_some() || u.toggle || u.chill.frozen_until > self.tick {
                continue;
            }
            let op = &s.ops[u.pick.op];
            if self.tick < u.skill_ready.saturating_add(tactics.skill_delay) {
                if tactics.stop_when_idle
                    && self.tick < u.until
                    && matches!(
                        op.skill,
                        Some(Skill::Window {
                            can_stop: true,
                            automatic: false,
                            ammo: Some(_),
                            ..
                        })
                    )
                    && !self
                        .active
                        .iter()
                        .any(|e| e.targetable(s, self.tick) && e.in_range(s, &u.mask))
                {
                    return self.use_skill(s, i);
                }
                continue;
            }
            if matches!(
                op.skill,
                Some(Skill::Window {
                    automatic: true,
                    ..
                })
            ) {
                continue;
            }
            let mask = u.window_mask(s);
            let should = if op.traits.bard.is_some() {
                self.units
                    .iter()
                    .enumerate()
                    .any(|(j, v)| j != i && v.hp > 0 && mask.has(v.pick.cell))
            } else if matches!(
                op.skill,
                Some(Skill::Toggle { .. })
                    | Some(
                        Skill::Window { dp: 1.., .. }
                            | Skill::Window {
                                periodic_dp: Some(_),
                                ..
                            }
                    )
            ) {
                true
            } else if let Some(Skill::SelfHeal { ratio, .. }) = op.skill {
                u.hp < u.max_hp
                    && (u.hp.times(2) <= u.max_hp
                        || Hp::from(u.max_hp) - u.hp >= Hp::from(u.max_hp).scaled(ratio))
            } else if op.effect == Effect::Heal
                || matches!(
                    op.skill,
                    Some(Skill::Window {
                        effect: Some(Effect::Heal),
                        ..
                    })
                )
            {
                self.units.iter().any(|v| {
                    v.hp > 0
                        && v.hp < v.max_hp
                        && !s.ops[v.pick.op].traits.unhealable
                        && mask.has(v.pick.cell)
                })
            } else {
                let can_hit_air = op.air
                    || matches!(
                        op.skill,
                        Some(Skill::Window {
                            can_hit_air: true,
                            ..
                        })
                    )
                    || matches!(
                        op.skill,
                        Some(Skill::Window {
                            shadow: Some(_),
                            ..
                        })
                    );
                u.used > 0
                    || self
                        .active
                        .iter()
                        .filter(|e| {
                            e.targetable(s, self.tick)
                                && e.in_range(s, &mask)
                                && (can_hit_air || !e.air(s))
                        })
                        .nth(usize::from(tactics.extra_targets))
                        .is_some()
            };
            if should {
                return self.use_skill(s, i);
            }
        }
        Ok(())
    }
}
