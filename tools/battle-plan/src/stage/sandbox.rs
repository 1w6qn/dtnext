use super::{Catalog, Entry, MAX_TIME, frames};
use crate::context::{BattleContext, RushSpawn};
use anyhow::{Context, Result, ensure};
use dtnext_data::{Record, record::key_values};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Scope {
    Zone,
    Room,
    Base,
}

#[derive(Debug, Serialize)]
struct BranchAction {
    phase: usize,
    action: usize,
    kind: i64,
    key: Option<String>,
    count: u32,
    delay: u32,
    interval: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<usize>,
    extra: bool,
    random: bool,
    hidden_group: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Sandbox {
    pub scope: Scope,
    pub base_placed_tick: Option<u32>,
    pub rush: Vec<RushSpawn>,
    branches: BTreeMap<String, Vec<BranchAction>>,
}

impl Sandbox {
    pub(super) fn read(
        e: &Entry,
        c: &Catalog,
        row: Record<'_>,
        buf: &[u8],
        ctx: &BattleContext,
        warnings: &mut BTreeSet<String>,
    ) -> Result<Option<Self>> {
        let input = ctx.sandbox_battle.as_ref();
        let scope = match e
            .mode
            .as_ref()
            .filter(|m| m.table() == "sandbox_perm_table")
            .map(|m| m.kind.as_str())
        {
            Some("SandboxV2StageData") => Scope::Zone,
            Some("SandboxV3SubStageData") => Scope::Room,
            Some("SandboxV3BasementUpdateData") => Scope::Base,
            _ => {
                ensure!(input.is_none(), "sandbox_input_outside_sandbox");
                return Ok(None);
            }
        };
        let base_placed_tick = input.and_then(|v| v.base_placed_tick);
        if let Some(t) = base_placed_tick {
            ensure!(
                scope == Scope::Room && t <= MAX_TIME,
                "invalid_base_placement_time"
            );
            ensure!(
                row.records("Waves")
                    .flat_map(|w| w.records("Fragments"))
                    .flat_map(|f| f.records("Actions"))
                    .any(|a| a.i64("ActionType") == Some(9) && a.str("Key") == Some("WaitBase")),
                "no_base_placement_event"
            );
        }
        let rush = if let Some(input) = input {
            ensure!(
                scope == Scope::Zone || input.rush_group.is_none(),
                "rush_requires_sandbox_v2_zone"
            );
            input.rush_plan(c, e, row, buf)?
        } else {
            vec![]
        };
        match scope {
            Scope::Zone => {
                warnings.insert("sandbox_zone_base_state_and_objective_not_simulated".into());
                if !rush.is_empty() {
                    warnings
                        .insert("sandbox_rush_route_choice_and_remaining_timing_unverified".into());
                    warnings.insert(
                        "sandbox_rush_environment_and_rift_replacements_not_simulated".into(),
                    );
                }
            }
            Scope::Room => {
                warnings.insert(
                    "sandbox_room_parent_objective_and_cross_room_routes_not_simulated".into(),
                );
            }
            Scope::Base => {
                warnings.insert("sandbox_basement_npc_patrol_and_objective_not_simulated".into());
            }
        }
        let mut branches = BTreeMap::new();
        for (id, br) in key_values(row.list("Branches")) {
            let mut data = Vec::new();
            for (phase, p) in br.records("Phases").enumerate() {
                for (action, a) in p.records("Actions").enumerate() {
                    let kind = a.i64("ActionType").unwrap_or_default();
                    let (route, extra) = if kind == 0 {
                        let (r, extra) = c.layout.route(buf, a)?;
                        let extra = extra
                            || row.list("Routes").is_none_or(|v| v.is_empty())
                                && row.list("ExtraRoutes").is_some_and(|v| r < v.len());
                        (Some(r), extra)
                    } else {
                        (None, false)
                    };
                    let flags = c.layout.flags(buf, a)?;
                    data.push(BranchAction {
                        phase,
                        action,
                        kind,
                        route,
                        extra,
                        key: a.nonempty_str("Key").map(str::to_owned),
                        count: a
                            .i64("Count")
                            .unwrap_or_default()
                            .try_into()
                            .context("invalid_sandbox_branch_count")?,
                        delay: frames(a.f32("PreDelay").unwrap_or_default())?,
                        interval: frames(a.f32("Interval").unwrap_or_default())?,
                        random: flags.random,
                        hidden_group: flags.hidden.map(str::to_owned),
                    });
                }
            }
            ensure!(
                branches.insert(id.to_owned(), data).is_none(),
                "duplicate_sandbox_branch"
            );
        }
        Ok(Some(Self {
            scope,
            base_placed_tick,
            rush,
            branches,
        }))
    }
    pub(super) fn missing_schedule(&self) -> &'static str {
        match self.scope {
            Scope::Zone => "sandbox_missing_rush_group_or_zone_state",
            Scope::Room if self.branches.is_empty() => "sandbox_missing_room_objectives",
            Scope::Room => "sandbox_missing_room_branch_triggers",
            Scope::Base => "sandbox_basement_without_active_npc",
        }
    }
}
