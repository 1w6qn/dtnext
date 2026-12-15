use std::{collections::BTreeMap, ffi::OsString, fs, path::PathBuf, process::ExitCode};

use anyhow::{Context, Result, ensure};
use clap::Parser;
use serde_json::{Value, json};

use crate::practice::{now_ns, read_sealed, write};

#[derive(Parser)]
#[command(
    name = "battle-solver revise",
    about = "在新目录封存撤退、再部署的原生试跑候选，保留原方案"
)]
struct Revision {
    #[arg(long)]
    from: PathBuf,
    #[arg(long)]
    run_dir: PathBuf,
    #[arg(long)]
    operator: String,
    #[arg(long)]
    retreat_at: f64,
    #[arg(long)]
    redeploy_at: Option<f64>,
    /// 再部署格及朝向，省略时沿用上次部署。
    #[arg(long, requires = "redeploy_at", requires_all = ["col", "direction"])]
    row: Option<u16>,
    #[arg(long, requires = "row")]
    col: Option<u16>,
    #[arg(long, requires = "row", value_parser = ["left", "right", "up", "down"])]
    direction: Option<String>,
}

pub fn run(args: impl Iterator<Item = OsString>) -> Result<ExitCode> {
    let args = Revision::try_parse_from(std::iter::once("revise".into()).chain(args))?;
    let mut parent = read_sealed(&args.from)?;
    let max_time = parent.request["maxSeconds"]
        .as_f64()
        .context("缺少时间预算")?;
    let max_actions = parent.request["maxActions"]
        .as_u64()
        .context("缺少动作预算")?;
    let actions = parent.plan["actions"].as_array_mut().context("缺少动作")?;
    let last = actions
        .iter()
        .rev()
        .find(|a| {
            a["charId"] == args.operator
                && a["at"].as_f64().is_some_and(|at| at < args.retreat_at)
                && a["type"] != "skill"
        })
        .filter(|a| a["type"] == "deploy")
        .context("撤退前没有该干员在场的部署记录")?
        .clone();
    actions.push(
        json!({"type":"retreat","charId":args.operator,"name":last["name"],
        "at":args.retreat_at,"row":last["row"],"col":last["col"]}),
    );
    if let Some(at) = args.redeploy_at {
        ensure!(at > args.retreat_at, "再部署必须晚于撤退");
        let mut next = last;
        next["at"] = json!(at);
        // The actual redeployment cost and cooldown are checked on the native card.
        next.as_object_mut().unwrap().remove("cost");
        if let (Some(row), Some(col), Some(direction)) = (args.row, args.col, &args.direction) {
            next["row"] = json!(row);
            next["col"] = json!(col);
            next["direction"] = json!(direction);
            next.as_object_mut().unwrap().remove("facing");
        }
        actions.push(next);
    }
    ensure!(actions.len() as u64 <= max_actions.min(128), "动作超出预算");
    ensure!(
        actions.iter().all(|a| a["at"]
            .as_f64()
            .is_some_and(|t| (0.0..=max_time).contains(&t))),
        "动作时间超出预算"
    );
    actions.sort_by(|a, b| {
        a["at"]
            .as_f64()
            .unwrap()
            .total_cmp(&b["at"].as_f64().unwrap())
    });
    let mut active = BTreeMap::new();
    for action in actions.iter() {
        let id = action["charId"].as_str().context("缺少干员")?;
        let tile = (action["row"].as_u64(), action["col"].as_u64());
        let valid = match action["type"].as_str() {
            Some("deploy") => {
                !active.values().any(|pos| *pos == tile) && active.insert(id, tile).is_none()
            }
            Some("retreat") => active.remove(id) == Some(tile),
            Some("skill") => active.contains_key(id),
            _ => false,
        };
        ensure!(valid, "动作冲突或开技时干员不在场：{action}");
    }
    parent.request["revision"] = json!({"parentPlanId":parent.plan_id,"actions":actions});
    parent.report["actions"] = json!(actions);
    parent.report["status"] = json!("candidate");
    parent.report["evaluations"] = json!(0);
    parent.report["prediction"] = Value::Null;
    parent.report["parentPlanId"] = json!(parent.plan_id);
    let dir = &args.run_dir;
    fs::create_dir(dir)?;
    parent.problem["requestSha256"] = json!(write(dir, "request.json", &parent.request)?);
    parent.plan["inputId"] = json!(write(dir, "input.json", &parent.problem)?);
    let summary = json!({"status":"candidate","planId":write(dir,"plan.json",&parent.plan)?,
        "reportSha256":write(dir,"report.json",&parent.report)?,"createdNs":now_ns()?.to_string()});
    write(dir, "solution.json", &summary)?;
    println!("{summary}");
    Ok(ExitCode::SUCCESS)
}
