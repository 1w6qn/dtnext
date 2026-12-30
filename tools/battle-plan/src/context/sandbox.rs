use crate::{
    Catalog, Entry,
    stage::{MAX_TIME, frames},
};
use anyhow::{Context, Result, ensure};
use dtnext_data::Record;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, btree_map::Entry as RouteEntry};

#[derive(Default, Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, deny_unknown_fields)]
pub struct SandboxBattle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_placed_tick: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rush_group: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub rush_routes: BTreeMap<String, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rush_remaining: Option<Vec<u32>>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct RushSpawn {
    pub enemy: String,
    pub level: usize,
    pub branch: String,
    pub route: usize,
    pub tick: u32,
    pub branch_delay: u32,
    pub row: usize,
    pub ordinal: u32,
}

impl SandboxBattle {
    pub(super) fn validate(&self) -> Result<()> {
        if let Some(id) = &self.rush_group {
            ensure!(
                self.base_placed_tick.is_none(),
                "mixed_sandbox_battle_modes"
            );
            ensure!(!id.is_empty(), "empty_rush_group");
        } else {
            ensure!(
                self.rush_routes.is_empty() && self.rush_remaining.is_none(),
                "missing_rush_group"
            );
        }
        Ok(())
    }

    pub(crate) fn rush_plan(
        &self,
        c: &Catalog,
        entry: &Entry,
        level: Record<'_>,
        bytes: &[u8],
    ) -> Result<Vec<RushSpawn>> {
        let Some(id) = self.rush_group.as_deref() else {
            return Ok(Vec::new());
        };
        let topic = entry
            .mode
            .as_ref()
            .and_then(|m| {
                m.path
                    .strip_prefix("sandbox_perm_table/Detail/SandboxV2TemplateData/")
            })
            .and_then(|p| p.split_once("/Value/StageData/"))
            .map(|(topic, _)| topic)
            .context("rush_outside_sandbox_v2_stage")?;
        let rush = c
            .pkg
            .root("sandbox_perm_table")
            .and_then(|r| r.table("Detail"))
            .and_then(|r| r.dict_record("SandboxV2TemplateData", topic))
            .and_then(|r| r.table("RushEnemyData"))
            .context("missing_rush_enemy_data")?;
        let mut groups = rush
            .records("RushEnemyGroupConfigs")
            .flat_map(|r| r.records("Value"))
            .filter(|g| g.nonempty_str("EnemyGroupKey") == Some(id));
        let group = groups
            .next()
            .with_context(|| format!("unknown_rush_group:{id}"))?;
        ensure!(groups.next().is_none(), "ambiguous_rush_group:{id}");
        ensure!(
            group.list("DynamicEnemy").is_some_and(|v| v.is_empty()),
            "dynamic_rush_group:{id}"
        );
        let army = group
            .list("Enemy")
            .filter(|v| !v.is_empty())
            .context("missing_rush_enemies")?;
        if let Some(counts) = &self.rush_remaining {
            ensure!(
                counts.len() == army.len(),
                "rush_remaining_length:expected={}",
                army.len()
            );
        }
        let mut routes = BTreeMap::new();
        let mut plan = Vec::new();
        for row in 0..army.len() {
            let unit = army.table(row).context("invalid_rush_enemy")?;
            let enemy = unit
                .nonempty_str("EnemyKey")
                .context("missing_rush_enemy_key")?;
            let branch = unit
                .nonempty_str("BranchId")
                .context("missing_rush_branch_id")?;
            let rank = enemy_level(rush, enemy)?;
            let full = u32::try_from(unit.i64("Count").context("missing_rush_count")?)?;
            let count = self
                .rush_remaining
                .as_ref()
                .map_or(full, |counts| counts[row]);
            ensure!(full > 0 && count <= full, "invalid_rush_remaining:{row}");
            if count == 0 {
                continue;
            }
            let (route, branch_delay) = match routes.entry(branch) {
                RouteEntry::Occupied(e) => *e.get(),
                RouteEntry::Vacant(e) => *e.insert(select_route(
                    c,
                    level,
                    bytes,
                    branch,
                    self.rush_routes.get(branch).copied(),
                )?),
            };
            let start = frames(unit.f32("PreDelay").context("missing_rush_pre_delay")?)?;
            let interval = frames(unit.f32("Interval").context("missing_rush_interval")?)?;
            for ordinal in 0..count {
                let tick = interval
                    .checked_mul(ordinal)
                    .and_then(|offset| start.checked_add(offset))
                    .filter(|&t| t <= MAX_TIME)
                    .context("rush_time_overflow")?;
                plan.push(RushSpawn {
                    enemy: enemy.to_owned(),
                    level: rank,
                    branch: branch.to_owned(),
                    route,
                    tick,
                    branch_delay,
                    row,
                    ordinal,
                });
            }
        }
        for key in self.rush_routes.keys() {
            ensure!(routes.contains_key(key.as_str()), "unused_rush_route:{key}");
        }
        plan.sort_by_key(|s| (s.tick, s.row, s.ordinal));
        Ok(plan)
    }
}

