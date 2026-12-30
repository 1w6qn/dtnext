use super::*;
use crate::frames::{self, Battle, Input};
use serde::de::DeserializeOwned;
use std::io::BufWriter;

#[derive(Args)]
pub(super) struct Seeds {
    /// 保持操作及其生效帧不变，逐个复验。多个 i32 用逗号分隔
    #[arg(
        long,
        value_delimiter = ',',
        allow_hyphen_values = true,
        conflicts_with = "battle_seed"
    )]
    pub battle_seeds: Vec<i32>,
    /// 同时复验的战斗种子数
    #[arg(long,default_value_t=1,value_parser=clap::value_parser!(u32).range(1..=64))]
    pub jobs: u32,
}

#[derive(Args)]
pub(super) struct Run {
    /// 初始输入及按帧排序的操作 JSON
    #[arg(long, required_unless_present = "plan", conflicts_with = "plan")]
    input: Option<PathBuf>,
    /// 从已经复验的本地方案重建开局及操作，不允许用观测状态回填
    #[arg(long)]
    plan: Option<PathBuf>,
    /// 新建完整帧末记录
    #[arg(long)]
    frames: Option<PathBuf>,
    /// 新建仅含开局、身份及实际操作的输入文件
    #[arg(long)]
    export_input: Option<PathBuf>,
    /// 新建战果和证据状态摘要
    #[arg(long)]
    out: Option<PathBuf>,
}

pub(super) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let data = read_file(path, INPUT_LIMIT)?;
    serde_json::from_slice(data.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&data))
        .with_context(|| format!("无法读取 JSON 输入 {}", path.display()))
}

impl Run {
    pub fn execute(self, c: &Catalog) -> Result<()> {
        let b = Budget::unlimited();
        let (mut input, stage, original) = if let Some(path) = self.plan {
            let plan = load_plan(&path)?;
            let stage = c.verify(&plan, &b)?;
            (Input::from_plan(&plan)?, stage, Some(plan.outcome))
        } else {
            let input: Input = read_json(self.input.as_deref().context("missing_input")?)?;
            let stage = input.load(c, &b)?;
            (input, stage, None)
        };
        input.stage = stage.identity.stage.clone();
        input.context = stage.identity.context.clone();
        input.identity = Some(stage.identity.clone());
        let result = Battle::new(&stage, &input.orders, false)?.finish(&b)?;
        ensure!(
            original.is_none_or(|o| o == result.outcome),
            "独立复演与规划器战果不一致"
        );
        if let Some(path) = self.frames {
            publish(&path, |f| {
                frames::write_trace(
                    &mut BufWriter::new(f),
                    &stage,
                    &input.orders,
                    c.client_version.as_deref(),
                    &result,
                    &b,
                )
            })?;
        }
        if let Some(path) = self.export_input {
            write_new(&path, &input)?;
        }
        output::report(&result, self.out.as_deref())
    }
}

pub(super) fn batch(c: &Catalog, files: &[PathBuf], out: Option<&Path>) -> Result<()> {
    let b = Budget::unlimited();
    let mut results = Vec::with_capacity(files.len());
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for (i, file) in files.iter().enumerate() {
        let result = (|| -> Result<frames::Simulation> {
            let input: Input = read_json(file)?;
            let stage = input.load(c, &b)?;
            Battle::new(&stage, &input.orders, false)?.finish(&b)
        })();
        let row = match result {
            Ok(sim) => json!({"index":i,"status":sim.assessment.status,"result":sim}),
            Err(err) => json!({"index":i,"status":"unavailable","reason":format!("{err:#}")}),
        };
        *counts
            .entry(row["status"].as_str().unwrap().to_string())
            .or_default() += 1;
        results.push(row);
    }
    large(
        json!({"format":"dtnext-batch-v1","client_verified":false,"counts":counts,"results":results}),
        out,
    )
}

pub(super) fn large(report: Value, out: Option<&Path>) -> Result<()> {
    let Some(path) = out else {
        return print(&report);
    };
    write_new(path, &report)?;
    let mut summary = json!({"out":path});
    for key in [
        "format",
        "status",
        "release",
        "version",
        "client_version",
        "counts",
        "sample_counts",
        "processed",
        "excluded",
        "training",
        "holdout",
        "by_gap",
        "files",
        "frames",
        "gaps",
        "first_difference",
        "official_match",
        "unique_replays",
        "distinct_battles",
        "reused_copies",
        "links",
    ] {
        if let Some(v) = report.get(key) {
            summary[key] = v.clone();
        }
    }
    print(&summary)
}

impl Action {
    pub(super) fn without_catalog(&self) -> Option<Result<()>> {
        match self {
            Self::Archives {
                input,
                out,
                normalize: false,
            } => Some(crate::evidence::archives(input).and_then(|v| large(v, out.as_deref()))),
            Self::Audit { input, out } => {
                Some(crate::evidence::audit(input).and_then(|v| large(v, out.as_deref())))
            }
            Self::Receipt {
                practice,
                status,
                out,
            } => Some((|| {
                let bytes = read_file(practice, PLAN_FILE_LIMIT)?;
                let report = receipt::review(&bytes, &read_json(status)?)?;
                output::report(&report, out.as_deref())
            })()),
            Self::Compare {
                reference,
                simulation,
                out,
            } => Some(
                crate::evidence::compare(reference, simulation)
                    .and_then(|v| output::report(&v, out.as_deref())),
            ),
            _ => None,
        }
    }
}
