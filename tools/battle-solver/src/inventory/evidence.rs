use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};

use crate::{
    input::read_json,
    practice::{self, Sealed},
};

fn folders(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

fn attempt(dir: &Path, sealed: &Sealed) -> Result<Value> {
    let req = read_json(&dir.join("attempt.json"))?;
    let result = read_json(&dir.join("result.json"))?;
    let id = req["attemptId"].as_str().context("缺少场次标识")?;
    let started = req["startedNs"].as_str().context("缺少开始时间")?;
    let pid = req["expectedPid"].as_u64().context("缺少进程标识")?;
    ensure!(
        started.parse::<u128>().is_ok()
            && id == practice::digest(format!("{}/{started}/{pid}", sealed.plan_id).as_bytes())
            && req["planId"] == sealed.plan_id
            && result["planId"] == sealed.plan_id
            && result["attemptId"] == id,
        "回执标识不一致"
    );
    let mut row = json!({
        "path":dir,"attemptId":id,"planId":sealed.plan_id,"rosterSha256":sealed.problem["rosterSha256"],
        "constraints":sealed.problem["constraints"],"goal":sealed.plan["goal"],
        "elapsedMs":result["elapsedMs"],"status":result["status"],"reason":result["reason"],
        "checkOnly":req["checkOnly"],"verified":false,"startedNs":started,
        "solveMs":sealed.solution["elapsedMs"],"evaluations":sealed.solution["evaluations"],
        "solveStatus":sealed.solution["status"],"speed":req["speed"],
        "withoutCrates":sealed.request["revision"]["withoutCrates"] == true,
        "parentPlanId":sealed.request["revision"]["parentPlanId"]
    });
    let initial = dir.join("initial.json");
    if !initial.try_exists()? && result["status"] != "replayed_match" {
        return Ok(row);
    }
    let raw = fs::read(initial)?;
    if !result["initialSha256"].is_null() {
        ensure!(
            result["initialSha256"] == practice::digest(&raw),
            "初战回执摘要不匹配"
        );
    }
    let initial: Value = serde_json::from_slice(&raw)?;
    let first = &initial["state"];
    for key in [
        "firstLeak",
        "firstDivergence",
        "seed",
        "battleId",
        "kills",
        "leaks",
        "life",
        "nativeRank",
        "clientResVersionChecked",
    ] {
        row[key] = first[key].clone();
    }
    let path = dir.join("replay.json");
    if result["status"] != "replayed_match" && !path.try_exists()? {
        return Ok(row);
    }
    let bytes = fs::read(path)?;
    ensure!(
        result
            .get("replaySha256")
            .is_none_or(|sha| sha == &practice::digest(&bytes)),
        "复验回执摘要不匹配"
    );
    let replay: Value = serde_json::from_slice(&bytes)?;
    let last = &replay["state"];
    let speed = req["speed"].as_str().context("缺少请求倍率")?.parse()?;
    row["replayOutcome"] = last["replayOutcome"].clone();
    if result["status"] != "replayed_match" {
        row["firstDivergence"] = last["firstDivergence"].clone();
        row["replayDefeat"] = json!(practice::replay_defeat(&sealed.plan, first, last, speed));
        return Ok(row);
    }
    let formation = read_json(&dir.join("formation.json"))?;
    ensure!(
        req["checkOnly"] == false
            && formation["state"]["status"] == "formation_ready"
            && formation["state"]["team"] == req["team"]
            && formation["state"]["planId"] == sealed.plan_id,
        "缺少匹配的编队回读"
    );
    for state in [first, last] {
        ensure!(
            state["source"] == "plan"
                && state["attemptId"] == id
                && state["planId"] == sealed.plan_id
                && state["goal"] == sealed.plan["goal"]
                && state["clientVersion"] == sealed.plan["clientVersion"]
                && state["plannedResVersion"] == sealed.plan["resVersion"],
            "原生回执不属于该方案"
        );
    }
    practice::verify_replay(&sealed.plan, first, last, speed)?;
    row["verified"] = json!(true);
    Ok(row)
}

fn failure_kind(row: &Value) -> &'static str {
    let first = &row["firstDivergence"];
    match first["phase"].as_str() {
        Some("replay") if row["replayDefeat"] == true => "replayDefeat",
        Some("replay") => "replayError",
        Some("settlement") => "settlement",
        Some("operation") if row["life"] == 0 && row["firstLeak"].is_object() => "earlyDefeat",
        Some("operation") if first["occupiedBy"].is_string() => "occupied",
        Some("operation") => "operation",
        _ => "other",
    }
}

// 只计收到回执的方案。同一方案换种子时不重复计求解耗时，缺计时的派生方案单列。
fn first_verified(rows: &mut [Value]) -> Option<Value> {
    rows.sort_by_key(|a| a["startedNs"].as_str().unwrap().parse::<u128>().unwrap());
    let mut plans = BTreeSet::new();
    let mut solve = 0u64;
    let mut untimed = 0usize;
    let mut practice = 0u64;
    for (i, row) in rows.iter().filter(|r| r["checkOnly"] == false).enumerate() {
        if plans.insert(row["planId"].as_str()?) {
            match row["solveMs"].as_u64() {
                Some(ms) => solve = solve.saturating_add(ms),
                None => untimed += 1,
            }
        }
        practice = practice.saturating_add(row["elapsedMs"].as_u64()?);
        if row["verified"] == true {
            return Some(
                json!({"attemptId":row["attemptId"],"attempts":i+1,"plans":plans.len(),
                "measuredSolveMs":solve,"untimedPlans":untimed,"practiceMs":practice}),
            );
        }
    }
    None
}

