use super::*;

impl<'a> Battle<'a> {
    pub fn branch(&self, orders: &'a [Order]) -> Result<Self> {
        ensure!(!self.failed && self.end.is_none(), "prefix_not_live");
        ensure!(
            orders.windows(2).all(|p| p[0].tick() <= p[1].tick()),
            "non_monotonic_order"
        );
        ensure!(
            orders
                .last()
                .is_none_or(|o| o.tick() <= self.stage.rules.timeout.min(MAX_TIME)),
            "order_after_timeout"
        );
        let count = orders.partition_point(|a| a.tick() < self.world.events);
        ensure!(
            self.orders[..self.cursor.actions] == orders[..count],
            "prefix_order_mismatch"
        );
        let mut next = self.clone();
        next.orders = orders;
        Ok(next)
    }

    pub fn snapshot(&self) -> Result<Value> {
        let w = &self.world;
        let s = self.stage;
        ensure!(!self.failed && w.events > 0, "no_completed_frame");
        let events = w.journal.as_ref().context("frame_recording_disabled")?;
        let mut units = Vec::with_capacity(w.units.len() + w.active.len());
        let mut redeployment = Vec::new();
        for (i, u) in w.units.iter().enumerate() {
            let op = &s.ops[u.pick.op];
            if let Some(t) = u.removed {
                if !u.preplaced && !w.units[i + 1..].iter().any(|v| v.pick.op == u.pick.op) {
                    redeployment.push(json!({"key":op.member.id,"removed":t,
                        "available":op.respawn_frames.map(|delay|t.saturating_add(delay))}));
                }
                continue;
            }
            let sp_frames = match op.skill {
                Some(Skill::Window {
                    on_deploy: true, ..
                }) => None,
                Some(Skill::Window {
                    charge_kind: Some(_),
                    ..
                }) => Some(u.sp.saturating_mul(FPS)),
                Some(
                    Skill::Window { charge, .. }
                    | Skill::Toggle { charge, .. }
                    | Skill::SelfHeal { charge, .. },
                ) if w.tick >= u.until => {
                    Some(charge.saturating_sub(u.skill_ready.saturating_sub(w.tick)))
                }
                Some(Skill::Strike {
                    time_charge: true,
                    required,
                    charge_frames,
                    ..
                }) => Some(
                    (u64::from(u.sp) * u64::from(required) * u64::from(FPS)
                        / u64::from(charge_frames)) as u32,
                ),
                Some(Skill::Strike { .. }) => Some(u.sp.saturating_mul(FPS)),
                _ => op
                    .income
                    .as_ref()
                    .map(|i| i.every.saturating_sub(u.income.saturating_sub(w.tick))),
            };
            let mut actor = json!({
                "id":format!("a:{i}"),"kind":"operator","key":op.member.id,"hp":u.hp,"hp_raw":u.hp.raw(),"recovery":u.regeneration,
                "battle_bonus":u.battle_bonus(op),"taunt":w.operator_taunt(s,i),
                "max_hp":u.max_hp,"attack_bonus":u.attack_bonus,"ammo":u.ammo,
                "camouflaged":w.camouflaged(s, i),"last_stand_until":u.last_stand_until,
                "healing":u.healing,
                "status_resist":u.status_resist(op,w.tick),"training":u.training(op,w.tick),
                "attack_speed_modifiers":u.slows,
                "chill":u.chill,
                "infection":u.infection,
                "buff_targets":u.buff_targets.iter().map(|i|format!("a:{i}")).collect::<Vec<_>>(),
                "position":s.board.rc(u.pick.cell),"facing":u.pick.dir,
                "deployed":u.deployed,"block_used":u.used,"next_attack":u.ready,"next_search":u.next_search,
                "preplaced":u.preplaced,
                "storage": (op.traits.specialty.storage.is_some() || op.traits.specialty.liberation.is_some()).then_some(u.storage),
                "liberation":u.storage.liberation(op, w.tick),
                "windup":u.windup.as_ref().map(|a|a.view()),
                "song":u.song,
                "block":u.block,"toggle":u.toggle,
                "next_upkeep":op.traits.upkeep.map(|(period,_)|w.tick + period-(w.tick-u.deployed)%period),
                "next_income":(u.income!=NEVER).then_some(u.income),"sp_frames":sp_frames,
                "skill_ready":(u.skill_ready!=NEVER).then_some(u.skill_ready),"skill_until":u.until,
                "strike_progress":u.sp,
                "drone_target":u.drone_target.map(|n|format!("e:{n}")),"drone_stacks":u.drone_stacks
            });
            if let Some(key) = &op.predefined_key {
                actor["predefined_key"] = json!(key);
            }
            if s.timings[u.pick.op].opener.is_some() {
                actor["continuing_attack"] = u.continuing_attack.into();
            }
            if u.contamination.active() {
                actor["pollution"] = serde_json::to_value(u.contamination)?;
            }
            if let Some(d) = u.doll {
                actor["doll"] = serde_json::to_value(d)?;
                actor["sp_frames"] = 0.into();
            }
            if u.blocks_air(s) {
                actor["blocks_air"] = true.into();
            }
            actor["defense"] = w.defense(s, i).into();
            actor["afflictions"] = serde_json::to_value(&u.afflictions)?;
            actor["armor_loss"] = serde_json::to_value(&u.armor_loss)?;
            if let Some(magazine) = u.magazine {
                actor["magazine"] = serde_json::to_value(magazine)?;
            }
            actor["frost_speed_ratio"] = u.frost_speed_ratio.into();
            units.push(actor);
        }
        for (i, token) in w.summons.iter().enumerate().filter(|(_, t)| t.hp > 0) {
            let shadow = s.ops[w.units[token.owner].pick.op]
                .traits
                .shadow
                .as_ref()
                .context("missing_summon_template")?;
            units.push(json!({
                "id":format!("t:{i}"),"kind":"summon","key":shadow.id,"hp":token.hp,"hp_raw":token.hp.raw(),"recovery":token.regeneration,
                "position":s.board.rc(token.cell),"owner":format!("a:{}",token.owner),
                "deployed":token.deployed,"skill":shadow.skill_id,"skill_ready":token.ready,
                "chill":token.chill,
                "infection":token.infection,"pollution":token.contamination.active().then_some(token.contamination),"camouflaged":true,
            }));
        }
        for e in &w.active {
            let cell = e.cell(s);
            let position = (cell != HIDDEN).then(|| s.board.rc(cell));
            let coordinates = (e.pending_born.is_none() && e.track(s).nodes[e.node].cell != HIDDEN)
                .then_some([e.position.row, e.position.col]);
            let offset = coordinates.map(|p| p.map(|v| (v * 1000.).round() as i64));
            let mut actor = json!({
                "id":format!("e:{}",e.spawn.ordinal),"kind":"enemy","key":s.enemies[e.spawn.enemy].id,"hp":e.hp,"hp_raw":e.hp.raw(),"recovery":e.regeneration,
                "position":position,"coordinates":coordinates,"position_milli":offset,"track":e.spawn.track,"node":e.node,
                "wave":e.wave,"pending_born":e.pending_born,"next_move":e.movement,"next_attack":e.ready,
                "windup":e.windup.as_ref().map(|a|a.view()),"civilian":s.enemies[e.spawn.enemy].civilian(),
                "unharmful":e.spawn.unharmful,"required":e.required(s),"gate":e.spawn.gate,
                "attack_delta":e.attack_delta,"weakened_until":e.weakened_until,"stunned_until":e.stunned_until,"bound_until":e.bound_until,
                "stats":e.stats,"defense":e.defense(s),"abilities":e.abilities,"targetable":e.targetable(s,w.tick),
                "marked_by":e.marked_by.map(|n|format!("a:{n}")),"slow_until":e.slow_until,
                "executed_by":e.executed_by.map(|n|format!("a:{n}")),"arts_debuff":e.arts_debuff,
                "weaknesses":e.weaknesses,"necrosis":e.necrosis,
                "infection":e.infection,
                "stopped_by":e.stopped_by.map(|n|format!("b:{n}")),"blocked_at":e.blocked.map(|_|e.blocked_at),"blocked_by":e.blocked.map(|n|format!("a:{n}"))
            });
            if let Some(cell) = e.obstacle {
                actor["blocked_by"] = format!("o:{}", w.obstacles.active[&cell].id).into();
                actor["blocked_at"] = e.blocked_at.into();
            }
            if let Some(ref state) = e.evade {
                actor["evade"] = serde_json::to_value(state)?;
            }
            if let Some(ref state) = e.tersia {
                actor["tersia"] = serde_json::to_value(state)?;
            }
            if let Some(ref state) = e.drama {
                actor["drama"] = serde_json::to_value(state)?;
            }
            if let Some(ref state) = e.originium {
                actor["originium"] = serde_json::to_value(state)?;
            }
            if let Some(ref state) = e.medic {
                actor["medic"] = serde_json::to_value(state)?;
            }
            if e.doll_slow != 0. {
                actor["doll_slow"] = e.doll_slow.into();
            }
            actor["support"] = serde_json::to_value(&e.summons)?;
            if let Some(ref state) = e.engagement {
                actor["engagement"] = serde_json::to_value(state)?;
            }
            actor["escort"] = serde_json::to_value(e.escort)?;
            actor["airborne"] = e.air(s).into();
            actor["next_search"] = e.next_search.into();
            if s.board.has_wind {
                actor["wind"] = serde_json::to_value(&e.wind)?;
            }
            actor["velocity"] = json!([e.velocity.row, e.velocity.col]);
            units.push(actor);
        }
        let mut random = Vec::new();
        if w.tick == 0 {
            for item in &s.draws {
                let mut value = serde_json::to_value(item)?;
                value["kind"] = "random_spawn_group".into();
                value["index"] = random.len().into();
                value["stream_index"] = random.len().into();
                random.push(value);
            }
        }
        if let Some(log) = &w.rng.log {
            let independent = if s
                .draws
                .first()
                .is_some_and(|d| d.stream == "rogue_scheduler")
            {
                s.draws.len()
            } else {
                0
            };
            let mut map_count =
                w.rng.map_count as usize - log.iter().filter(|x| x["stream"] == "map").count();
            for row in log {
                let mut event = row.clone();
                if row["stream"] == "map" {
                    map_count += 1;
                } else {
                    event["stream"] = "battle".into();
                    event["stream_index"] =
                        (row["index"].as_u64().context("missing_draw_index")?
                            - (independent + map_count) as u64)
                            .into();
                }
                random.push(event);
            }
        }
        let devices=s.rules.devices.iter().map(|(&cell,d)|json!({
            "id":format!("d:{cell}"),"key":d.id,"position":s.board.rc(cell),"ready":d.ready,"used":w.used_devices.has(cell)
        })).collect::<Vec<_>>();
        let mut result = json!({
            "type":"frame","tick":w.tick,"dp":w.dp,"dp_cap":w.dp_cap,"lives":w.lives,"wave":w.wave,"wave_base":w.base,"fragment_delay":w.fragment_delay,"cue_cursor":w.cue_cursor,"spawned":w.spawned,"victory_due":w.victory_due(s),
            "kills":w.kills,"required_kills":w.required_kills,"leaked":w.leaked,"deaths":w.deaths,"units":units,"events":events,
            "reinforcements":w.reinforcements,"required_total":w.required_total(s),"resolved_required":w.resolved_required,"unharmful_exits":w.unharmful_exits,
            "civilian_casualties":w.civilian_casualties,"civilian_life_lost":w.civilian_life_lost,
            "locked_cards":w.locked_cards.iter().map(|&i|&s.ops[i].member.id).collect::<Vec<_>>(),
            "random":random,"redeployment":redeployment,"slots":w.slots(s),"devices":devices,
            "barriers":w.barriers.iter().map(|(&cell,&hp)|json!({"id":format!("b:{cell}"),"key":s.rules.roadblocks[&cell].id,"position":s.board.rc(cell),"hp":hp})).collect::<Vec<_>>(),
            "sealed_tiles":w.sealed.cells().map(|k|s.board.rc(k)).collect::<Vec<_>>(),
            "vents":w.vents,
            "danger":w.danger,
            "explosions":w.explosions,
            "hostile_shots":w.hostile_shots.iter().map(|p|p.view()).collect::<Vec<_>>(),
            "projectiles":w.projectiles.iter().map(|p|p.view()).collect::<Vec<_>>(),
        });
        if w.pollution.enabled() {
            result["pollution"] = w.pollution.view(s);
        }
        if !w.obstacles.active.is_empty() || s.rules.crate_card.is_some() {
            result["obstacles"] = w.obstacles.view(s);
        }
        Ok(result)
    }
}
