use super::*;
use crate::rules::obstacle::Obstacle;
use frames::Flag;

#[derive(Clone)]
pub(super) struct Live {
    pub spec: Obstacle,
    pub id: u32,
    pub since: u32,
    pub hp: Hp,
    pub manual: bool,
}

#[derive(Clone, Default)]
pub(super) struct Obstacles {
    pub active: BTreeMap<u16, Live>,
    next: u32,
    left: u32,
    ready: u32,
    locked: bool,
    dirty: bool,
}

impl Obstacles {
    pub fn initial(s: &Stage) -> Self {
        let mut state = Self::default();
        if let Some(card) = &s.rules.crate_card {
            state.left = card.count;
            state.locked = card.hidden;
        }
        for (&cell, spec) in &s.rules.obstacles {
            state.add(cell, spec, 0, false);
        }
        state
    }

    fn add(&mut self, cell: u16, spec: &Obstacle, tick: u32, manual: bool) -> u32 {
        let id = self.next;
        self.next += 1;
        self.active.insert(
            cell,
            Live {
                spec: spec.clone(),
                id,
                since: tick,
                hp: spec.hp.into(),
                manual,
            },
        );
        id
    }

    pub fn view(&self, s: &Stage) -> serde_json::Value {
        let active=self.active.iter().map(|(&cell,o)|serde_json::json!({
            "id":format!("o:{}",o.id),"key":o.spec.id,"hp":o.hp,"hp_raw":o.hp.raw(),"max_hp":o.spec.hp,
            "position":s.board.rc(cell),"deployed":o.since,"manual":o.manual
        })).collect::<Vec<_>>();
        let card = s.rules.crate_card.as_ref().map(|c| {
            serde_json::json!({
                "cost":c.cost,"locked":self.locked,"ready":self.ready,"remaining":self.left
            })
        });
        serde_json::json!({"active":active,"card":card})
    }

    pub fn stamp(&self, push: &mut impl FnMut(u64)) {
        if self.next == 0 && self.left == 0 && self.ready == 0 && !self.locked {
            return;
        }
        push(u64::from(self.next) << 32 | u64::from(self.left));
        push(u64::from(self.ready) << 32 | u64::from(self.locked) | (u64::from(self.dirty) << 1));
        for (&cell, o) in &self.active {
            push(u64::from(o.id) << 32 | u64::from(cell));
            push(u64::from(o.since) << 32 | u64::from(o.manual) | u64::from(!o.spec.reroutes) << 1);
            push(o.hp.raw() as u64);
        }
    }
}

impl Target {
    pub(super) fn blocked(&self) -> bool {
        self.blocked.is_some() || self.obstacle.is_some()
    }
}

impl World {
    pub(super) fn deploy_mask(&self, s: &Stage, cell: u16) -> u8 {
        if self.obstacles.active.contains_key(&cell) {
            return 0;
        }
        s.rules
            .obstacles
            .get(&cell)
            .map_or(s.board.tiles[cell as usize].deploy, |o| o.original_deploy)
    }

    fn obstacle_board(&self, s: &Stage) -> crate::map::Board {
        let mut board = s.board.clone();
        for (&cell, spec) in &s.rules.obstacles {
            if spec.reroutes {
                board.tiles[cell as usize].obstacle = false;
            }
        }
        for (&cell, live) in &self.obstacles.active {
            if live.spec.reroutes {
                board.tiles[cell as usize].obstacle = true;
            }
        }
        board
    }

    pub(super) fn update_routes(&mut self, s: &Stage, b: &Budget) -> Result<()> {
        if self.obstacles.dirty {
            let board = self.obstacle_board(s);
            self.repath(s, &board, None, b)?;
            self.obstacles.dirty = false;
            self.triggered.add(Flag::Reroute);
        }
        Ok(())
    }

    pub(super) fn place_crate(&mut self, s: &Stage, b: &Budget, row: i16, col: i16) -> Result<()> {
        let card = s.rules.crate_card.as_ref().context("no_crate_card")?;
        let cell = s.board.cell(row, col).context("invalid_crate_position")?;
        let tile = &s.board.tiles[cell as usize];
        ensure!(!self.obstacles.locked, "crate_card_locked");
        ensure!(self.obstacles.left > 0, "no_remaining_crates");
        ensure!(self.tick >= self.obstacles.ready, "crate_cooldown");
        ensure!(self.dp >= card.cost, "insufficient_dp");
        let deploy = self.deploy_mask(s, cell);
        ensure!(
            deploy & 1 != 0
                && tile.walk
                && !tile.hole
                && !tile.origin
                && !tile.goal
                && !self.blocked.has(cell)
                && !self.occupied(cell),
            "illegal_crate_tile"
        );
        let mut board = self.obstacle_board(s);
        board.tiles[cell as usize].obstacle = true;
        self.repath(s, &board, Some(cell), b)?;
        let mut spec = card.obstacle.clone();
        spec.original_deploy = deploy;
        let id = self.obstacles.add(cell, &spec, self.tick, true);
        self.dp -= card.cost;
        self.obstacles.left -= 1;
        self.obstacles.ready = self.tick.saturating_add(card.cooldown);
        self.obstacles.dirty = false;
        self.triggered.add(Flag::Crate);
        self.triggered.add(Flag::Reroute);
        record!(self.journal,"kind":"place_crate","unit":format!("o:{id}"),"position":[row,col],
            "cost":card.cost,"remaining":self.obstacles.left,"ready":self.obstacles.ready,"dp":self.dp);
        Ok(())
    }

