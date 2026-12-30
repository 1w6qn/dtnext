use super::*;
use frames::Flag;

impl World {
    pub(super) fn occupied(&self, cell: u16) -> bool {
        self.obstacles.active.contains_key(&cell)
            || self.reinforcements.tree_cells.contains(&cell)
            || self.barriers.get(&cell).is_some_and(|&hp| hp > 0)
            || self.units.iter().any(|u| u.hp > 0 && u.pick.cell == cell)
            || self.summons.iter().any(|u| u.hp > 0 && u.cell == cell)
    }

    pub(super) fn grant(&mut self, n: i32) {
        self.dp = self.dp.saturating_add(n).min(self.dp_cap);
    }

    pub(super) fn can_deploy(&self, s: &Stage, p: Pick) -> bool {
        !self.disabled[p.op]
            && !self.locked_cards.contains(&p.op)
            && s.ops[p.op].cost <= self.dp
            && s.ops[p.op].tile & self.deploy_mask(s, p.cell) != 0
            && !self.blocked.has(p.cell)
            && (s.ops[p.op].traits.free_slot || self.slots(s) > 0)
            && !self.occupied(p.cell)
    }

    pub(super) fn active_operator(&self, s: &Stage, id: &str) -> Result<Option<usize>> {
        let mut units = self.units.iter().enumerate().filter(|(_, u)| {
            let op = &s.ops[u.pick.op];
            u.hp > 0 && (op.member.id == id || op.predefined_key.as_deref() == Some(id))
        });
        let index = units.next().map(|(i, _)| i);
        ensure!(units.next().is_none(), "ambiguous_active_operator:{id}");
        Ok(index)
    }

    pub(super) fn withdraw(&mut self, s: &Stage, id: &str) -> Result<()> {
        ensure!(!s.rules.no_manual_withdraw, "manual_withdraw_disabled");
        let index = self
            .active_operator(s, id)?
            .context("withdraw_operator_not_deployed")?;
        let u = &self.units[index];
        let op = &s.ops[u.pick.op];
        let refund = if u.preplaced || op.traits.upkeep.is_some() {
            0
        } else if op.traits.refund_paid {
            u.paid
        } else if op.kind == "charger" {
            op.cost
        } else {
            op.cost.min(u.paid / 2)
        };
        self.triggered.add(Flag::Withdraw);
        record!(self.journal,"kind":"withdraw","unit":format!("a:{index}"),"refund":refund);
        self.withdrawn += 1;
        self.remove_operator(s, index);
        self.grant(refund);
        Ok(())
    }

    pub(super) fn remove_operator(&mut self, s: &Stage, index: usize) {
        self.interrupt_windup(index, "removed");
        let u = &mut self.units[index];
        u.used = 0;
        u.hp = Hp::ZERO;
        u.removed = Some(self.tick);
        if u.preplaced
            && let Some(own) = s.operator_index(&s.ops[u.pick.op].member.id)
            && own != u.pick.op
            && self.locked_cards.remove(&own)
        {
            record!(self.journal,"kind":"card_unlocked","key":s.ops[own].member.id);
        }
        if !u.buff_targets.is_empty() {
            self.remove_aura(s, index);
        }
        self.dismiss_summons(index);
        self.refresh_melee(s);
        self.refresh_health_auras(s);
        self.refresh_bards(s);
        self.refresh_flying_guard(s);
        for enemy in &mut self.active {
            if enemy.executed_by == Some(index) {
                enemy.executed_by = None;
            }
            if enemy.marked_by == Some(index) {
                enemy.marked_by = None;
            }
            if enemy.blocked == Some(index) {
                enemy.release(self.tick);
                record!(self.journal, "kind":"unblock", "unit":format!("a:{index}"), "target":format!("e:{}",enemy.spawn.ordinal));
            }
        }
    }

    pub(super) fn upkeep(&mut self, s: &Stage) {
        for j in 0..self.units.len() {
            let u = &self.units[j];
            let Some((period, cost)) = s.ops[u.pick.op].traits.upkeep else {
                continue;
            };
            if u.hp == 0
                || self.tick <= u.deployed
                || !(self.tick - u.deployed).is_multiple_of(period)
            {
                continue;
            }
            self.triggered.add(Flag::Upkeep);
            if self.dp < cost {
                self.triggered.add(Flag::ForcedExit);
                self.withdrawn += 1;
                record!(self.journal,"kind":"forced_withdraw","unit":format!("a:{j}"),"cost":cost,"dp":self.dp);
                self.remove_operator(s, j);
            } else {
                self.dp -= cost;
                record!(self.journal,"kind":"upkeep","unit":format!("a:{j}"),"amount":cost,"dp":self.dp);
            }
        }
    }

