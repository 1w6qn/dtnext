use super::*;
use crate::rng::{BattleRng, Sample};
use frames::Flag;

pub(super) fn recovery_rate(hp: i32, ratio: f32) -> i64 {
    i64::from(hp).saturating_mul(health::fixed(ratio))
}

#[derive(Clone)]
pub(super) struct Chance {
    rng: Option<BattleRng>,
    map_rng: Option<BattleRng>,
    pub map_count: u32,
    pub count: u32,
    pub digest: u64,
    pub log: Option<Vec<serde_json::Value>>,
}

impl Chance {
    pub(super) fn shadow_sp(&mut self, unit: usize, min: u32, max: u32) -> Result<u32> {
        let bound = u64::from(max - min);
        if bound == 1 {
            return Ok(min);
        }
        let sample = self
            .rng
            .as_mut()
            .context("召唤物随机回技力需要 --battle-seed")?
            .sample();
        let roll = sample.index(bound);
        self.digest = (self.digest.rotate_left(11)
            ^ u64::from(sample.0).rotate_left(33)
            ^ roll
            ^ ((unit as u64) << 48)
            ^ (bound << 24))
            .wrapping_mul(0x100_0000_01b3);
        let sp = min + roll as u32;
        record!(self.log,"kind":"shadow_sp","unit":format!("t:{unit}"),"sample":sample,"index":self.count,"bound":bound,"roll":roll,"sp":sp);
        self.count += 1;
        Ok(sp)
    }

    pub(super) fn choose_enemy(
        &mut self,
        kind: &str,
        source: usize,
        targets: &[usize],
        active: &[Target],
    ) -> Result<usize> {
        if targets.len() == 1 {
            return Ok(0);
        }
        let bound = targets.len() as u64;
        let sample = self
            .rng
            .as_mut()
            .context("随机转移伤害需要 --battle-seed")?
            .sample();
        let roll = sample.index(bound);
        let target = active[targets[roll as usize]].spawn.ordinal;
        self.digest = (self.digest.rotate_left(11)
            ^ u64::from(sample.0).rotate_left(33)
            ^ roll
            ^ ((source as u64) << 48)
            ^ (target as u64) << 24)
            .wrapping_mul(0x100_0000_01b3);
        record!(self.log,"kind":kind,"unit":format!("a:{source}"),"target":format!("e:{target}"),"sample":sample,"index":self.count,"bound":bound,"roll":roll);
        self.count += 1;
        Ok(roll as usize)
    }

    pub fn new(s: &Stage) -> Self {
        let mut digest = 0u64;
        for item in &s.draws {
            digest = digest.rotate_left(17)
                ^ u64::from(item.sample)
                ^ item.roll
                ^ item.bound.rotate_left(32)
                ^ item.action.map_or(u64::MAX, |n| n as u64);
        }
        Self {
            rng: s.battle_rng.clone(),
            map_rng: s.map_seed.map(BattleRng::new),
            map_count: 0,
            count: s.draws.len() as u32,
            digest,
            log: None,
        }
    }

    pub(super) fn choose_ally(&mut self, source: usize, choices: &[usize]) -> Result<usize> {
        let limit = choices.len();
        let sample = self
            .rng
            .as_mut()
            .context("随机增益需要 --battle-seed")?
            .sample();
        let roll = sample.index(limit as u64) as usize;
        self.digest = (self.digest.rotate_left(11)
            ^ u64::from(sample.0).rotate_left(33)
            ^ roll as u64
            ^ ((source as u64) << 48)
            ^ (choices[roll] as u64) << 24)
            .wrapping_mul(0x100_0000_01b3);
        record!(self.log,"kind":"random_aura_target","sample":sample,"index":self.count,"unit":format!("a:{source}"),"target":format!("a:{}",choices[roll]),"bound":limit,"roll":roll);
        self.count += 1;
        Ok(roll)
    }

    pub(super) fn vent_delay(&mut self, cell: u16, min: u32, max: u32) -> Result<u32> {
        if min == max {
            return Ok(min);
        }
        let bound = u64::from(max - min) + 1;
        let sample = self
            .rng
            .as_mut()
            .context("随机热泵间隔需要 --battle-seed")?
            .sample();
        let roll = sample.index(bound);
        self.digest = (self.digest.rotate_left(11)
            ^ u64::from(sample.0).rotate_left(33)
            ^ roll
            ^ ((cell as u64) << 48)
            ^ bound << 24)
            .wrapping_mul(0x100_0000_01b3);
        let delay = min + roll as u32;
        record!(self.log,"kind":"vent_interval","sample":sample,"index":self.count,"cell":cell,"bound":bound,"roll":roll,"delay":delay);
        self.count += 1;
        Ok(delay)
    }

