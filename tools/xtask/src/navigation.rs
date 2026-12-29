mod commit;
mod coupling;
mod routes;
mod source;

pub(crate) use routes::{handler_path, rule_path};
pub(crate) use source::{OPERATIONS, Operation, operations};

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand};
use serde::Serialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

#[derive(Parser)]
#[command(bin_name = "cargo xtask", no_binary_name = true)]
struct Options {
    #[command(subcommand)]
    query: Query,
    /// 每类最多显示多少条，0 表示全部
    #[arg(long, global = true, default_value_t = 10)]
    limit: usize,
    /// 输出结构化定位结果、检查建议和省略计数
    #[arg(long, global = true)]
    json: bool,
}

#[derive(Subcommand)]
enum Query {
    /// 在同一份报告中汇总端点处理链、规则调用、状态线索、相似端点和检查建议
    Context { endpoint: String },
    /// 从端点路径、服务名或 domain::action 查找契约、转发、分片、规则与提交位置
    Locate { endpoint: String },
    /// 按符号、文件或包查询影响范围，默认使用工作区改动。引用按 Rust 标识符匹配，可能同名
    Impact {
        target: Option<String>,
        /// 按直接和间接依赖方总数排列三个工作区内的包
        #[arg(long, conflicts_with = "target")]
        all: bool,
    },
    /// 查分区路径和专用读写接口。动态路径和跨函数别名需结合调用方确认
    State {
        partition: String,
        /// 只扫描指定目录或 Rust 文件，缺省扫描服务端源码
        #[arg(long)]
        path: Option<String>,
    },
    /// 按路径、服务名、处理器或请求类型查找已实现的相似端点
    Examples { keyword: String },
    /// 从本地非合并提交中统计经常一起改动的源文件
    Coupling(History),
    /// 合并 Git 变更频率、跨包共同变更和 Cargo 依赖方统计，按跨包共改次数排序
    Hotspots(History),
}

#[derive(clap::Args)]
struct History {
    /// 最近的非合并提交数
    #[arg(long, default_value_t = 100)]
    commits: usize,
    /// 至少共同变更几次才显示文件对或包对
    #[arg(long, default_value_t = 2)]
    min: usize,
    /// 超过此源文件数的批量提交不计入统计
    #[arg(long, default_value_t = 40)]
    max_files: usize,
    /// 相对路径前缀。coupling 筛选文件对任意一侧，hotspots 筛选涉及该路径的提交
    #[arg(long)]
    path: Option<String>,
}

#[derive(Serialize)]
struct Finding {
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    metrics: Option<serde_json::Value>,
}

#[derive(Default, Serialize)]
struct Report {
    findings: BTreeMap<&'static str, Vec<Finding>>,
    omitted: BTreeMap<&'static str, usize>,
    checks: BTreeSet<String>,
    notes: Vec<String>,
    #[serde(skip)]
    limit: usize,
    #[serde(skip)]
    traced: Option<BTreeSet<String>>,
}

