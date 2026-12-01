//! 同一存档、内容包和时间窗下对比独立的基建方案。
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use dtnext_data::Package;
use dtnext_shard::base_plan;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::{Args, load_options};

#[derive(Clone)]
struct Metrics {
    net_lmd: i64,
    net_exp: i64,
    net_orundum: i64,
    end_gold_bars: i64,
    drones_spent: i64,
    settlement_visits: i64,
    visits_with_actions: i64,
    staff_room_changes: i64,
    orundum_materials_spent: BTreeMap<String, i64>,
}

impl Metrics {
    fn json(&self) -> Value {
        json!({
            "netLmd": self.net_lmd,
            "netExp": self.net_exp,
            "netOrundum": self.net_orundum,
            "endGoldBars": self.end_gold_bars,
            "dronesSpent": self.drones_spent,
            "settlementVisits": self.settlement_visits,
            "visitsWithActions": self.visits_with_actions,
            "staffRoomChanges": self.staff_room_changes,
            "orundumMaterialsSpent": self.orundum_materials_spent,
        })
    }

    fn from_plan(plan: &Value) -> Result<Self> {
        let best = &plan["best"];
        let number = |key: &str| {
            best[key]
                .as_i64()
                .with_context(|| format!("missing planner metric {key}"))
        };
        let shifts = best["shifts"]
            .as_array()
            .context("missing planner shifts")?;
        let mut visits = BTreeSet::new();
        let mut settlement_visits = 0;
        let mut staff_room_changes = 0i64;
        for shift in shifts {
            let has_actions = |key: &str| shift[key].as_array().is_some_and(|a| !a.is_empty());
            if has_actions("actionsAtStart") {
                visits.insert(shift["from"].as_i64().context("missing shift start")?);
            }
            if has_actions("operationsAtEnd") {
                visits.insert(shift["through"].as_i64().context("missing shift end")?);
            }
            settlement_visits += i64::from(shift["visitAtEnd"].as_bool() == Some(true));
            staff_room_changes = staff_room_changes.saturating_add(
                shift["staffRoomsChanged"]
                    .as_i64()
                    .context("missing staff change count")?,
            );
        }
        Ok(Self {
            net_lmd: number("netLmd")?,
            net_exp: number("netExp")?,
            net_orundum: number("netOrundum")?,
            end_gold_bars: number("endGoldBars")?,
            drones_spent: number("dronesSpent")?,
            settlement_visits,
            visits_with_actions: visits.len() as i64,
            staff_room_changes,
            orundum_materials_spent: serde_json::from_value(best["orundumMaterialsSpent"].clone())
                .context("missing planner material totals")?,
        })
    }

    fn minus(&self, reference: &Self) -> Self {
        let totals = &self.orundum_materials_spent;
        let baseline = &reference.orundum_materials_spent;
        let materials: BTreeSet<_> = totals.keys().chain(baseline.keys()).collect();
        Self {
            net_lmd: self.net_lmd.saturating_sub(reference.net_lmd),
            net_exp: self.net_exp.saturating_sub(reference.net_exp),
            net_orundum: self.net_orundum.saturating_sub(reference.net_orundum),
            end_gold_bars: self.end_gold_bars.saturating_sub(reference.end_gold_bars),
            drones_spent: self.drones_spent.saturating_sub(reference.drones_spent),
            settlement_visits: self
                .settlement_visits
                .saturating_sub(reference.settlement_visits),
            visits_with_actions: self
                .visits_with_actions
                .saturating_sub(reference.visits_with_actions),
            staff_room_changes: self
                .staff_room_changes
                .saturating_sub(reference.staff_room_changes),
            orundum_materials_spent: materials
                .into_iter()
                .filter_map(|id| {
                    let delta = totals
                        .get(id)
                        .copied()
                        .unwrap_or(0)
                        .saturating_sub(baseline.get(id).copied().unwrap_or(0));
                    (delta != 0).then(|| (id.clone(), delta))
                })
                .collect(),
        }
    }
}

pub(super) fn run(
    args: &Args,
    reference_path: &Path,
    state: &PlayerState,
    package: &Package,
) -> Result<Value> {
    ensure!(
        args.compare.len() <= 7,
        "compare at most 8 configurations including --config"
    );
    let mut reference_options = load_options(Some(reference_path))?;
    args.apply_overrides(&mut reference_options);
    let mut reference = None;
    let mut rows = Vec::new();
    let mut window = None;
    let mut failures = 0;

    for (index, path) in std::iter::once(reference_path)
        .chain(args.compare.iter().map(|p| p.as_path()))
        .enumerate()
    {
        let build = || -> Result<Value> {
            let mut options = if index == 0 {
                reference_options.clone()
            } else {
                load_options(Some(path))?
            };
            args.apply_overrides(&mut options);
            // 共用基准起点和时长，不把三个日历跑成三个不同的业务窗口。
            options.start = reference_options.start;
            options.hours = reference_options.hours;
            base_plan::solve(state, package, options)
        };
        match build().and_then(|plan| {
            let metrics = Metrics::from_plan(&plan)?;
            Ok((plan, metrics))
        }) {
            Ok((plan, metrics)) => {
                if index == 0 {
                    reference = Some(metrics.clone());
                }
                window.get_or_insert_with(|| (plan["startTs"].clone(), plan["endTs"].clone()));
                let mut row = json!({
                    "config":path, "reference":index == 0, "status":"ok",
                    "summary":metrics.json(),
                    "deltaFromReference":reference.as_ref().map(|r| metrics.minus(r).json()),
                    "effectiveConfiguration":plan["configuration"],
                });
                if args.compare_details {
                    row["plan"] = plan;
                }
                rows.push(row);
            }
            Err(error) => {
                failures += 1;
                rows.push(json!({
                    "config":path, "reference":index == 0, "status":"error",
                    "error":format!("{error:#}"),
                }));
            }
        }
    }
    let (start, end) = window.unwrap_or_default();
    Ok(json!({
        "method":"base_plan_comparison",
        "status": if failures == 0 {"ok"} else if failures == rows.len() {"error"} else {"partial"},
        "contentHash":package.content_hash, "startTs":start, "endTs":end,
        "hours":reference_options.hours, "referenceConfig":reference_path,
        "results":rows,
    }))
}