    pub(super) fn withdraw_crate(
        &mut self,
        s: &Stage,
        b: &Budget,
        row: i16,
        col: i16,
    ) -> Result<()> {
        ensure!(!s.rules.no_manual_withdraw, "manual_withdraw_disabled");
        let cell = s.board.cell(row, col).context("invalid_crate_position")?;
        ensure!(
            self.obstacles.active.get(&cell).is_some_and(|o| o.manual),
            "no_manual_crate_at_position"
        );
        let refund = s.rules.crate_card.as_ref().context("no_crate_card")?.cost / 2;
        self.remove_obstacle(cell, "withdraw", refund);
        self.triggered.add(Flag::WithdrawCrate);
        self.update_routes(s, b)
    }

    pub(super) fn scripted_obstacle(
        &mut self,
        s: &Stage,
        b: &Budget,
        key: &str,
        active: bool,
    ) -> Result<()> {
        if let Some(card) = &s.rules.crate_card
            && key == card.key
        {
            self.obstacles.locked = !active;
            record!(self.journal,"kind":"crate_card","active":active);
            self.triggered.add(Flag::ObstacleCue);
            return Ok(());
        }
        let p = s
            .rules
            .obstacle_presets
            .get(key)
            .context("unknown_obstacle_preset")?;
        let cell = p.cell;
        if active {
            ensure!(!self.occupied(cell), "scripted_obstacle_occupied");
            let id = self.obstacles.add(cell, &p.obstacle, self.tick, false);
            self.obstacles.dirty |= p.obstacle.reroutes;
            record!(self.journal,"kind":"obstacle_placed","unit":format!("o:{id}"),"key":key,"position":s.board.rc(cell));
        } else if self
            .obstacles
            .active
            .get(&cell)
            .is_some_and(|o| !o.manual && o.spec.id == p.obstacle.id)
        {
            self.remove_obstacle(cell, "script", 0);
        }
        self.triggered.add(Flag::ObstacleCue);
        self.update_routes(s, b)
    }

    fn remove_obstacle(&mut self, cell: u16, reason: &str, refund: i32) {
        let Some(o) = self.obstacles.active.remove(&cell) else {
            return;
        };
        self.obstacles.dirty |= o.spec.reroutes;
        if refund != 0 {
            self.grant(refund)
        }
        record!(self.journal,"kind":"obstacle_removed","unit":format!("o:{}",o.id),"reason":reason,"refund":refund);
        for e in &mut self.active {
            if e.obstacle == Some(cell) {
                e.release(self.tick);
                record!(self.journal,"kind":"unblock","unit":format!("o:{}",o.id),"target":format!("e:{}",e.spawn.ordinal));
            }
        }
    }

    pub(super) fn damage_obstacle(
        &mut self,
        s: &Stage,
        cell: u16,
        from: usize,
        origin: u16,
        power: i32,
        effect: Effect,
    ) {
        let Some(o) = self.obstacles.active.get_mut(&cell) else {
            return;
        };
        let amount = damage(power, o.spec.defense, o.spec.res, effect)
            .scaled(s.board.layer_damage(origin, cell));
        o.hp = o.hp.loss(amount);
        self.triggered.add(Flag::ObstacleHit);
        record!(self.journal,"kind":"hit","unit":format!("e:{from}"),"target":format!("o:{}",o.id),
            "effect":effect,"amount":amount,"hp":o.hp);
        if o.hp <= 0 {
            self.triggered.add(Flag::ObstacleBroken);
            self.remove_obstacle(cell, "damage", 0);
        }
    }

    pub(super) fn vent_obstacle(&mut self, cell: u16, amount: i32) {
        let Some(o) = self
            .obstacles
            .active
            .get_mut(&cell)
            .filter(|o| o.spec.default_target())
        else {
            return;
        };
        o.hp = o.hp.loss(amount);
        self.triggered.add(Flag::ObstacleHit);
        record!(self.journal,"kind":"vent_damage","unit":format!("o:{}",o.id),"amount":amount,"hp":o.hp);
        if o.hp <= 0 {
            self.triggered.add(Flag::ObstacleBroken);
            self.remove_obstacle(cell, "vent_damage", 0);
        }
    }

    pub(super) fn obstacle_blocks(&mut self, s: &Stage) {
        for (&cell, o) in &self.obstacles.active {
            let age = self.tick.saturating_sub(o.since);
            let barricade = o.spec.default_target();
            let from = &s.board.tiles[cell as usize];
            if age == 0 || !(age - 1).is_multiple_of(3) || (barricade && from.no_ground_block) {
                continue;
            }
            let mut free = o.spec.block;
            for e in &self.active {
                if e.obstacle == Some(cell) && e.hp > 0 {
                    free = free.saturating_sub(s.enemies[e.spawn.enemy].block);
                }
            }
            let center = s.board.center(cell);
            for e in &mut self.active {
                if free == 0 {
                    break;
                }
                let def = &s.enemies[e.spawn.enemy];
                if e.blocked()
                    || e.hp <= 0
                    || e.air(s)
                    || def.unblockable
                    || e.identified()
                    || def.block > free
                    || def.required_block > o.spec.block
                    || center.distance2(e.position) >= o.spec.block_radius_sq
                {
                    continue;
                }
                let enemy_cell = e.cell(s);
                if enemy_cell == HIDDEN {
                    continue;
                }
                if barricade {
                    let to = &s.board.tiles[enemy_cell as usize];
                    if to.no_ground_block
                        || (s.board.highland.is_some()
                            && from.fortification != to.fortification
                            && !to.stairs)
                    {
                        continue;
                    }
                }
                free -= def.block;
                e.obstacle = Some(cell);
                e.blocked_at = self.tick;
                self.triggered.add(Flag::ObstacleBlock);
                record!(self.journal,"kind":"block","unit":format!("o:{}",o.id),"target":format!("e:{}",e.spawn.ordinal));
            }
        }
    }
}