impl Report {
    fn package_impact(
        &mut self,
        files: &[String],
        explicit: bool,
    ) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
        let (packages, dependents) = crate::check::package_impact(files, explicit)?;
        for (kind, names) in [("package", &packages), ("dependent", &dependents)] {
            for name in names {
                self.add(kind, name, "", 0);
            }
        }
        Ok((packages, dependents))
    }

    // 检查建议覆盖整条处理链，显示上限只影响输出。
    fn trace_paths(
        &mut self,
        collect: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Vec<String>> {
        self.traced = Some(BTreeSet::new());
        let result = collect(self);
        let paths = self.traced.take().expect("tracking route sources");
        result?;
        Ok(paths.into_iter().collect())
    }

    fn ranked<T>(&mut self, kind: &'static str, mut entries: Vec<T>) -> Vec<T> {
        if self.limit != 0 && entries.len() > self.limit {
            *self.omitted.entry(kind).or_default() += entries.len() - self.limit;
            entries.truncate(self.limit);
        }
        entries
    }

    fn add(&mut self, kind: &'static str, detail: impl Into<String>, file: &str, line: usize) {
        if let Some(paths) = &mut self.traced
            && !file.is_empty()
        {
            paths.insert(file.to_owned());
        }
        self.push(
            kind,
            Finding {
                detail: detail.into(),
                file: (!file.is_empty()).then(|| file.to_owned()),
                line: (line > 0).then_some(line),
                metrics: None,
            },
        );
    }

    fn metric(&mut self, kind: &'static str, detail: String, metrics: serde_json::Value) {
        self.push(
            kind,
            Finding {
                detail,
                file: None,
                line: None,
                metrics: Some(metrics),
            },
        );
    }

    fn push(&mut self, kind: &'static str, finding: Finding) {
        let items = self.findings.entry(kind).or_default();
        if self.limit != 0 && items.len() == self.limit {
            *self.omitted.entry(kind).or_default() += 1;
        } else {
            items.push(finding);
        }
    }

    fn print(self, json: bool) -> Result<()> {
        if json {
            serde_json::to_writer(std::io::stdout().lock(), &self)?;
            println!();
            return Ok(());
        }
        let mut groups: Vec<_> = self.findings.into_iter().collect();
        let order = [
            "contract",
            "handler",
            "command",
            "shard",
            "policy",
            "rule",
            "branch",
            "operation",
            "commit",
            "related",
            "shared",
            "definition",
            "call",
            "read",
            "write",
            "example",
            "reference",
            "sample",
            "package",
            "dependent",
            "pair",
        ];
        groups.sort_by_key(|(kind, _)| {
            order
                .iter()
                .position(|key| key == kind)
                .unwrap_or(order.len())
        });
        for (kind, items) in groups {
            for item in items {
                let mut location = item
                    .file
                    .map_or_else(String::new, |file| format!("  {file}"));
                if let Some(line) = item.line {
                    location.push_str(&format!(":{line}"));
                }
                println!("{kind:12} {}{location}", item.detail);
            }
            if let Some(n) = self.omitted.get(kind) {
                println!("{:12} 另有 {n} 条，使用 --limit 0 查看全部", "");
            }
        }
        for command in self.checks {
            println!("{:12} {command}", "check");
        }
        for note in self.notes {
            println!("{:12} {note}", "note");
        }
        Ok(())
    }
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let options = Options::parse_from(args);
    let mut report = Report {
        limit: options.limit,
        ..Report::default()
    };
    match options.query {
        Query::Context { endpoint } => routes::context(&endpoint, &mut report)?,
        Query::Locate { endpoint } => routes::locate(&endpoint, &mut report)?,
        Query::Examples { keyword } => routes::examples(&keyword, &mut report)?,
        Query::Impact { all: true, .. } => overview(&mut report)?,
        Query::Impact { target, .. } => impact(target.as_deref(), &mut report)?,
        Query::State { partition, path } => source::state(&partition, path.as_deref(), &mut report)?,
        Query::Coupling(history) => coupling::analyze(history, false, &mut report)?,
        Query::Hotspots(history) => coupling::analyze(history, true, &mut report)?,
    }
    report.print(options.json)
}

fn overview(report: &mut Report) -> Result<()> {
    let graph = crate::check::WorkspacePackages::all()?;
    let mut ranked: Vec<_> = graph
        .dependency_counts()
        .into_iter()
        .map(|(package, counts)| (std::cmp::Reverse(counts), package))
        .collect();
    let count = ranked.len();
    ranked.sort();
    for (std::cmp::Reverse((total, direct)), name) in ranked {
        report.add(
            "package",
            format!("{name}  直接依赖方 {direct}，含间接共 {total}"),
            "",
            0,
        );
    }
    report.notes.push(format!(
        "共 {} 个包。按仓库内 Cargo 路径依赖去重，包含构建和可选依赖。用 impact <包名> 查看直接依赖方。",
        count
    ));
    Ok(())
}

fn impact(target: Option<&str>, report: &mut Report) -> Result<()> {
    let (files, explicit) = match target {
        None => (crate::check::changed_files()?, false),
        Some(name)
            if Path::new(name).exists()
                || name.contains('-')
                || matches!(name, "workspace" | "xtask")
                || crate::tool(name).is_some() =>
        {
            (vec![name.to_owned()], true)
        }
        Some(symbol) => (source::references(symbol, report)?, false),
    };
    if files.is_empty() {
        report.notes.push("没有待检查的改动。".into());
        return Ok(());
    }
    let (packages, dependents) = report.package_impact(&files, explicit)?;
    let scope = if explicit {
        format!(" {}", files[0])
    } else if target.is_none() {
        String::new()
    } else {
        format!(" {}", packages.into_iter().collect::<Vec<_>>().join(" "))
    };
    if !scope.trim().is_empty() || target.is_none() {
        report
            .checks
            .insert(format!("cargo xtask check --plan{scope}"));
        if !dependents.is_empty() {
            report
                .checks
                .insert(format!("cargo xtask check --plan --dependents{scope}"));
            report
                .notes
                .push("仅在共享接口变化时扩展到直接依赖包。".into());
        }
    }
    Ok(())
}
