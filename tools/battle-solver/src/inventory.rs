use anyhow::{Context, Result, ensure};
use clap::Parser;
use dtnext_data::{
    Package, Record,
    record::{key_values, strings},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap, ffi::OsString, fs::File, io::BufWriter, path::PathBuf, process::ExitCode,
};

use crate::{input, matrix, practice};
mod evidence;

#[derive(Parser)]
#[command(
    name = "battle-solver inventory",
    about = "按内容包列出关卡入口和地图可用性，不推断通关"
)]
struct Args {
    #[arg(long)]
    package: Option<PathBuf>,
    /// 可选，逐条检查地图 JSON、LevelId 和文件摘要。
    #[arg(long)]
    levels: Option<PathBuf>,
    /// 从该目录的各求解子目录核对本次发布的初战和复验。
    #[arg(long, requires = "levels", conflicts_with = "package")]
    runs: Option<PathBuf>,
    /// 新建清单 JSON，未指定时写入标准输出。
    #[arg(long)]
    out: Option<PathBuf>,
}

fn stage_row(key: &str, row: Record<'_>) -> Value {
    let difficulty = row.i64("Difficulty");
    let group = row.i64("DiffGroup").unwrap_or(0);
    let level = row.str("LevelId").filter(|s| !s.is_empty());
    let route = if row.str("StageId") != Some(key) {
        "identityMismatch"
    } else if row.bool("IsStoryOnly") == Some(true) {
        "story"
    } else if level.is_none() {
        "missingLevelId"
    } else if row.bool("IsPredefined") == Some(true)
        || (difficulty == Some(2) && row.bool("IsHardPredefined") == Some(true)) {
        "fixed"
    } else if difficulty == Some(1) && matches!(group, 0 | 2) {
        "ordinary"
    } else if difficulty == Some(2) {
        "challenge"
    } else if difficulty == Some(1) {
        "variant"
    } else {
        "draftOnly"
    };
    json!({"stageId":key,"levelId":level,"code":row.str("Code"),"zoneId":row.str("ZoneId"),
        "stageType":row.i64("StageType"),"difficulty":difficulty,"diffGroup":group,
        "hardStageId":row.str("HardStagedId"),"sixStarStageId":row.str("SixStarStageId"),
        "fixed":row.bool("IsPredefined").unwrap_or(false),"hardFixed":row.bool("IsHardPredefined").unwrap_or(false),
        "selectableSkill":row.bool("IsSkillSelectablePredefined").unwrap_or(false),
        "canPractice":row.bool("CanPractice")==Some(true),"maxSlot":row.i64("MaxSlot"),
        "route":route})
}

fn index(pkg: &Package, table: &str, field: &str, gaps: &mut Vec<String>) -> Vec<String> {
    let Some(mut keys) = pkg.keys(table, field) else {
        gaps.push(format!("缺少 {table}.{field} 索引"));
        return vec![];
    };
    keys.sort();
    keys
}

