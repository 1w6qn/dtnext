mod queue;
use super::sandbox::Scope;
use super::{ActionTiming, Catalog, Enemy, MAX_TIME, Spawn, Stage, Track, Wave, frames};
use crate::{SpawnClock, variants::Location};
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::Record;
use dtnext_plan_stream::Budget;
use std::collections::{BTreeMap, BTreeSet};

const MAX_SPAWNS: usize = 8192;
const MAX_GEOMETRY: usize = 500_000;

#[derive(Clone, Copy)]
struct Delay {
    nominal: u32,
    countdown: u32,
}

impl Delay {
    fn read(row: Record<'_>, name: &str) -> Result<Self> {
        Self::from_seconds(row.f32(name).unwrap_or_default())
    }
    fn from_seconds(seconds: f32) -> Result<Self> {
        Ok(Self {
            nominal: frames(seconds)?,
            countdown: (f64::from(seconds) / super::STEP_SECONDS).ceil() as u32,
        })
    }
    fn after(self, interval: Self, n: u32) -> Self {
        Self {
            nominal: self
                .nominal
                .saturating_add(interval.nominal.saturating_mul(n)),
            countdown: self
                .countdown
                .saturating_add(interval.countdown.saturating_mul(n)),
        }
    }
}

pub(super) fn load(
    stage: &mut Stage,
    catalog: &Catalog,
    row: Record<'_>,
    buf: &[u8],
    selected: Option<&BTreeSet<Location>>,
    free_roam: bool,
    budget: &Budget,
) -> Result<()> {
    if row.records("Branches").next().is_some() {
        stage
            .warnings
            .insert("conditional_branches_not_simulated".into());
    }
    let scale = row
        .table("Options")
        .and_then(|v| v.f32("MoveMultiplier"))
        .context("missing_move_multiplier")?;
    Loader {
        stage,
        catalog,
        row,
        buf,
        selected,
        free_roam,
        budget,
        scale,
        types: BTreeMap::new(),
        paths: BTreeMap::new(),
        geometry: 0,
    }
    .schedule()
}

struct Loader<'a> {
    stage: &'a mut Stage,
    catalog: &'a Catalog,
    row: Record<'a>,
    buf: &'a [u8],
    selected: Option<&'a BTreeSet<Location>>,
    budget: &'a Budget,
    free_roam: bool,
    scale: f32,
    types: BTreeMap<String, usize>,
    paths: BTreeMap<(usize, bool, bool, bool), usize>,
    geometry: usize,
}

// 旧时钟只供与无预约、原序、双预览同帧的估计对照。
fn fragment_events(
    actions: &[ActionTiming],
    spawns: &mut [Spawn],
    elapsed: &mut u32,
    clock: SpawnClock,
) {
    *elapsed = elapsed.saturating_add(1);
    let mut before = Vec::new();
    let mut after = Vec::new();
    for a in actions {
        let first = a.start.saturating_add(a.delay);
        match a.kind {
            0 => {
                if a.auto_preview_route {
                    let preview = a
                        .start
                        .saturating_add(a.delay.saturating_sub(3 * crate::roster::FPS));
                    before.push(preview);
                    after.push(preview);
                }
                if a.auto_display_enemy_info {
                    before.push(first);
                }
            }
            1 => {
                before.push(first);
                after.push(first);
            }
            _ => before.push(first),
        }
    }
    before.sort_unstable();
    after.sort_unstable();
    let project = |t, n: usize| {
        let extra = before.partition_point(|v| *v <= t) + after.partition_point(|v| *v < t) + n;
        u32::saturating_add(t, *elapsed).saturating_add(extra as u32)
    };
    spawns.sort_by_key(|s| (s.nominal_tick, s.ordinal));
    for (n, spawn) in spawns.iter_mut().enumerate() {
        spawn.event_tick = project(spawn.nominal_tick, n);
        if clock == SpawnClock::Events {
            spawn.tick = spawn.event_tick;
            spawn.fragment = spawn.fragment.saturating_add(*elapsed);
        }
    }
    *elapsed = elapsed.saturating_add((spawns.len() + before.len() + after.len()) as u32);
}

