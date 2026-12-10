mod maa;
mod replay;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result, bail, ensure};
use clap::Parser;
use serde_json::{Map, Value};

use crate::report_action::{ActionKind, Direction, ReportAction, stage_card_name};

type Names = BTreeMap<String, Value>;
const MAX_REPORT_BYTES: u64 = 20 * 1024 * 1024;

impl Direction {
    fn maa_label(self) -> &'static str {
        match self {
            Self::Right => "Right",
            Self::Up => "Up",
            Self::Left => "Left",
            Self::Down => "Down",
        }
    }

    // Archived Journal wire values are not the live controller Direction enum.
    fn journal_code(self) -> u8 {
        match self {
            Self::Down => 0,
            Self::Right => 1,
            Self::Up => 2,
            Self::Left => 3,
        }
    }
}

impl ActionKind<'_> {
    fn is_deploy(self) -> bool {
        matches!(self, Self::Deploy | Self::TokenDeploy | Self::StageDeploy)
    }
}

#[derive(Parser)]
#[command(
    name = "battle-solver export",
    about = "将求解报告导出为文字、MAA 作业或已有原生证据中的 BattleReplay"
)]
struct Args {
    /// solution.json、所在目录，或 -（标准输入）。
    solution: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// text、maa、battleReplay，可重复或用逗号分隔；默认全部。
    #[arg(long = "format", value_delimiter = ',')]
    formats: Vec<String>,
    #[arg(long)]
    levels: Option<PathBuf>,
    #[arg(long)]
    characters: Option<PathBuf>,
    #[arg(long)]
    forms: Option<PathBuf>,
    #[arg(long)]
    proof_dir: Option<PathBuf>,
}

pub(crate) fn run(args: impl Iterator<Item = OsString>) -> Result<ExitCode> {
    let args = Args::try_parse_from(std::iter::once("battle-solver export".into()).chain(args))
        .unwrap_or_else(|error| error.exit());
    let (report, source) = if args.solution == Path::new("-") {
        (read_json_from(std::io::stdin().lock())?, None)
    } else {
        let source = if args.solution.is_dir() {
            args.solution.join("solution.json")
        } else {
            args.solution.clone()
        };
        (read_json(&source)?, Some(source))
    };
    write(&report, &args, source.as_deref())?;
    Ok(ExitCode::SUCCESS)
}

pub(crate) fn write_report(report: &Value, out: &Path, formats: &str) -> Result<()> {
    write(
        report,
        &Args {
            solution: "-".into(),
            out: out.into(),
            formats: formats.split(',').map(str::to_owned).collect(),
            levels: None,
            characters: None,
            forms: None,
            proof_dir: None,
        },
        None,
    )
}

fn read_json_from(reader: impl Read) -> Result<Value> {
    decode_json(&bounded_bytes(reader)?)
}

fn bounded_bytes(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(MAX_REPORT_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_REPORT_BYTES,
        "导出报告或证据超过 20 MiB"
    );
    Ok(bytes)
}

fn decode_json(bytes: &[u8]) -> Result<Value> {
    Ok(dtnext_json::from_slice(
        bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
    )?)
}

fn read_bytes(path: &Path) -> Result<Vec<u8>> {
    bounded_bytes(fs::File::open(path).with_context(|| format!("读取 {}", path.display()))?)
        .with_context(|| format!("读取 {}", path.display()))
}

fn read_json(path: &Path) -> Result<Value> {
    decode_json(&read_bytes(path)?).with_context(|| format!("解析 {}", path.display()))
}

fn array<'a>(root: &'a Value, key: &str) -> Result<&'a [Value]> {
    root[key]
        .as_array()
        .map(Vec::as_slice)
        .with_context(|| format!("缺少有效的 {key} 列表"))
}

fn text<'a>(root: &'a Value, key: &str) -> Result<&'a str> {
    root[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .with_context(|| format!("缺少有效的 {key}"))
}

fn status(report: &Value) -> Result<&'static str> {
    Ok(match report["status"].as_str() {
        Some("verified") => "原生复验通关",
        Some("predicted") => "模拟预测通关",
        Some("candidate") => "待验证候选",
        Some("not-found") => "未达到求解目标",
        Some("unverified") => "原生验证未完成",
        _ => bail!("不支持的求解报告状态"),
    })
}