fn collect(pkg: &Package, levels: Option<PathBuf>, release: Value) -> Result<Value> {
    let mut gaps = Vec::new();
    let mut stages = Vec::new();
    let mut modes = Vec::new();
    let mut counts = BTreeMap::<String, usize>::new();
    let mut practice = 0;
    for (table, field) in [("stage_table", "Stages"), ("retro_table", "StageList")] {
        for key in index(pkg, table, field, &mut gaps) {
            let Some(record) = pkg.record(table, field, &key) else {
                gaps.push(format!("{table}.{key}"));
                continue;
            };
            let mut row = stage_row(&key, record);
            if table == "stage_table" {
                *counts
                    .entry(row["route"].as_str().unwrap().to_owned())
                    .or_default() += 1;
                if row["route"] != "story" && row["canPractice"] == true {
                    practice += 1;
                }
                stages.push(row);
            } else {
                row["source"] = json!(table);
                row["alsoInStages"] = json!(pkg.record("stage_table", "Stages", &key).is_some());
                row["route"] = json!("review");
                modes.push(row);
            }
        }
    }
    ensure!(!stages.is_empty(), "缺少关卡主表");
    let rogue = "roguelike_topic_table";
    for theme in index(pkg, rogue, "Details", &mut gaps) {
        let list = pkg
            .record(rogue, "Details", &theme)
            .and_then(|r| r.list("Stages"));
        let before = modes.len();
        for (key, row) in key_values(list) {
            modes.push(
                json!({"source":rogue,"theme":theme,"stageId":key,"levelId":row.str("LevelId"),
                "route":"review","alsoInStages":pkg.record("stage_table","Stages",key).is_some()}),
            );
        }
        if list.is_none_or(|v| v.len() != modes.len() - before) {
            gaps.push(format!("{rogue}.{theme}.Stages 不完整"));
        }
    }
    let tower = "climb_tower_table";
    let mut variants = BTreeMap::<String, Vec<Value>>::new();
    for id in index(pkg, tower, "Towers", &mut gaps) {
        let Some(row) = pkg.record(tower, "Towers", &id) else {
            gaps.push(format!("{tower}.{id}"));
            continue;
        };
        for field in ["Levels", "HardLevels"] {
            for key in strings(row.list(field)) {
                variants
                    .entry(key.to_owned())
                    .or_default()
                    .push(json!({"tower":id,"group":field}));
            }
        }
    }
    for key in index(pkg, tower, "Levels", &mut gaps) {
        let level = pkg.record(tower, "Levels", &key);
        modes.push(
            json!({"source":tower,"stageId":key,"levelId":level.and_then(|r|r.str("LevelId")),
            "variants":variants.remove(&key).unwrap_or_default(),"route":"review",
            "alsoInStages":pkg.record("stage_table","Stages",&key).is_some()}),
        );
    }
    for key in variants.keys() {
        gaps.push(format!("{tower}.Levels 缺少 {key}"));
    }
    match matrix::stages(pkg) {
        Ok(entries) => {
            for entry in entries {
                modes.push(json!({"source":matrix::TABLE,"stageId":entry.id,"levelId":entry.level_id,
                "season":entry.season,"route":"draftOnly","alsoInStages":pkg.record("stage_table","Stages",&entry.id).is_some()}));
            }
        }
        Err(e) => gaps.push(format!("{e:#}")),
    }
    let mut maps = BTreeMap::new();
    for row in stages.iter_mut().chain(&mut modes) {
        let Some(id) = row["levelId"].as_str().filter(|v| !v.is_empty()) else {
            continue;
        };
        let Some(root) = &levels else { continue };
        let map = maps.entry(id.to_owned()).or_insert_with(|| {
            match input::level_path(root, id).and_then(|p| input::read_level(&p)) {
                Ok((v, hash))
                    if v["levelId"].as_str().is_some_and(|actual| {
                        !actual.is_empty() && !actual.eq_ignore_ascii_case(id)
                    }) =>
                {
                    json!({"status":"idMismatch","sha256":hash})
                }
                Ok((v, hash)) if v["mapData"]["map"].is_array() && v["waves"].is_array() => {
                    json!({"status":"parsed","sha256":hash})
                }
                Ok((_, hash)) => json!({"status":"invalidShape","sha256":hash}),
                Err(e) => json!({"status":"unavailable","reason":format!("{e:#}")}),
            }
        });
        row["map"] = map.clone();
    }
    let mut by_status = BTreeMap::<&str, usize>::new();
    for map in maps.values() {
        *by_status.entry(map["status"].as_str().unwrap_or("unknown")).or_default() += 1;
    }
    Ok(
        json!({"contentHash":pkg.content_hash,"release":release,"levels":levels,
        "summary":{"stageRecords":stages.len(),"routes":counts,"practiceFlagNonStory":practice,
            "supplementalRows":modes.len(),"distinctMapsChecked":maps.len(),"maps":by_status,
            "indexGaps":gaps.len()},
        "scope":"入口元数据。专表条目可能重合，未验证开战、目标及胜负。",
        "stages":stages,"supplemental":modes,"unresolved":gaps}),
    )
}

pub fn run(args: impl Iterator<Item = OsString>) -> Result<ExitCode> {
    let args = Args::parse_from(std::iter::once("inventory".into()).chain(args));
    let mut value = if let Some(path) = args.package {
        collect(&Package::open(path)?, args.levels, Value::Null)?
    } else {
        let current = practice::current()?;
        let pkg = current.package.context("发布缺少内容包")?;
        collect(
            &pkg,
            args.levels,
            json!({"id":current.release.id,"clientVersion":current.release.manifest.client_version,"resVersion":current.release.manifest.res_version}),
        )?
    };
    if let Some(dir) = args.runs {
        evidence::attach(&mut value, &dir)?;
    }
    if let Some(path) = args.out {
        use std::io::Write;
        let mut writer = BufWriter::new(File::create_new(path)?);
        serde_json::to_writer(&mut writer, &value)?;
        writer.flush()?;
        println!("{}", value["summary"]);
    } else {
        serde_json::to_writer(std::io::stdout().lock(), &value)?;
    }
    Ok(ExitCode::SUCCESS)
}