    pub(super) fn deploy(&mut self, s: &Stage, p: Pick, allow_redeploy: bool) -> Result<()> {
        let op = &s.ops[p.op];
        ensure!(
            !self.locked_cards.contains(&p.op),
            "predefined_card_not_yet_available"
        );
        ensure!(op.traits.free_slot || self.slots(s) > 0, "deployment_limit");
        let mut prior = self.units.iter().rev().filter(|u| u.pick.op == p.op);
        let paid = if let Some(previous) = prior.next() {
            ensure!(!previous.preplaced, "preplaced_operator_not_in_hand");
            ensure!(allow_redeploy, "operator_reused_or_disabled");
            let removed = previous.removed.context("operator_still_deployed")?;
            let cooldown = op.respawn_frames.context("missing_respawn_time")?;
            ensure!(
                self.tick >= removed.saturating_add(cooldown),
                "redeployment_cooldown"
            );
            self.triggered.add(Flag::Redeploy);
            op.cost
                .saturating_mul(if prior.next().is_some() { 4 } else { 3 })
                / 2
        } else {
            ensure!(!self.disabled[p.op], "operator_reused_or_disabled");
            if self.units.len() >= s.rules.squad.min(ACTION_CAP) {
                let unique = self
                    .units
                    .iter()
                    .filter(|u| !u.preplaced)
                    .map(|u| u.pick.op)
                    .collect::<std::collections::BTreeSet<_>>();
                ensure!(
                    unique.len() < s.rules.squad.min(ACTION_CAP),
                    "squad_overflow"
                );
            }
            op.cost
        };
        ensure!(
            !self.blocked.has(p.cell)
                && !self.occupied(p.cell)
                && op.tile & self.deploy_mask(s, p.cell) != 0,
            "illegal_tile"
        );
        ensure!(paid <= self.dp, "insufficient_dp");
        if let Some(log) = self.review.as_mut() {
            log.occupied.insert(
                self.tick,
                self.units
                    .iter()
                    .filter(|op| op.hp > 0)
                    .map(|u| s.board.rc(u.pick.cell))
                    .chain(
                        self.summons
                            .iter()
                            .filter(|v| v.hp > 0)
                            .map(|v| s.board.rc(v.cell)),
                    )
                    .collect(),
            );
        }
        self.dp -= paid;
        self.triggered.add(Flag::Deploy);
        self.enter_operator(s, p, paid, false)
    }