impl Loader<'_> {
    fn schedule(&mut self) -> Result<()> {
        for w in self.row.records("Waves") {
            let mut cues = Vec::new();
            let mut spawns = vec![];
            let mut actions = Vec::new();
            let clock = self.stage.identity.spawn_clock;
            let mut cursor = Delay::read(w, "PreDelay")?;
            let mut elapsed = 0;
            let mut queued = queue::wait(w.f32("PreDelay").unwrap_or_default());
            for (fi, frag) in w.records("Fragments").enumerate() {
                let first_action = actions.len();
                let first_spawn = spawns.len();
                let pre = frag.f32("PreDelay").unwrap_or_default();
                ensure!(pre.is_finite(), "invalid_time");
                let start = cursor.after(Delay::from_seconds(pre.max(0.))?, 1);
                ensure!(start.nominal <= MAX_TIME, "wave_time_overflow");
                cursor = start;
                for (ai, a) in frag.records("Actions").enumerate() {
                    let location = (self.stage.waves.len(), fi, ai);
                    self.action(
                        location,
                        a,
                        start,
                        pre.min(0.),
                        &mut cursor,
                        &mut spawns,
                        &mut actions,
                    )?;
                }
                queue::fragment(
                    &mut actions[first_action..],
                    &mut spawns[first_spawn..],
                    frag.f32("PreDelay").unwrap_or_default(),
                    &mut queued,
                    clock,
                );
                fragment_events(
                    &actions[first_action..],
                    &mut spawns[first_spawn..],
                    &mut elapsed,
                    clock,
                );
                let base = actions[first_action..].iter().any(|a| {
                    a.kind == 9 && a.block_fragment && a.script_key.as_deref() == Some("WaitBase")
                });
                if base || spawns[first_spawn..].iter().any(|a| a.block_fragment) {
                    let tick = match clock {
                        SpawnClock::Queue => queued,
                        SpawnClock::Countdown => cursor.countdown,
                        SpawnClock::Nominal => cursor.nominal,
                        SpawnClock::Events => {
                            cursor.nominal.saturating_add(elapsed.saturating_sub(1))
                        }
                        SpawnClock::CountdownPerSpawn => cursor
                            .countdown
                            .saturating_add(spawns.len().saturating_sub(1) as u32),
                    };
                    cues.push(super::setup::Cue {
                        tick,
                        fragment: fi,
                        assignment: super::Assignment::WaitFragment { base },
                    });
                }
            }
            let delay_ticks = |field| -> Result<u32> {
                let delay = Delay::read(w, field)?;
                Ok(if clock == SpawnClock::Queue {
                    queue::wait(w.f32(field).unwrap_or_default())
                } else if !clock.countdown() {
                    delay.nominal
                } else {
                    delay.countdown
                })
            };
            let wait = w.f32("MaxTimeWaitingForNextWave").unwrap_or(-1.);
            let max_wait = if wait >= 0.0 {
                Some(delay_ticks("MaxTimeWaitingForNextWave")?)
            } else {
                None
            };
            let delay = w.f32("PostDelay").unwrap_or_default();
            let post = if delay == -1.0 {
                // DefaultWaveHandler 也把负 PostDelay 传给 WaitForFixedSeconds，最短等一帧。
                self.stage
                    .warnings
                    .insert("negative_post_delay_default_handler_unverified".into());
                queue::wait(delay)
            } else {
                delay_ticks("PostDelay")?
            };
            let mut earliest = if !clock.countdown() {
                cursor.nominal
            } else {
                cursor.countdown
            };
            spawns.sort_by_key(|s| (s.tick, s.ordinal));
            if clock == SpawnClock::Queue {
                earliest = queued;
            } else if clock == SpawnClock::Events {
                earliest = earliest.saturating_add(elapsed.saturating_sub(1));
            } else if clock == SpawnClock::CountdownPerSpawn {
                let mut prior = 0;
                let mut fragment = None;
                for (i, s) in spawns.iter_mut().enumerate() {
                    if fragment != Some(s.fragment_index) {
                        fragment = Some(s.fragment_index);
                        prior = i as u32;
                    }
                    s.tick = s.tick.saturating_add(i as u32);
                    s.fragment = s.fragment.saturating_add(prior);
                }
                earliest = earliest.saturating_add(spawns.len().saturating_sub(1) as u32);
            }
            ensure!(earliest <= MAX_TIME, "wave_schedule_too_long");
            self.stage.waves.push(Wave {
                cues,
                spawns,
                actions,
                earliest,
                max_wait,
                post,
            });
        }
        if self
            .stage
            .sandbox
            .as_ref()
            .is_some_and(|s| !s.rush.is_empty())
        {
            self.rush()?;
        }
        if let Some(sandbox) = &self.stage.sandbox {
            if self.stage.expected == 0 {
                self.stage
                    .warnings
                    .insert(sandbox.missing_schedule().into());
            }
        } else {
            ensure!(self.stage.expected > 0, "no_static_spawns");
            ensure!(self.stage.required_total > 0, "no_required_targets");
        }
        self.trees()
    }

    fn rush(&mut self) -> Result<()> {
        let pending = std::mem::take(&mut self.stage.waves);
        ensure!(
            self.stage.expected == 0 && pending.iter().all(|w| w.actions.is_empty()),
            "rush_requires_empty_wave_schedule"
        );
        let count = self.stage.sandbox.as_ref().unwrap().rush.len();
        ensure!(count <= MAX_SPAWNS, "too_many_spawns");
        let mut spawns = Vec::with_capacity(count);
        for i in 0..count {
            let p = &self.stage.sandbox.as_ref().unwrap().rush[i];
            let (key, route, at, row) = (
                p.enemy.clone(),
                p.route,
                p.tick.saturating_add(p.branch_delay),
                p.row,
            );
            ensure!(at <= MAX_TIME, "wave_time_overflow");
            let enemy = self.enemy(&key)?;
            let def = &self.stage.enemies[enemy];
            self.stage.required_total += usize::from(!def.not_count);
            let track = self.route(route, true, def.rooted, !def.can_exit)?;
            let mut a = Spawn::summoned(i, enemy, track, false);
            a.action_index = row;
            a.nominal_tick = at;
            a.countdown_tick = at;
            a.event_tick = at;
            a.reservation_tick = at;
            a.tick = at;
            a.gate = true;
            spawns.push(a);
        }
        spawns.sort_by_key(|s| (s.tick, s.ordinal));
        self.stage.expected = count;
        let earliest = spawns.last().map_or(0, |p| p.tick);
        self.stage.waves.push(Wave {
            spawns,
            cues: Vec::new(),
            actions: Vec::new(),
            earliest,
            max_wait: None,
            post: 0,
        });
        Ok(())
    }

    fn trees(&mut self) -> Result<()> {
        use super::{Node, Timing, TrackEnd, enemy::Spawning};
        let cells = self
            .stage
            .rules
            .predefined_devices
            .iter()
            .filter(|site| site.is_tree())
            .map(|p| {
                self.stage
                    .board
                    .cell(p.position.0, p.position.1)
                    .context("invalid_tree_position")
            })
            .collect::<Result<Vec<_>>>()?;
        if cells.is_empty() {
            return Ok(());
        }
        let enemy = self.enemy("enemy_2047_smtree")?;
        ensure!(
            matches!(self.stage.enemies[enemy].spawning, Some(Spawning::Tree)),
            "unsupported_tree_replacement"
        );
        for cell in cells {
            let track = self.stage.tracks.len();
            let destination = self.stage.board.center(cell);
            self.stage.tracks.push(Track {
                anchors: Vec::new(),
                diag: false,
                every_tile: false,
                smooth_reach: false,
                end: TrackEnd::Hold,
                air: false,
                random_range: Default::default(),
                nodes: vec![Node {
                    cell,
                    destination,
                    reach: 0.,
                    guide: 0,
                    after: Timing::Jump,
                    remaining: 0,
                }],
            });
            let mut spawn = Spawn::summoned(
                self.stage.expected + self.stage.trees.len(),
                enemy,
                track,
                false,
            );
            spawn.birth_delay = super::FPS;
            self.stage.trees.push(spawn);
        }
        Ok(())
    }

    fn action(
        &mut self,
        location: Location,
        action: Record<'_>,
        start: Delay,
        overlap: f32,
        cursor: &mut Delay,
        spawns: &mut Vec<Spawn>,
        actions: &mut Vec<ActionTiming>,
    ) -> Result<()> {
        if self.budget.should_stop() {
            bail!("interrupted")
        }
        let params = self.catalog.layout.flags(self.buf, action)?;
        if !self.stage.rules.group_enabled(params.hidden) {
            return Ok(());
        }
        if params.random {
            let valid = self.selected.context("random_spawn_group")?;
            if !valid.contains(&location) {
                return Ok(());
            }
            // 空键也是公开的随机选项，选中时不生成敌人。
            if action.i64("ActionType").unwrap_or_default() == 0
                && action.str("Key").unwrap_or_default().is_empty()
            {
                self.stage
                    .warnings
                    .insert("blank_spawn_as_empty_choice".into());
                return Ok(());
            }
        }

        // 选中的非刷怪动作也会延长当前片段。
        let count = usize::try_from(action.i64("Count").unwrap_or_default())?;
        ensure!(count <= MAX_SPAWNS, "too_many_spawns");
        let kind = action.i64("ActionType").unwrap_or_default();
        let delay = Delay::from_seconds(action.f32("PreDelay").unwrap_or_default() + overlap)?;
        let gap = if kind == 0 && count > 1 {
            Delay::read(action, "Interval")?
        } else {
            Delay::from_seconds(0.)?
        };
        let first = start.after(delay, 1);
        // Scheduler._DealAction 只有 SPAWN 按 Count 展开，路线提示固定两次，其他指令各排一次。
        let last = match kind {
            0 => first.after(gap, count.saturating_sub(1) as u32),
            1 => first.after(Delay::from_seconds(0.3)?, 1),
            _ => first,
        };
        ensure!(last.nominal <= MAX_TIME, "wave_schedule_too_long");
        cursor.nominal = cursor.nominal.max(last.nominal);
        cursor.countdown = cursor.countdown.max(last.countdown);
        actions.push(ActionTiming {
            fragment: location.1,
            index: location.2,
            kind,
            count,
            start: start.nominal,
            delay: delay.nominal,
            gap: gap.nominal,
            delay_seconds: action.f32("PreDelay").unwrap_or_default(),
            interval_seconds: action.f32("Interval").unwrap_or_default(),
            birth_delay: 0.,
            script_key: matches!(kind, 6 | 8 | 9 | 10)
                .then(|| action.nonempty_str("Key").map(str::to_owned))
                .flatten(),
            trigger_tick: None,
            countdown_start: start.countdown,
            countdown_delay: delay.countdown,
            countdown_gap: gap.countdown,
            auto_preview_route: action.bool("AutoPreviewRoute").unwrap_or_default(),
            block_fragment: params.block,
            auto_display_enemy_info: action.bool("AutoDisplayEnemyInfo").unwrap_or_default(),
        });
        match kind {
            0 => {}
            1 | 2 | 4 | 5 | 7 | 11 | 13 => return Ok(()),
            6 | 8 | 10 => return Ok(()),
            9 => {
                let key = action
                    .nonempty_str("Key")
                    .context("missing_battle_event_name")?;
                if key == "WaitBase"
                    && let Some(sandbox) = &self.stage.sandbox
                {
                    if params.block && sandbox.base_placed_tick.is_none() {
                        self.stage
                            .warnings
                            .insert("sandbox_missing_base_placement_tick".into());
                    }
                } else {
                    ensure!(
                        !params.block
                            || self.stage.sandbox.is_some() && key == "battle_event_prts_error",
                        "interactive_action"
                    );
                    self.stage
                        .warnings
                        .insert(format!("battle_event:{key}:effect_not_simulated"));
                }
                return Ok(());
            }
            _ => bail!("interactive_action"),
        }
        ensure!(
            count > 0 && self.stage.expected + count <= MAX_SPAWNS,
            "invalid_spawn_count"
        );
        ensure!(
            action.bool("ManagedByScheduler").unwrap_or_default() && !params.nonstandard,
            "nonstandard_spawn"
        );
        let enemy = self.enemy(action.str("Key").context("missing_enemy")?)?;
        let unit = &self.stage.enemies[enemy];
        if (params.unharmful || unit.not_count) && !unit.known_allegiance {
            bail!("enemy:{}:unknown_target_allegiance", unit.id);
        }
        if !unit.not_count {
            self.stage.required_total += count;
            // 扣除零点生命仍是进门。只有本次出场的无害标志才能免除警报和漏敌判定。
            if !params.unharmful && !unit.civilian() && unit.life == Some(0) {
                self.stage
                    .warnings
                    .insert("bonus_targets_required_for_perfect".into());
            }
        }
        let track = self.track(action, unit.rooted, !unit.can_exit)?;
        let unit = &self.stage.enemies[enemy];
        if unit.airborne != self.stage.tracks[track].air {
            self.stage
                .warnings
                .insert(format!("enemy:{}:motion_route_mismatch:{track}", unit.id));
        }
        let start_cell = self.stage.tracks[track].nodes[0].cell;
        let advance_seconds = unit
            .motion
            .filter(|m| {
                !m.only_delay_on_tile_start
                    || self
                        .stage
                        .board
                        .tiles
                        .get(usize::from(start_cell))
                        .is_some_and(|tile| tile.origin)
            })
            .and_then(|m| m.delay_to_born)
            .unwrap_or_default();
        let advance = frames(advance_seconds)?;
        actions.last_mut().unwrap().birth_delay = advance_seconds;
        let nominal = !self.stage.identity.spawn_clock.countdown();
        for i in 0..count {
            let at = first.after(gap, i as u32);
            spawns.push(Spawn {
                ordinal: self.stage.expected,
                tick: if nominal { at.nominal } else { at.countdown },
                nominal_tick: at.nominal,
                countdown_tick: at.countdown,
                event_tick: at.nominal,
                reservation_tick: at.nominal,
                birth_delay: advance,
                fragment: if nominal {
                    start.nominal
                } else {
                    start.countdown
                },
                fragment_index: location.1,
                action_index: location.2,
                track,
                enemy,
                gate: params.gate,
                block_fragment: params.block,
                unharmful: params.unharmful,
            });
            self.stage.expected += 1;
        }
        Ok(())
    }

    fn enemy(&mut self, key: &str) -> Result<usize> {
        let stage = &mut self.stage;
        let id = stage.rules.replace.get(key).map_or(key, String::as_str);
        if let Some(&index) = self.types.get(id) {
            return Ok(index);
        }
        let index = stage.enemies.len();
        let level = stage
            .sandbox
            .as_ref()
            .and_then(|v| v.rush.iter().find(|p| p.enemy == id))
            .map(|p| p.level);
        let mut enemy = Enemy::load(
            &self.catalog.pkg,
            self.row,
            &stage.rules,
            id,
            level,
            self.scale,
            &mut stage.warnings,
        )
        .map_err(|e| anyhow::anyhow!("enemy:{id}:{e:#}"))?;
        if stage
            .sandbox
            .as_ref()
            .is_some_and(|n| n.scope == Scope::Base)
        {
            enemy.not_count = true;
            enemy.known_allegiance = true;
            enemy.attack = 0;
            enemy.untargetable = true;
            enemy.immune_damage = true;
            enemy.unblockable = true;
            enemy.can_exit = false;
        }
        enemy.motion = enemy
            .prefab
            .as_ref()
            .and_then(|key| self.catalog.motions.enemies.get(key))
            .copied();
        let rule = enemy.spawning;
        let fragments = enemy.abilities.dead_spawn;
        stage.enemies.push(enemy);
        self.types.insert(id.to_owned(), index);
        for child in rule
            .into_iter()
            .flat_map(super::enemy::Spawning::children)
            .chain(fragments.map(|r| r.child))
        {
            self.enemy(child)?;
        }
        Ok(index)
    }

    fn track(&mut self, action: Record<'_>, rooted: bool, no_exit: bool) -> Result<usize> {
        let (index, extra) = self.catalog.layout.route(self.buf, action)?;
        self.route(index, extra, rooted, no_exit)
    }
    fn route(&mut self, index: usize, extra: bool, rooted: bool, no_exit: bool) -> Result<usize> {
        if let Some(&n) = self.paths.get(&(index, extra, rooted, no_exit)) {
            return Ok(n);
        }
        let route = self
            .row
            .list(if extra { "ExtraRoutes" } else { "Routes" })
            .and_then(|r| r.table(index))
            .context("missing_route")?;
        let track = Track::load(
            &self.stage.board,
            route,
            self.free_roam || no_exit,
            rooted,
            &mut self.stage.warnings,
            self.budget,
        )?;
        self.geometry += track.nodes.len();
        ensure!(self.geometry <= MAX_GEOMETRY, "geometry_too_large");
        let n = self.stage.tracks.len();
        self.stage.tracks.push(track);
        self.paths.insert((index, extra, rooted, no_exit), n);
        Ok(n)
    }
}