    pub(super) fn fragment_delay(&mut self, enemy: usize, limit: f32) -> Result<u32> {
        let sample = self
            .rng
            .as_mut()
            .context("死亡生成的随机延迟需要 --battle-seed")?
            .sample();
        let seconds = limit * sample.value();
        let ticks = (f64::from(seconds) / crate::stage::STEP_SECONDS).ceil() as u32;
        self.digest = (self.digest.rotate_left(11)
            ^ u64::from(sample.0).rotate_left(33)
            ^ u64::from(ticks)
            ^ ((enemy as u64) << 48)
            ^ u64::from(limit.to_bits()))
        .wrapping_mul(0x100_0000_01b3);
        record!(self.log,"kind":"dead_spawn_delay","index":self.count,"enemy":format!("e:{enemy}"),
            "sample":sample,"bound":Sample::BOUND,"roll":sample.0,"seconds":seconds,"ticks":ticks);
        self.count += 1;
        Ok(ticks)
    }

    pub(super) fn seal_tile(&mut self, enemy: usize, choices: &[u16]) -> Result<usize> {
        let limit = choices.len();
        if limit == 1 {
            return Ok(0);
        }
        let sample = self
            .rng
            .as_mut()
            .context("随机封格需要 --battle-seed")?
            .sample();
        let roll = sample.index(limit as u64) as usize;
        self.digest = (self.digest.rotate_left(11)
            ^ u64::from(sample.0).rotate_left(33)
            ^ roll as u64
            ^ ((enemy as u64) << 48)
            ^ (choices[roll] as u64) << 24)
            .wrapping_mul(0x100_0000_01b3);
        record!(self.log,"kind":"random_seal","sample":sample,"index":self.count,"enemy":format!("e:{enemy}"),"cell":choices[roll],"bound":limit,"roll":roll);
        self.count += 1;
        Ok(roll)
    }

    pub fn runtime_scatter(&mut self, enemy: usize, range: Point) -> Point {
        // 动态路线先在构造时抽取起点，随后 Init 仍从零偏移路线取样。
        let offset = self.scatter(enemy, range);
        self.scatter(enemy, Point::default());
        offset
    }

    pub fn scatter(&mut self, enemy: usize, range: Point) -> Point {
        let Some(rng) = self.map_rng.as_mut() else {
            return Point::default();
        };
        let mut sample = |axis: &str, width: f32| {
            // Route.GetSpawnOffset 总会对两个轴各采样一次，即使区间宽度为零。
            let sample = rng.sample();
            let roll = u64::from(sample.0);
            self.digest = (self.digest.rotate_left(11)
                ^ u64::from(sample.0).rotate_left(33)
                ^ roll
                ^ enemy as u64
                ^ (width.to_bits() as u64) << 32)
                .wrapping_mul(0x100_0000_01b3);
            let offset = (width * 2.) * sample.value() - width;
            record!(self.log, "kind":"spawn_offset","stream":"map","stream_index":self.map_count,"sample":sample,"index":self.count,"enemy":format!("e:{enemy}"),"axis":axis,"roll":roll,"bound":Sample::BOUND,"offset":offset);
            self.count += 1;
            self.map_count += 1;
            offset
        };
        Point {
            col: sample("x", range.col),
            row: sample("y", range.row),
        }
    }

    pub fn check(
        &mut self,
        kind: &str,
        unit: impl Into<evade::Source>,
        enemy: impl Into<combat::Mark>,
        prob: f32,
    ) -> Result<bool> {
        let unit = unit.into();
        let enemy = enemy.into();
        const EPSILON: f32 = 1e-5;
        if prob <= EPSILON {
            return Ok(false);
        }
        let threshold = prob + EPSILON;
        let rng = self.rng.as_mut().context("概率机制需要 --battle-seed")?;
        let sample = rng.sample();
        let roll = u64::from(sample.0);
        let success = sample.value() <= threshold;
        self.digest = (self.digest.rotate_left(11)
            ^ u64::from(sample.0).rotate_left(33)
            ^ roll
            ^ (u64::from(threshold.to_bits()) << 24)
            ^ unit.stamp()
            ^ enemy.stamp())
        .wrapping_mul(0x100_0000_01b3);
        record!(self.log,"kind":kind,"sample":sample,"index":self.count,"unit":unit.to_string(),"enemy":enemy.name(false),
            "bound":Sample::BOUND,"roll":roll,"threshold":threshold,"success":success);
        self.count += 1;
        Ok(success)
    }
}

impl World {
    pub(super) fn toggle(&mut self, s: &Stage, index: usize) -> Result<()> {
        if !self.units[index].toggle {
            self.start_skill_motion(s, index);
        } else {
            self.interrupt_windup(index, "toggle_end");
        }
        let u = &mut self.units[index];
        let op = &s.ops[u.pick.op];
        let Some(Skill::Toggle { charge, range, .. }) = &op.skill else {
            bail!("not_toggle_skill");
        };
        u.toggle = !u.toggle;
        u.mask = s.board.mask(
            u.pick.cell,
            u.pick.dir,
            if u.toggle { range } else { &op.range },
        );
        u.skill_ready = self.tick.saturating_add((*charge).max(1));
        self.triggered.add(Flag::Toggle);
        self.recalculate_block(s, index);
        self.refresh_bonuses(s, index);
        self.refresh_health_auras(s);
        let u = &self.units[index];
        record!(self.journal,"kind":"skill","unit":format!("a:{index}"),"enabled":u.toggle,"block":u.block,"next":u.skill_ready);
        Ok(())
    }