    pub(super) fn enter_operator(
        &mut self,
        s: &Stage,
        p: Pick,
        paid: i32,
        preplaced: bool,
    ) -> Result<()> {
        let op = &s.ops[p.op];
        if preplaced {
            // _CreatePredefinedCharacter 先 ClearCharacterIfExists，退场无返费、不计死亡。
            if let Some(i) = self
                .units
                .iter()
                .rposition(|u| u.hp > 0 && u.pick.cell == p.cell)
            {
                self.triggered.add(Flag::PredefinedReplacement);
                record!(self.journal,"kind":"predefined_replacement","unit":format!("a:{i}"),"by":op.predefined_key,"cell":s.board.rc(p.cell));
                self.remove_operator(s, i);
            }
            self.remove_summon_at(p.cell, "predefined_replacement");
            ensure!(!self.occupied(p.cell), "occupied_predefined_cell");
            self.triggered.add(Flag::Preplaced);
        }
        let tile = &s.board.tiles[p.cell as usize];
        if op.traits.specialty.shelter.is_some() {
            self.triggered.add(Flag::Shelter);
        }
        if op.traits.specialty.liberation.is_some() {
            self.triggered.add(Flag::Liberation);
        }
        if !tile.blowers.is_empty() {
            self.triggered.add(Flag::WindAttack);
        }
        if tile.terrain.reed.is_some_and(|r| r.camouflage()) {
            self.triggered.add(Flag::Reed);
        }
        if tile.fortification && s.board.highland.is_some() {
            self.triggered.add(Flag::Highland);
        }
        if tile.grass {
            self.triggered.add(Flag::Grass);
        }
        if tile.terrain.gazebo.is_some() {
            self.triggered.add(Flag::Gazebo);
        }
        if tile.corrosion {
            self.triggered.add(Flag::Corrosion);
        }
        record!(self.journal, "kind":if preplaced{"preplaced"}else{"deploy"},"unit":format!("a:{}",self.units.len()), "key":op.member.id,"position":s.board.rc(p.cell),"facing":p.dir,"cost":paid);
        self.disabled[p.op] = true;
        self.units.push(Unit {
            pick: p,
            mask: s.board.mask(p.cell, p.dir, &op.range),
            near: op
                .traits
                .near_damage
                .as_ref()
                .map(|(range, scale)| (s.board.mask(p.cell, p.dir, range), *scale)),
            hp: op.hp.into(),
            max_hp: op.hp,
            attack_bonus: tile.wind_attack(p.dir),
            melee_bonus: (0., 0.),
            song: bard::Song::default(),
            buff_targets: Vec::new(),
            slows: Vec::new(),
            armor_loss: debuffs::ArmorLoss::default(),
            afflictions: reinforcement::Afflictions::default(),
            frost_speed_ratio: 0.,
            chill: explosions::Chill::default(),
            infection: None,
            used: 0,
            storage: storage::Storage::new(self.tick),
            windup: None,
            continuing_attack: false,
            next_search: self.tick,
            ready: self.tick.saturating_add(
                s.timings[p.op]
                    .start
                    .map_or(1, |t| (t * FPS as f32).round() as u32)
                    .max(1),
            ),
            income: op
                .income
                .as_ref()
                .map_or(NEVER, |i| self.tick.saturating_add(i.first.max(1))),
            deployed: self.tick,
            preplaced,
            doll: None,
            contamination: Default::default(),
            paid,
            removed: None,
            block: if op.traits.specialty.liberation.is_some() {
                0
            } else {
                op.block
            },
            toggle: false,
            regeneration: health::Recovery::new(effects::recovery_rate(
                op.hp,
                op.traits.regen_ratio + tile.terrain.heal_ratio,
            )),
            until: 0,
            ammo: None,
            magazine: op.traits.hunter.map(hunter::Magazine::full),
            last_stand_until: None,
            healing: Vec::new(),
            drone_target: None,
            drone_stacks: 0,
            skill_ready: match op.skill {
                Some(Skill::Window {
                    charge_kind: Some(kind),
                    ..
                }) => {
                    let (initial, required) = kind.counts();
                    if initial >= required {
                        self.tick + 1
                    } else {
                        NEVER
                    }
                }
                Some(
                    Skill::Window { first, .. }
                    | Skill::Toggle { first, .. }
                    | Skill::SelfHeal { first, .. },
                ) => self.tick + first.max(1),
                _ => NEVER,
            },
            sp: match op.skill {
                Some(Skill::Window {
                    charge_kind: Some(kind),
                    ..
                }) => kind.counts().0,
                Some(Skill::Strike {
                    initial,
                    time_charge: true,
                    charge_frames,
                    required,
                    ..
                }) => (u64::from(initial) * u64::from(charge_frames) / u64::from(required)) as u32,
                Some(Skill::Strike { initial, .. }) => initial,
                _ => 0,
            },
        });
        self.deploy_auras(s)?;
        self.refresh_health_auras(s);
        self.enter_tile(s);
        let index = self.units.len() - 1;
        self.deployment_loss(s, index);
        if self.units[index].hp == 0 {
            return Ok(());
        }
        self.enter_talents(s, index);
        if matches!(
            op.skill,
            Some(Skill::Window {
                on_deploy: true,
                ..
            })
        ) {
            self.triggered.add(Flag::DeploymentSkill);
            self.start_window(s, self.units.len() - 1);
        }
        self.refresh_bards(s);
        self.refresh_flying_guard(s);
        if let Some(shadow) = &op.traits.shadow {
            self.summon_shadows(s, self.units.len() - 1, shadow, 1, shadow.initial_sp);
        }
        Ok(())
    }
}