fn enemy_level(rush: Record<'_>, enemy: &str) -> Result<usize> {
    let mut levels = rush
        .records("RushEnemyDbRef")
        .filter(|r| r.nonempty_str("Id") == Some(enemy))
        .map(|r| r.i64("Level"));
    let level = levels
        .next()
        .flatten()
        .with_context(|| format!("missing_rush_enemy_level:{enemy}"))?;
    ensure!(
        levels.all(|v| v == Some(level)),
        "ambiguous_rush_enemy_level:{enemy}"
    );
    Ok(usize::try_from(level)?)
}

fn select_route(
    c: &Catalog,
    level: Record<'_>,
    bytes: &[u8],
    branch: &str,
    selected: Option<usize>,
) -> Result<(usize, u32)> {
    let mut rows = level
        .records("Branches")
        .filter(|r| r.nonempty_str("Key") == Some(branch));
    let phases = rows
        .next()
        .and_then(|r| r.table("Value"))
        .and_then(|r| r.list("Phases"))
        .with_context(|| format!("missing_rush_branch:{branch}"))?;
    ensure!(
        rows.next().is_none() && phases.len() == 1,
        "ambiguous_rush_branch:{branch}"
    );
    let phase = phases.table(0).context("missing_rush_phase")?;
    ensure!(
        phase.f32("PreDelay") == Some(0.),
        "unsupported_rush_phase_delay:{branch}"
    );
    let actions = phase
        .list("Actions")
        .filter(|v| !v.is_empty())
        .context("missing_rush_actions")?;
    let mut choices = BTreeMap::new();
    let mut random_group = None;
    for i in 0..actions.len() {
        let action = actions.table(i).context("invalid_rush_action")?;
        let flags = c.layout.flags(bytes, action)?;
        ensure!(
            action.i64("ActionType") == Some(0)
                && action.bool("ManagedByScheduler") == Some(true)
                && action.str("Key") == Some("")
                && action.i64("Count") == Some(1)
                && flags.hidden.is_none()
                && flags.pack.is_none()
                && flags.gate
                && !flags.unharmful
                && !flags.nonstandard
                && !flags.block,
            "unsupported_rush_placeholder:{branch}:{i}"
        );
        if actions.len() > 1 || flags.random {
            let group = flags.group.context("missing_rush_route_group")?;
            ensure!(
                *random_group.get_or_insert(group) == group && c.layout.weight(bytes, action)? > 0,
                "ambiguous_rush_route_group:{branch}"
            );
        }
        let (index, extra) = c.layout.route(bytes, action)?;
        // 紧凑布局不包含 UseExtraRoute。主路线为空时才能从唯一存在的路线表推定。
        ensure!(
            (extra
                || level
                    .table_list_or_empty("Routes")
                    .is_some_and(|v| v.is_empty()))
                && level
                    .list("ExtraRoutes")
                    .and_then(|r| r.table(index))
                    .is_some(),
            "ambiguous_rush_route_table:{branch}:{index}"
        );
        let delay = frames(action.f32("PreDelay").context("missing_rush_route_delay")?)?;
        ensure!(
            choices.insert(index, delay).is_none(),
            "duplicate_rush_route:{branch}:{index}"
        );
    }
    if let Some(index) = selected {
        let delay = choices
            .get(&index)
            .with_context(|| format!("invalid_rush_route:{branch}:{index}"))?;
        return Ok((index, *delay));
    }
    ensure!(
        choices.len() == 1,
        "rush_route_required:{branch}:{:?}",
        choices.keys()
    );
    choices.pop_first().context("missing_rush_route")
}
