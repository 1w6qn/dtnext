use super::*;

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Shell {
    Waiting { check: u32, damaged: bool },
    Changing { until: u32 },
    Dropped,
}

impl Shell {
    pub(super) fn stamp(self) -> u64 {
        match self {
            Self::Waiting { check, damaged } => u64::from(check) << 3 | u64::from(damaged) << 2 | 1,
            Self::Changing { until } => u64::from(until) << 3 | 2,
            Self::Dropped => 3,
        }
    }
}

impl Target {
    pub(in crate::sim) fn changing_shell(&self) -> bool {
        matches!(
            self.summons.as_ref().and_then(|d| d.shell),
            Some(Shell::Changing { .. })
        )
    }

    pub(in crate::sim) fn apply_shell_change(&mut self, s: &Stage) {
        if matches!(
            self.summons.as_ref().and_then(|d| d.shell),
            Some(Shell::Dropped)
        ) && let Some(Spawning::DropShell {
            defense_delta,
            speed_delta,
            ..
        }) = s.enemies[self.spawn.enemy].spawning
        {
            self.stats.defense = self.stats.defense.saturating_add(defense_delta).max(0);
            self.stats.speed += speed_delta;
        }
    }
}

impl World {
    pub(super) fn spawn_trees(&mut self, s: &Stage) -> Result<()> {
        for &spawn in &s.trees {
            let cell = s.tracks[spawn.track].nodes[0].cell;
            let offset = self.rng.runtime_scatter(spawn.ordinal, Point::default());
            let mut e = timeline::target(s, spawn, 0, 0, 0, offset, self.units.len());
            if let (Some(clock), Some(rule)) = (self.danger, &s.rules.environment.danger) {
                e.danger_level(s, rule, clock.level)?;
            }
            e.movement = NEVER;
            e.summons.as_mut().unwrap().tree = Some(cell);
            self.reinforcements.tree_cells.insert(cell);
            self.reinforcements.created += 1;
            self.spawned += 1;
            self.triggered.add(Flag::Spawn);
            self.triggered.add(Flag::SnowTree);
            self.triggered.add(Flag::EnemyUnblockable);
            if e.pending_born.is_some() {
                self.triggered.add(Flag::BornDelay);
            }
            record!(self.journal,"kind":"spawn","unit":format!("e:{}",spawn.ordinal),"key":s.enemies[spawn.enemy].id,"wave":0,"track":spawn.track,
                "position":s.board.rc(cell),"device":"trap_106_smtree","required":false);
            self.active.push(e);
        }
        Ok(())
    }

    pub(super) fn advance_shells(&mut self, s: &Stage) -> Result<()> {
        for i in 0..self.active.len() {
            let e = &mut self.active[i];
            let Some(Spawning::DropShell {
                child,
                check_period,
                duration,
                ..
            }) = s.enemies[e.spawn.enemy].spawning
            else {
                continue;
            };
            if e.hp <= 0 || e.pending_born.is_some() {
                continue;
            }
            let state = e.summons.as_mut().unwrap();
            match state.shell {
                Some(Shell::Waiting { check, damaged }) if self.tick >= check => {
                    if !damaged || self.tick < e.stunned_until {
                        state.shell = Some(Shell::Waiting {
                            check: self.tick.saturating_add(check_period),
                            damaged,
                        });
                        continue;
                    }
                    self.triggered.add(Flag::ShellChange);
                    let until = self.tick.saturating_add(duration);
                    state.shell = Some(Shell::Changing { until });
                    e.cancel_enemy_attack(&mut self.journal, "shell_change");
                    e.velocity = Point::default();
                    record!(self.journal,"kind":"shell_change","unit":format!("e:{}",e.spawn.ordinal),"until":until);
                }
                Some(Shell::Changing { until }) => {
                    if self.tick < e.stunned_until {
                        state.shell = Some(Shell::Waiting {
                            check: self.tick.saturating_add(check_period),
                            damaged: true,
                        });
                        record!(self.journal,"kind":"shell_cancel","unit":format!("e:{}",e.spawn.ordinal));
                        continue;
                    }
                    if self.tick < until {
                        continue;
                    }
                    state.shell = Some(Shell::Dropped);
                    let cell = e
                        .position
                        .cell(&s.board)
                        .context("invalid_shell_position")?;
                    e.apply_shell_change(s);
                    let source = Source::new(e);
                    record!(self.journal,"kind":"shell_drop","unit":format!("e:{}",source.ordinal),"position":s.board.rc(cell));
                    self.summon_enemy(s, source, child, Route::Shell(cell))?;
                }
                _ => {}
            }
        }
        Ok(())
    }
}
