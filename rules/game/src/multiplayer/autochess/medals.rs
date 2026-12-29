use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::medal::{param_num, saved_progress};
use crate::medal_progress::settle_activity_progress;

use super::{legacy, progression::MissionFacts, season::state_path};

#[derive(Clone, Copy)]
pub(super) enum Simulation<'a> {
    Legacy { band_id: &'a str },
    Permanent { upgrades: i64, bond_layers: &'a [(&'a str, i64)] },
}

fn record_cleared<'a>(
    state: &mut PlayerState,
    simulation: Simulation<'_>,
    activity: &str,
    field: &str,
    additions: impl IntoIterator<Item = &'a str>,
) -> RuleResult<usize> {
    let root = match simulation {
        Simulation::Legacy { .. } => legacy::SHARED,
        Simulation::Permanent { .. } => "autochessPerm",
    };
    let path = ["dnExt", root, activity, field];
    let saved = state.get(&path).unwrap_or_default();
    let mut ids: BTreeSet<_> = saved.array_items().filter_map(Value::as_str).collect();
    let before = ids.len();
    for id in additions {
        if !id.is_empty() {
            ids.insert(id);
        }
    }
    if matches!(simulation, Simulation::Legacy { .. }) || ids.len() != before {
        state.set_value(&path, json!(ids))?;
    }
    Ok(ids.len())
}

pub(super) fn record_simulation(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    season: &Value,
    mission: &MissionFacts<'_>,
    simulation: Simulation<'_>,
) -> RuleResult {
    let mut bands = 0;
    let mut band_badges = 0;
    let mut bonds = 0;
    if mission.cleared {
        // 历史赛季的 passCnt 跨期继承，当期通关策略单独去重。
        if let Simulation::Legacy { band_id } = simulation {
            bands = record_cleared(state, simulation, activity, "clearedBands", [band_id])?;
        }
        let active = mission.active_bonds.iter()
            .filter_map(|&(id, _)| (!matches!(id, "emptyShip" | "cooperateShip")).then_some(id));
        bonds = record_cleared(state, simulation, activity, "clearedBonds", active)?;
        if let Some(Value::Object(records)) = state.get(&state_path(activity, &["band"])) {
            for (id, row) in records {
                let band = some_or!(season["bandDataListDict"].get(&id), continue);
                let passes = row["passCnt"].i64_or_zero();
                if matches!(simulation, Simulation::Permanent { .. }) && passes > 0 {
                    bands += 1;
                }
                if band["victorCount"].as_i64().is_some_and(|n| n > 0 && passes >= n) {
                    band_badges += 1;
                }
            }
        }
    }
    let (upgrades, bond_layers) = match simulation {
        Simulation::Legacy { .. } => (0, &[][..]),
        Simulation::Permanent { upgrades, bond_layers } => (upgrades, bond_layers),
    };
    record_medals(
        state,
        package,
        now,
        activity,
        Event::Simulation {
            mode: if mission.cleared { mission.mode_id } else { "" },
            bands,
            bonds,
            band_badges,
            upgrades,
            bond_layers,
        },
    )
}

pub(super) fn record_perm_spend(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    price: i64,
) -> RuleResult {
    record_medals(state, package, now, activity, Event::Spend(price))
}

pub(super) fn record_perm_objectives(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
) -> RuleResult {
    let received = state.get(&["autochessPerm", "seasons", activity, "missionPoint", "recv"]);
    let count = received.as_ref().and_then(Value::as_array).map_or(0, Vec::len);
    record_medals(state, package, now, activity, Event::Objectives(count))
}

#[derive(Clone, Copy)]
enum Event<'a> {
    Simulation {
        mode: &'a str,
        bands: usize,
        bonds: usize,
        band_badges: usize,
        upgrades: i64,
        bond_layers: &'a [(&'a str, i64)],
    },
    Spend(i64),
    Objectives(usize),
}

fn record_medals(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    event: Event<'_>,
) -> RuleResult {
    settle_activity_progress(state, package, now, activity, |state, def| {
        let previous = saved_progress(state, &def.id);
        let mut target = param_num(&def.params, 1, 0);
        let current = match (event, def.template.as_str()) {
            (
                Event::Simulation {
                    mode: cleared_mode, ..
                },
                "ActivityAutoChessPassGame",
            ) if !cleared_mode.is_empty()
                && def
                    .params
                    .get(2)
                    .is_some_and(|modes| modes.split(';').any(|mode| mode == cleared_mode)) =>
            {
                previous.saturating_add(1)
            }
            (Event::Simulation { band_badges, .. }, "ActivityAutoChessBandBadgeCount") => band_badges as i64,
            (Event::Simulation { bands, .. }, "ActivityAutoChessPassWithBandAccumulative") => bands as i64,
            (Event::Simulation { bonds, .. }, "ActivityAutoChessPassWithBondAccumulative") => bonds as i64,
            (Event::Spend(cost), "ActivityCoinCost") => {
                target = def.counter.as_ref()?.target?;
                previous.saturating_add(cost)
            }
            (Event::Objectives(count), "AutoChessMissionsSome") => count as i64,
            (Event::Simulation { upgrades, .. }, "ActivityAutoChessCharChessUpgrade") => {
                previous.saturating_add(upgrades)
            }
            (Event::Simulation { bond_layers, .. }, "AutoChessBondAtLeastLayer") => {
                let allowed = def.params.get(1)?;
                target = param_num(&def.params, 2, 0);
                let minimum = param_num(&def.params, 3, 0);
                allowed
                    .split(',')
                    .filter(|id| {
                        minimum > 0
                            && bond_layers
                                .iter()
                                .any(|(bond, level)| bond == id && *level >= minimum)
                    })
                    .count() as i64
            }
            _ => return None,
        };
        (current > previous).then_some((current, target))
    })?;
    Ok(())
}
