//! 同一存档、内容包和时间窗下对比独立的基建方案。
use std::path::Path;

use anyhow::{Result, ensure};
use dtnext_data::Package;
use crate::planner;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use super::{Args, load_options};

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
    let mut reference_options = load_options(Some(reference_path), args.preset.as_deref())?;
    args.apply_overrides(&mut reference_options);
    let mut reference = None;
    let mut rows = Vec::new();
    let mut window = None;
    let mut failures = 0;

    for (index, path) in std::iter::once(reference_path)
        .chain(args.compare.iter().map(|p| p.as_path()))
        .enumerate()
    {
        let build = || -> Result<planner::SolvedPlan> {
            let options = if index == 0 {
                reference_options.clone()
            } else {
                let mut options = load_options(Some(path), args.preset.as_deref())?;
                args.apply_overrides(&mut options);
                // 比较各自的日程时共用基准起点和时长。
                options.start = reference_options.start;
                options.hours = reference_options.hours;
                options
            };
            planner::solve(
                state,
                package,
                options,
                args.compare_details,
                planner::Check::None,
            )
        };
        match build() {
            Ok(plan) => {
                if index == 0 {
                    reference = Some(plan.summary.clone());
                }
                window.get_or_insert((plan.start, plan.end));
                let mut row = json!({
                    "config":path, "reference":index == 0, "status":"ok",
                    "summary":plan.summary,
                    "objectiveValue":plan.objective,
                    "evaluatedCandidates":plan.evaluated,
                    "deltaFromReference":reference.as_ref().map(|r| plan.summary.minus(r)),
                    "effectiveConfiguration":plan.configuration,
                });
                if let Some(details) = plan.details {
                    row["plan"] = details;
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
    let (start, end) = window.unzip();
    Ok(json!({
        "method":"base_plan_comparison",
        "status": if failures == 0 {"ok"} else if failures == rows.len() {"error"} else {"partial"},
        "contentHash":package.content_hash, "startTs":start, "endTs":end,
        "hours":reference_options.hours, "referenceConfig":reference_path,
        "results":rows,
    }))
}