pub(super) fn attach(inventory: &mut Value, roots: &[PathBuf]) -> Result<()> {
    let release = inventory["release"]["id"]
        .as_str()
        .context("缺少发布标识")?
        .to_owned();
    let hash = inventory["contentHash"]
        .as_str()
        .context("缺少内容摘要")?
        .to_owned();
    let mut rejected = Vec::new();
    let mut incomplete = Vec::new();
    let mut seen = BTreeSet::new();
    let mut failures = BTreeMap::<&str, usize>::new();
    let mut verified = 0;
    let mut total = 0;
    let mut controls = 0;
    let mut controls_verified = 0;
    let mut stages: BTreeMap<String, &mut Value> = inventory["stages"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .map(|row| (row["stageId"].as_str().unwrap().to_owned(), row))
        .collect();
    let mut runs = BTreeSet::new();
    for root in roots {
        runs.extend(folders(root)?);
    }
    for run in runs {
        if !run.join("plan.json").try_exists()? {
            continue;
        }
        let record = (|| -> Result<()> {
            let sealed = practice::read_for_release(&run, &release, &hash)?;
            let stage = stages
                .get_mut(sealed.plan["stageId"].as_str().context("缺关卡")?)
                .context("主表无对应关卡")?;
            ensure!(
                stage["levelId"] == sealed.plan["levelId"]
                    && stage["difficulty"] == sealed.plan["difficulty"]
                    && stage["map"]["status"] == "parsed"
                    && stage["map"]["sha256"] == sealed.problem["levelSha256"],
                "地图或难度不匹配"
            );
            for dir in folders(&run)? {
                if !dir
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("attempt-")
                {
                    continue;
                }
                if !dir.join("result.json").try_exists()? {
                    incomplete.push(dir);
                    continue;
                }
                match attempt(&dir, &sealed) {
                    Ok(mut row) if seen.insert(row["attemptId"].as_str().unwrap().to_owned()) => {
                        if row["checkOnly"] == false {
                            total += 1;
                            if row["withoutCrates"] == true {
                                controls += 1;
                                if row["verified"] == true {
                                    controls_verified += 1;
                                }
                            }
                        }
                        if row["verified"] == true {
                            verified += 1;
                        } else if row["checkOnly"] == false {
                            let kind = failure_kind(&row);
                            row["failureKind"] = json!(kind);
                            *failures.entry(kind).or_default() += 1;
                        }
                        if stage["attempts"].is_null() {
                            stage["attempts"] = json!([]);
                        }
                        stage["attempts"].as_array_mut().unwrap().push(row);
                    }
                    Ok(_) => rejected.push(json!({"path":dir,"reason":"重复场次"})),
                    Err(e) => rejected.push(json!({"path":dir,"reason":format!("{e:#}")})),
                }
            }
            Ok(())
        })();
        if let Err(e) = record {
            rejected.push(json!({"path":run,"reason":format!("{e:#}")}));
        }
    }
    let mut coverage = BTreeMap::<&str, usize>::new();
    for stage in stages.values_mut() {
        if let Some(rows) = stage["attempts"].as_array_mut() {
            if let Some(cost) = first_verified(rows) {
                stage["firstVerified"] = cost;
            }
        }
        let attempts = stage["attempts"].as_array();
        let status = if attempts.is_some_and(|a| {
            a.iter()
                .any(|v| v["verified"] == true && v["goal"] == "perfect")
        }) {
            "perfectReplayed"
        } else if attempts.is_some_and(|a| a.iter().any(|v| v["verified"] == true)) {
            "clearReplayed"
        } else if attempts.is_some_and(|a| a.iter().any(|v| v["checkOnly"] == false)) {
            "attempted"
        } else if stage["route"] == "story" {
            "story"
        } else if stage["map"]["status"] != "parsed" {
            "missingMap"
        } else if stage["canPractice"] != true {
            "noPractice"
        } else if stage["route"] == "fixed" {
            "fixed"
        } else if stage["route"] == "draftOnly" {
            "unsupportedDifficulty"
        } else {
            "untried"
        };
        stage["evidence"] = json!(status);
        *coverage.entry(status).or_default() += 1;
    }
    inventory["summary"]["native"] = json!({"stages":coverage,"attempts":total,
        "withoutCrates":{"attempts":controls,"verified":controls_verified},
        "verifiedAttempts":verified,"failureCounts":failures,"rejectedRecords":rejected.len(),"incompleteAttempts":incomplete.len()});
    inventory["incompleteAttempts"] = json!(incomplete);
    inventory["rejectedRecords"] = json!(rejected);
    inventory["scope"] = json!(
        "仅按主表关卡与难度汇总同发布、同地图的指定方案回执。单个已验证样本不代表所有约束、种子或玩法通过。"
    );
    Ok(())
}