fn timeline(report: &Value) -> Result<&[Value]> {
    let actions = array(report, "actions")?;
    ensure!(actions.len() <= 10_000, "操作数超过原生回放限制");
    if let Some(resolved) = report["native"]
        .get("resolvedActions")
        .filter(|v| !v.is_null())
    {
        let resolved = resolved.as_array().context("原生执行记录不是列表")?;
        ensure!(
            actions.len() == resolved.len()
                && actions.iter().zip(resolved).all(|(action, source)| {
                    source.as_object().is_some_and(|source| {
                        source
                            .iter()
                            .all(|(key, value)| action.get(key) == Some(value))
                    })
                }),
            "操作序列与原生执行记录不一致"
        );
    }
    let mut previous = 0.0;
    for (index, raw) in actions.iter().enumerate() {
        let step = index + 1;
        let at = raw["at"]
            .as_f64()
            .filter(|at| at.is_finite() && *at >= previous)
            .with_context(|| format!("第 {step} 步的游戏内时间无效"))?;
        let action = ReportAction::read(raw);
        ensure!(
            !matches!(action.kind, ActionKind::Other(_)) && text(raw, "charId").is_ok(),
            "第 {step} 步的操作或目标无效"
        );
        if action.kind == ActionKind::StageDeploy {
            ensure!(
                raw["uniqueId"].as_u64().is_some_and(|id| id < 1 << 31),
                "第 {step} 步的关卡部署卡身份无效"
            );
        }
        if action.kind.is_deploy() || action.kind == ActionKind::TokenRetreat {
            ensure!(
                action.tile.is_some_and(|(row, col)| row >= 0 && col >= 0),
                "第 {step} 步缺少有效的格子坐标"
            );
        }
        if action.kind.is_deploy() {
            ensure!(
                Direction::from_report(&raw["direction"]).is_some(),
                "第 {step} 步缺少有效的部署朝向"
            );
        }
        previous = at;
    }
    Ok(actions)
}

