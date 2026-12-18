use std::collections::BTreeSet;

use dtnext_data::Package;
use dtnext_rules_core::medal::{
    ensure_medal_entry, entry_done, mark_pending_finished, medal_defs, param_num, saved_progress,
    settle_collection_defs, MedalDef,
};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::RuleError;

pub(super) fn record_season(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    cleared_mode: &str,
    bands: usize,
    bonds: usize,
    band_badges: usize,
) -> Result<(), RuleError> {
    record_medals(
        state,
        package,
        now,
        activity,
        Event::Simulation {
            mode: cleared_mode,
            bands,
            bonds,
            band_badges,
            upgrades: 0,
            bond_layers: &[],
        },
    )
}

pub(super) struct PermFacts<'a> {
    pub cleared_mode: &'a str,
    pub upgrades: i64,
    pub active_bonds: &'a [(&'a str, i64)],
    pub bond_layers: &'a [(&'a str, i64)],
}

pub(super) fn record_perm(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    season: &Value,
    facts: PermFacts<'_>,
) -> Result<(), RuleError> {
    let mut bands = 0;
    let mut band_badges = 0;
    let mut bond_count = 0;
    if !facts.cleared_mode.is_empty() {
        if let Some(Value::Object(records)) = state.get(&["autochessPerm", "seasons", activity, "band"]) {
            for (id, row) in records {
                let Some(band) = season["bandDataListDict"].get(&id) else {
                    continue;
                };
                let passes = row["passCnt"].as_i64().unwrap_or(0);
                if passes > 0 {
                    bands += 1;
                    if band["victorCount"].as_i64().is_some_and(|n| n > 0 && passes >= n) {
                        band_badges += 1;
                    }
                }
            }
        }
        let path = ["dnExt", "autochessPerm", activity, "clearedBonds"];
        let saved = state.get(&path);
        let mut bonds: BTreeSet<&str> = saved
            .as_ref()
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let before = bonds.len();
        bonds.extend(
            facts
                .active_bonds
                .iter()
                .filter_map(|&(id, _)| (!matches!(id, "" | "emptyShip" | "cooperateShip")).then_some(id)),
        );
        if bonds.len() != before {
            state.set_value(&path, json!(bonds))?;
        }
        bond_count = bonds.len();
    }
    record_medals(
        state,
        package,
        now,
        activity,
        Event::Simulation {
            mode: facts.cleared_mode,
            bands,
            bonds: bond_count,
            band_badges,
            upgrades: facts.upgrades,
            bond_layers: facts.bond_layers,
        },
    )
}

pub(super) fn record_perm_spend(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    price: i64,
) -> Result<(), RuleError> {
    record_medals(state, package, now, activity, Event::Spend(price))
}

pub(super) fn record_perm_objectives(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
) -> Result<(), RuleError> {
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
) -> Result<(), RuleError> {
    settle(state, package, now, activity, |state, def| {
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
                target = param_num(&def.params, 2, 0);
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

/// 各期单独判定模板和目标值，按表顺序返回本次达成的勋章，再追加集齐章。
pub(in crate::multiplayer) fn settle(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity: &str,
    progress: impl Fn(&mut PlayerState, &MedalDef) -> Option<(i64, i64)>,
) -> Result<Vec<String>, RuleError> {
    let defs = medal_defs(package, now);
    let mut finished = Vec::new();
    for def in defs
        .iter()
        .filter(|def| def.params.first().is_some_and(|id| id == activity))
    {
        let id = def.id.as_str();
        if entry_done(state, id) {
            continue;
        }
        let Some((current, target)) = progress(state, def) else {
            continue;
        };
        if target <= 0 {
            continue;
        }
        let current = current.min(target);
        ensure_medal_entry(state, id)?;
        state.set_value(&["medal", "medals", id, "val"], json!([[current, target]]))?;
        if current >= target {
            state.set_i64(&["medal", "medals", id, "fts"], now)?;
            finished.push(def.id.clone());
        }
    }
    if !finished.is_empty() {
        let collections = settle_collection_defs(state, &defs, now, finished.iter().cloned().collect())?;
        finished.extend(collections);
        mark_pending_finished(state, &finished);
    }
    Ok(finished)
}