    pub(super) fn update_blocking(&mut self, s: &Stage, index: usize) {
        let u = &mut self.units[index];
        // 容量缩小时先释放已不满足门槛的敌人，其余按出场顺序保留。
        for e in &mut self.active {
            if e.blocked == Some(index) && s.enemies[e.spawn.enemy].required_block > u.block {
                e.release(self.tick);
                u.used -= s.enemies[e.spawn.enemy].block;
                record!(self.journal,"kind":"unblock","unit":format!("a:{index}"),"target":format!("e:{}",e.spawn.ordinal));
            }
        }
        for e in self.active.iter_mut().rev() {
            if u.used <= u.block {
                break;
            }
            if e.blocked == Some(index) {
                e.release(self.tick);
                u.used -= s.enemies[e.spawn.enemy].block;
                record!(self.journal,"kind":"unblock","unit":format!("a:{index}"),"target":format!("e:{}",e.spawn.ordinal));
            }
        }
    }

    pub(super) fn device(&mut self, s: &Stage, row: i16, col: i16) -> Result<()> {
        let cell = s
            .board
            .cell(row, col)
            .context("invalid_device_coordinates")?;
        use crate::rules::DeviceEffect;
        let device = s.rules.devices.get(&cell).context("missing_device")?;
        ensure!(!self.used_devices.has(cell), "device_already_used");
        ensure!(self.tick >= device.ready, "device_not_ready");
        ensure!(self.dp >= device.cost, "insufficient_dp");
        if let DeviceEffect::Support { formation } = &device.effect {
            ensure!(!formation.is_empty(), "unbound_support_formation");
            ensure!(
                formation.iter().all(|p| !self
                    .summons
                    .iter()
                    .any(|u| u.hp > 0 && u.cell == p.cell)
                    && !self.reinforcements.tree_cells.contains(&p.cell)
                    && !self.barriers.get(&p.cell).is_some_and(|&hp| hp > 0)),
                "unsupported_support_cell_occupancy"
            );
        }
        self.used_devices.add(cell);
        self.dp -= device.cost;
        record!(self.journal,"kind":"device","unit":format!("d:{cell}"),"key":device.id,"cost":device.cost);
        let (attack, stun, mask) = match &device.effect {
            DeviceEffect::Emp { attack, stun, mask } => (*attack, *stun, mask),
            DeviceEffect::Support { formation } => {
                self.triggered.add(Flag::SupportSignal);
                for &p in formation {
                    // Tile.ClearCharacterIfExists 先清原格。信标光环同时撤走已部署的同名自带干员。
                    let id = &s.ops[p.op].member.id;
                    for index in 0..self.units.len() {
                        let u = &self.units[index];
                        if u.hp > 0 && (u.pick.cell == p.cell || s.ops[u.pick.op].member.id == *id)
                        {
                            record!(self.journal,"kind":"forced_withdraw","unit":format!("a:{index}"),"reason":"support_signal","refund":0);
                            self.remove_operator(s, index);
                        }
                    }
                    if let Some(own) = s.operator_index(id)
                        && own != p.op
                    {
                        self.locked_cards.insert(own);
                    }
                    self.enter_operator(s, p, 0, true)?;
                }
                return Ok(());
            }
        };
        self.triggered.add(Flag::Device);
        for e in &mut self.active {
            if !e.targetable(s, self.tick) || !mask.has(e.cell(s)) {
                continue;
            }
            if !e.accepts_hit(
                s,
                self.tick,
                evade::Source::Device(cell),
                Effect::Arts,
                &mut self.rng,
                &mut self.triggered,
                &mut self.journal,
            )? {
                continue;
            }
            let hit = e.incoming(
                s,
                cell,
                &self.units,
                self.tick,
                Effect::Arts,
                e.arts_damage(s, attack),
            );
            e.lose_hp(s, hit);
            record!(self.journal,"kind":"hit","unit":format!("d:{cell}"),"target":format!("e:{}",e.spawn.ordinal),
                "effect":"arts","amount":hit,"hp":e.hp);
            e.stun(s, self.tick, stun, &mut self.triggered, &mut self.journal);
        }
        Ok(())
    }
}
impl Target {
    pub(super) fn stun(
        &mut self,
        s: &Stage,
        t: u32,
        stun: u32,
        triggered: &mut frames::Triggered,
        journal: &mut Option<Vec<serde_json::Value>>,
    ) {
        let def = &s.enemies[self.spawn.enemy];
        if self.hp == 0 {
            return;
        }
        if def.stun_immune {
            triggered.add(Flag::Immunity);
            record!(*journal,"kind":"stun_immune","unit":format!("e:{}",self.spawn.ordinal));
            return;
        }
        let duration = if def.status_resist {
            triggered.add(Flag::Resistance);
            stun.div_ceil(2)
        } else {
            stun
        };
        triggered.add(Flag::Stun);
        self.stunned_until = self.stunned_until.max(t.saturating_add(duration));
        record!(*journal,"kind":"stun","unit":format!("e:{}",self.spawn.ordinal),"until":self.stunned_until);
    }
}