fn names(report: &Value, actions: &[Value], args: &Args) -> Result<Names> {
    let mut names = Names::new();
    if let Some(path) = &args.characters {
        names.extend(
            read_json(path)?
                .as_object()
                .context("角色表不是对象")?
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
    }
    if let Some(path) = &args.forms {
        names.extend(
            read_json(path)?["patchChars"]
                .as_object()
                .context("升变角色表缺少 patchChars")?
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
    }
    for member in array(report, "squad")? {
        let id = member["tmplId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(text(member, "charId")?);
        let row = names
            .entry(id.into())
            .or_insert_with(|| Value::Object(Map::new()));
        let row = row.as_object_mut().context("角色表条目不是对象")?;
        for field in ["name", "profession"] {
            if member[field].as_str().is_some_and(|s| !s.is_empty()) {
                row.entry(field).or_insert_with(|| member[field].clone());
            }
        }
    }
    for action in actions {
        if action["name"].as_str().is_some_and(|s| !s.is_empty()) {
            let row = names
                .entry(text(action, "charId")?.into())
                .or_insert_with(|| Value::Object(Map::new()));
            row.as_object_mut()
                .context("角色表条目不是对象")?
                .entry("name")
                .or_insert_with(|| action["name"].clone());
        }
    }
    Ok(names)
}

fn map_height(report: &Value, levels: Option<&Path>) -> Result<i64> {
    let mut height = report["mapHeight"].as_i64();
    if let Some(levels) = levels {
        let level_id = text(report, "levelId")?;
        ensure!(
            level_id.split('/').all(|part| !part.is_empty()
                && part != "."
                && part != ".."
                && !part.contains(['\\', ':'])),
            "无效的 levelId"
        );
        let relative = format!("{level_id}.json");
        let flat = relative.to_lowercase().replace('/', "__");
        let path = if levels.is_dir() {
            [
                levels.join(&relative),
                levels.join(relative.to_lowercase()),
                levels.join(&flat),
            ]
            .into_iter()
            .find(|path| path.is_file())
            .context("--levels 中找不到对应的地图")?
        } else {
            levels.into()
        };
        let filename = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("地图路径缺少文件名")?;
        ensure!(
            filename.eq_ignore_ascii_case(
                Path::new(&relative)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
            ) || filename.eq_ignore_ascii_case(&flat),
            "--levels 中找不到对应的地图"
        );
        let level = read_json(&path)?;
        ensure!(
            level["levelId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .is_none_or(|id| id.eq_ignore_ascii_case(level_id)),
            "--levels 的关卡与求解结果不一致"
        );
        let rows = level["mapData"]["map"]
            .as_array()
            .filter(|rows| {
                !rows.is_empty()
                    && rows
                        .iter()
                        .all(|row| row.as_array().is_some_and(|row| !row.is_empty()))
            })
            .context("关卡中缺少有效的地图")?;
        let actual = i64::try_from(rows.len())?;
        ensure!(
            height.is_none_or(|height| height == actual),
            "求解结果的地图高度与 LevelData 不一致"
        );
        height = Some(actual);
    }
    height
        .filter(|height| *height > 0)
        .context("旧版结果缺少地图高度，请用 --levels 指定对应关卡的 LevelData")
}

fn proof_dir(
    report: &Value,
    source: Option<&Path>,
    override_path: Option<&Path>,
) -> Result<PathBuf> {
    if let Some(path) = override_path {
        return Ok(path.into());
    }
    let mut candidates = Vec::new();
    if let Some(index) = report["candidate"].as_u64() {
        let dirname = format!("{index:04}");
        if let Some(parent) = source.and_then(Path::parent) {
            candidates.push(parent.join(&dirname));
        }
        if let Some(output) = report["nativeOutput"].as_str().filter(|s| !s.is_empty()) {
            candidates.push(Path::new(output).join(dirname));
        }
    }
    if let Some(parent) = report["native"]["report"]
        .as_str()
        .and_then(|path| Path::new(path).parent())
    {
        candidates.push(
            if parent.file_name().is_some_and(|name| name == "strict") {
                parent.parent().unwrap_or(parent)
            } else {
                parent
            }
            .into(),
        );
    }
    candidates
        .into_iter()
        .find(|path| {
            path.join("strict/result.json").is_file() || path.join("result.json").is_file()
        })
        .context("找不到入选候选的原生证据，请用 --proof-dir 指定候选目录")
}

fn automatic_retreats(report: &Value) -> Result<u64> {
    match report["native"].get("nativeSideEffects") {
        None => Ok(0),
        Some(value) => value.as_u64().context("原生复放的召唤物自动腾格次数无效"),
    }
}

fn require_maa_retreats(report: &Value) -> Result<()> {
    let count = automatic_retreats(report)?;
    ensure!(
        count == 0,
        "原生引擎自动为部署腾格 {count} 次，玩家操作记录缺少对应的召唤物主动撤退步骤。请使用包含这些撤退步骤的档案证据再导出 MAA；也可用 --format text,battleReplay 导出已有的原生记录。"
    );
    Ok(())
}

fn string(value: &Value) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.to_string())
}

fn readable(report: &Value, actions: &[Value], names: &Names) -> Result<String> {
    let stage_id = text(report, "stageId")?;
    let heading = format!(
        "{}　{}",
        report["code"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(stage_id),
        report["stageName"].as_str().unwrap_or_default()
    );
    let mut lines = vec![
        heading.trim_end().into(),
        format!(
            "{}　关卡 {stage_id}　种子 {}",
            status(report)?,
            report["seed"]
        ),
    ];
    let native = &report["native"];
    if native["battleRank"].is_number() {
        lines.push(format!(
            "{} 星　生命 {}/{}　击败敌人 {}　漏敌 {}　游戏内用时 {:.3} 秒",
            native["battleRank"],
            native["remainingLife"],
            native["maxLife"],
            native["validKilledEnemies"],
            native["missedEnemies"],
            native["completeTime"].as_f64().context("缺少原生用时")?
        ));
    } else if report["prediction"].is_object() {
        let p = &report["prediction"];
        lines.push(format!(
            "模拟结算　生命 {}/{}　击败敌人 {}　漏敌 {}",
            p["remainingLife"], p["maxLife"], p["killed"], p["leaked"]
        ));
    }
    if !report["matrixScore"].is_null() {
        lines.extend([
            String::new(),
            format!(
                "全息作战矩阵 {} 分　{}",
                report["matrixScore"],
                string(&report["matrixSeason"])
            ),
        ]);
        lines.extend(array(report, "runeList")?.iter().map(string));
    }
    let squad = array(report, "squad")?;
    let members: BTreeMap<_, _> = squad
        .iter()
        .map(|member| Ok((text(member, "charId")?, member)))
        .collect::<Result<_>>()?;
    ensure!(members.len() == squad.len(), "编队中重复出现干员");
    lines.extend([String::new(), format!("编队（{} 人）", squad.len())]);
    for member in squad {
        let mut details = vec![
            text(member, "name")?.into(),
            format!("精英 {} 等级 {}", member["phase"], member["level"]),
        ];
        if let Some(index) = member["skillIndex"].as_i64().filter(|index| {
            *index >= 0 && member["skillId"].as_str().is_some_and(|s| !s.is_empty())
        }) {
            let label = member["skillName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(text(member, "skillId")?);
            let level = member["skillLevel"].as_i64().context("缺少技能等级")?;
            let mastery = if level > 7 {
                format!("专精 {}", level - 7)
            } else {
                format!("等级 {level}")
            };
            details.push(format!("技能 {}「{label}」{mastery}", index + 1));
        }
        if let Some(rank) = member["potentialRank"].as_i64() {
            details.push(format!("潜能 {}", rank + 1));
        }
        if !member["favorPercent"].is_null() {
            details.push(format!("信赖 {}%", member["favorPercent"]));
        }
        if let Some(module) = member["uniequipId"].as_str().filter(|s| !s.is_empty()) {
            details.push(format!("模组 {module} 等级 {}", member["uniequipLevel"]));
        }
        lines.push(details.join("　"));
    }
    let count = automatic_retreats(report)?;
    let heading = if count > 0 {
        "原生复放中的玩家操作"
    } else {
        "操作"
    };
    lines.extend([String::new(), format!("{heading}（{} 步）", actions.len())]);
    if count > 0 {
        lines.push(format!("原生引擎自动为部署腾格 {count} 次，玩家操作记录缺少对应的召唤物主动撤退步骤。直接照此手动操作会漏步，请使用包含主动撤退的复验方案。"));
    }
    lines.push("开局为 0 秒。格子按（行, 列）计，左下角为（0, 0）。".into());
    for (index, raw) in actions.iter().enumerate() {
        let action = ReportAction::read(raw);
        let id = text(raw, "charId")?;
        let actor = members.get(id).copied().unwrap_or(&Value::Null);
        let mut name = raw["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| actor["name"].as_str())
            .or_else(|| names.get(id).and_then(|row| row["name"].as_str()))
            .or_else(|| stage_card_name(id))
            .unwrap_or(id)
            .to_owned();
        if matches!(
            action.kind,
            ActionKind::TokenDeploy | ActionKind::TokenRetreat
        ) {
            let owner = text(raw, "ownerCharId")?;
            name = format!(
                "{}的召唤物「{name}」",
                members
                    .get(owner)
                    .and_then(|m| m["name"].as_str())
                    .unwrap_or(owner)
            );
        }
        let pos = action
            .tile
            .map(|(row, col)| format!("（{row}, {col}）"))
            .unwrap_or_default();
        let description = if action.kind.is_deploy() {
            format!(
                "部署{name}到{pos}，朝{}",
                Direction::from_report(&raw["direction"])
                    .context("缺少部署朝向")?
                    .label()
            )
        } else if action.kind == ActionKind::Skill {
            let label = raw["skillName"]
                .as_str()
                .filter(|s| !s.is_empty())
                .or_else(|| actor["skillName"].as_str());
            format!(
                "{name}{pos} 开启{}",
                label
                    .map(|s| format!("「{s}」"))
                    .unwrap_or_else(|| "技能".into())
            )
        } else {
            format!("撤退{name}{pos}")
        };
        lines.push(format!(
            "{:>3}. {:>8.3} 秒　{description}",
            index + 1,
            action.at
        ));
    }
    Ok(lines.join("\n") + "\n")
}

fn write(report: &Value, args: &Args, source: Option<&Path>) -> Result<()> {
    let selected: BTreeSet<_> = if args.formats.is_empty() {
        vec!["text", "maa", "battlereplay"]
    } else {
        args.formats.iter().map(|s| s.trim()).collect()
    }
    .into_iter()
    .map(str::to_lowercase)
    .collect();
    ensure!(
        selected
            .iter()
            .all(|format| matches!(format.as_str(), "text" | "maa" | "battlereplay")),
        "可选格式为 text、maa、battleReplay"
    );
    ensure!(
        !args.out.exists(),
        "输出目录已经存在，请指定新目录：{}",
        args.out.display()
    );
    status(report)?;
    let actions = timeline(report)?;
    if selected.contains("maa") {
        require_maa_retreats(report)?;
    }
    let names = names(report, actions, args)?;
    let mut files = BTreeMap::new();
    if selected.contains("text") {
        files.insert(
            "operations.txt",
            readable(report, actions, &names)?.into_bytes(),
        );
    }
    if selected.contains("maa") {
        let mut doc = maa::render(
            report,
            actions,
            &names,
            map_height(report, args.levels.as_deref())?,
        )?;
        doc["doc"]["details"] = format!(
            "{}（求解器）\n{}",
            status(report)?,
            text(&doc["doc"], "details")?
        )
        .into();
        let mut bytes = serde_json::to_vec_pretty(&doc)?;
        bytes.push(b'\n');
        files.insert("maa.json", bytes);
    }
    if selected.contains("battlereplay") {
        ensure!(
            report["status"] == "verified",
            "BattleReplay 需要原生通关证据；候选方案可用 --format text,maa 导出"
        );
        files.insert(
            "battleReplay.b64",
            replay::build(
                report,
                &proof_dir(report, source, args.proof_dir.as_deref())?,
            )?
            .into_bytes(),
        );
    }
    publish(&args.out, files)
}

fn publish(out: &Path, files: BTreeMap<&str, Vec<u8>>) -> Result<()> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let staging = loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".dtnext-export-{}-{id}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => break path,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    };
    let result = (|| {
        for (name, bytes) in files {
            fs::write(staging.join(name), bytes)?;
        }
        ensure!(
            !out.exists(),
            "输出目录已经存在，请指定新目录：{}",
            out.display()
        );
        fs::rename(&staging, out).context("发布导出目录")
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}
