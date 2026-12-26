use super::{Catalog, Enemy, MAX_TIME, Spawn, Stage, Track, Wave, frames};
use crate::variants::Location;
use anyhow::{Context, Result, bail, ensure};
use dtnext_data::Record;
use dtnext_plan_stream::Budget;
use std::collections::{BTreeMap, BTreeSet};

const MAX_SPAWNS: usize = 8192;
const MAX_GEOMETRY: usize = 500_000;

pub(super) fn load(
    stage: &mut Stage,
    catalog: &Catalog,
    row: Record<'_>,
    buf: &[u8],
    selected: Option<&BTreeSet<Location>>,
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
    scale: f32,
    types: BTreeMap<String, usize>,
    paths: BTreeMap<(usize, bool), usize>,
    geometry: usize,
}

impl Loader<'_> {
    fn schedule(&mut self) -> Result<()> {
        let mut schedule = self.row.records("Waves").peekable();
        while let Some(w) = schedule.next() {
            let mut spawns = vec![];
            let mut cursor = frames(w.f32("PreDelay").unwrap_or_default())?;
            for (fi, frag) in w.records("Fragments").enumerate() {
                let start = cursor
                    .checked_add(frames(frag.f32("PreDelay").unwrap_or_default())?)
                    .context("wave_time_overflow")?;
                cursor = start;
                for (ai, a) in frag.records("Actions").enumerate() {
                    let location = (self.stage.waves.len(), fi, ai);
                    self.action(location, a, start, &mut cursor, &mut spawns)?;
                }
            }
            let wait = w.f32("MaxTimeWaitingForNextWave").unwrap_or(-1.);
            let max_wait = if wait >= 0.0 {
                Some(frames(wait)?)
            } else {
                None
            };
            let delay = w.f32("PostDelay").unwrap_or_default();
            let post = if delay == -1.0 {
                ensure!(schedule.peek().is_none(), "interactive_wave_gate");
                self.stage.warnings.insert("terminal_delay_sentinel".into());
                0
            } else {
                frames(delay)?
            };
            spawns.sort_by_key(|s| (s.tick, s.ordinal));
            self.stage.waves.push(Wave {
                spawns,
                earliest: cursor,
                max_wait,
                post,
            });
        }
        ensure!(self.stage.expected > 0, "no_static_spawns");
        Ok(())
    }

    fn action(
        &mut self,
        location: Location,
        action: Record<'_>,
        start: u32,
        cursor: &mut u32,
        spawns: &mut Vec<Spawn>,
    ) -> Result<()> {
        if self.budget.should_stop() {
            bail!("interrupted")
        }
        let params = self.catalog.layout.flags(self.buf, action)?;
        if let Some(group) = params.hidden
            && !self
                .stage
                .rules
                .hidden
                .get(group)
                .copied()
                .unwrap_or_default()
        {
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
        let delay = frames(action.f32("PreDelay").unwrap_or_default())?;
        let gap = frames(action.f32("Interval").unwrap_or_default())?;
        let first = start.saturating_add(delay);
        let last = first.saturating_add(gap.saturating_mul(count.saturating_sub(1) as u32));
        ensure!(last <= MAX_TIME, "wave_schedule_too_long");
        *cursor = (*cursor).max(last);
        match action.i64("ActionType").unwrap_or_default() {
            0 => {}
            1 | 2 | 4 | 5 | 7 | 11 | 13 => return Ok(()),
            6 | 8 | 10 => {
                self.stage
                    .warnings
                    .insert("scripted_devices_not_simulated".into());
                return Ok(());
            }
            _ => bail!("interactive_action"),
        }
        ensure!(
            count > 0 && self.stage.expected + count <= MAX_SPAWNS,
            "invalid_spawn_count"
        );
        ensure!(!params.block, "blocking_fragment");
        ensure!(!params.unharmful, "protected_or_unharmful_target");
        ensure!(
            action.bool("ManagedByScheduler").unwrap_or_default() && !params.nonstandard,
            "nonstandard_spawn"
        );
        let enemy = self.enemy(action.str("Key").context("missing_enemy")?)?;
        let track = self.track(action)?;
        for i in 0..count {
            spawns.push(Spawn {
                ordinal: self.stage.expected,
                tick: first + gap * i as u32,
                fragment: start,
                track,
                enemy,
                gate: params.gate,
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
        stage.enemies.push(Enemy::load(
            &self.catalog.pkg,
            self.row,
            &stage.rules,
            id,
            self.scale,
            &mut stage.warnings,
        )?);
        self.types.insert(id.to_owned(), index);
        Ok(index)
    }

    fn track(&mut self, action: Record<'_>) -> Result<usize> {
        let (index, extra) = self.catalog.layout.route(self.buf, action)?;
        if let Some(&n) = self.paths.get(&(index, extra)) {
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
            &mut self.stage.warnings,
            self.budget,
        )?;
        self.geometry += track.nodes.len();
        ensure!(self.geometry <= MAX_GEOMETRY, "geometry_too_large");
        let n = self.stage.tracks.len();
        self.stage.tracks.push(track);
        self.paths.insert((index, extra), n);
        Ok(n)
    }
}
