use super::{BTreeMap, BTreeSet, History, Report, Result, ensure};
use crate::check::WorkspacePackages;
use anyhow::Context;
use serde_json::json;
use std::cmp::Reverse;

fn source(path: &str) -> bool {
    ((path.starts_with("crates/") || path.starts_with("tools/"))
        && (path.ends_with(".rs") || path.ends_with("/Cargo.toml"))
        && !path.ends_with("/generated.rs"))
        || (path.starts_with("contracts/") && path.ends_with(".json"))
}

pub(super) fn analyze(
    History {
        commits,
        min,
        max_files,
        path,
    }: History,
    hotspots: bool,
    report: &mut Report,
) -> Result<()> {
    ensure!(
        commits > 0 && min > 0 && max_files >= 2,
        "--commits 和 --min 必须为正，--max-files 至少为 2"
    );
    let filter = path.unwrap_or_default().replace('\\', "/");
    let head = String::from_utf8(crate::git(&[
        "ls-tree",
        "-rz",
        "--name-only",
        "HEAD",
        "--",
        "crates",
        "tools",
        "contracts",
    ])?)?;
    let history = String::from_utf8(crate::git(&[
        "log",
        "--no-merges",
        "--topo-order",
        "--find-renames",
        "-z",
        "--raw",
        "--format=format:%x1e%h",
        "-n",
        &commits.to_string(),
        "HEAD",
        "--",
    ])?)?;
    let mut live: BTreeMap<_, _> = head
        .split_terminator('\0')
        .filter(|p| source(p))
        .map(|p| (p, p))
        .collect();
    let mut additions = BTreeMap::new();
    let mut changes = Vec::new();
    let mut skipped = 0;
    for record in history.split('\x1e').skip(1) {
        let Some((commit, names)) = record.split_once('\n') else {
            continue;
        };
        let commit = commit.trim_end_matches('\0');
        let mut fields = names.split('\0').filter(|s| !s.is_empty());
        let mut files = BTreeSet::new();
        let mut moved = Vec::new();
        let mut changed = 0;
        while let Some(change) = fields.next() {
            let mut header = change.rsplit(' ');
            let status = header.next().context("Git 变更缺少状态")?;
            let blob = header.next().context("Git 变更缺少对象 ID")?;
            let old = fields.next().context("Git 变更缺少文件路径")?;
            let path = if status.starts_with('R') {
                fields.next().context("Git 重命名缺少目标路径")?
            } else {
                old
            };
            let eligible = source(old) || source(path);
            changed += usize::from(eligible);
            // 撤销重构时文件可能被删除又原样恢复。只在路径和内容都匹配时接回旧历史。
            if let Some(current) = additions.remove(&(path, blob)) {
                live.entry(path).or_insert(current);
            }
            let Some(&current) = live.get(path) else {
                continue;
            };
            if eligible && status != "D" {
                files.insert(current);
            }
            if status == "A" {
                live.remove(path);
                additions.insert((path, blob), current);
            } else if old != path {
                live.remove(path);
                moved.push((old, current));
            }
        }
        // 从 HEAD 倒推，跳过批量提交前仍要跟踪其中的搬迁。
        live.extend(moved);
        if changed > max_files {
            skipped += 1;
            continue;
        }
        if files.is_empty() || (hotspots && !files.iter().any(|file| file.starts_with(&filter))) {
            continue;
        }
        changes.push((commit, files));
    }
    let included = changes.len();
    if hotspots {
        packages(&changes, min, report)?;
    } else {
        let mut counts = Cochanges::default();
        for (commit, files) in changes {
            counts.record(commit, &files, &filter);
        }
        counts.report(min, report);
    }
    report.notes.push(format!("计入 {included} 个涉及现存源码或契约的非合并提交，略过 {skipped} 个超过 {max_files} 个文件的提交。分母为改动任一文件的提交数，按 Git 识别的重命名归到 HEAD 路径。"));
    Ok(())
}

#[derive(Default)]
struct Cochanges<'a> {
    counts: BTreeMap<&'a str, usize>,
    pairs: BTreeMap<(&'a str, &'a str), (usize, &'a str)>,
}

impl<'a> Cochanges<'a> {
    fn record(&mut self, commit: &'a str, names: &BTreeSet<&'a str>, filter: &str) {
        for (i, &left) in names.iter().enumerate() {
            *self.counts.entry(left).or_default() += 1;
            for &right in names.iter().skip(i + 1) {
                if left.starts_with(filter) || right.starts_with(filter) {
                    self.pairs.entry((left, right)).or_insert((0, commit)).0 += 1;
                }
            }
        }
    }

    fn report(self, min: usize, report: &mut Report) {
        let mut ranked: Vec<_> = self
            .pairs
            .into_iter()
            .filter(|(_, (n, _))| *n >= min)
            .collect();
        ranked.sort_by_key(|&(pair, (count, _))| (Reverse(count), pair));
        for ((left, right), (n, latest)) in ranked {
            let union = self.counts[left] + self.counts[right] - n;
            report.metric("pair", format!("{n}/{union} 次共同变更  {left}  ↔  {right}  最近 {latest}"),
                json!({"left": left, "right": right, "together": n, "either": union, "latest": latest}));
        }
    }
}

fn packages(changes: &[(&str, BTreeSet<&str>)], min: usize, report: &mut Report) -> Result<()> {
    let workspace = WorkspacePackages::all()?;
    let dependencies = workspace.dependency_counts();
    let mut counts = Cochanges::default();
    let mut cross = BTreeMap::new();
    let mut sizes = Vec::new();
    let mut widths = Vec::new();
    let mut missing = BTreeSet::new();
    for (commit, files) in changes {
        let mut packages = BTreeSet::new();
        for &file in files {
            if let Some(package) = workspace.owner(file) {
                packages.insert(package);
            } else {
                missing.insert(file);
            }
        }
        sizes.push(files.len());
        widths.push(packages.len());
        if packages.len() > 1 {
            for &package in &packages {
                *cross.entry(package).or_insert(0usize) += 1;
            }
        }
        counts.record(commit, &packages, "");
    }
    if !sizes.is_empty() {
        let percentiles = |mut values: Vec<usize>| {
            values.sort_unstable();
            [50, 90].map(|pct| values[(pct * values.len()).div_ceil(100) - 1])
        };
        let [f50, f90] = percentiles(sizes);
        let [p50, p90] = percentiles(widths);
        report.metric("sample", format!("{} 次提交，每次涉及文件 P50/P90 = {f50}/{f90}，包 P50/P90 = {p50}/{p90}", changes.len()),
            json!({"commits": changes.len(), "files": {"p50": f50, "p90": f90}, "packages": {"p50": p50, "p90": p90}}));
    }
    let mut ranked = Vec::new();
    for (&name, &changes) in &counts.counts {
        let shared = cross.get(name).copied().unwrap_or(0);
        let (total, direct) = dependencies[name];
        ranked.push((Reverse((shared, changes, total, direct)), name));
    }
    ranked.sort();
    for (Reverse((shared, changes, total, direct)), name) in ranked {
        report.metric("package", format!("{name}  变更 {changes} 次，其中跨包 {shared} 次，直接依赖方 {direct}，含间接共 {total}"),
            json!({"name": name, "changes": changes, "cross_package": shared, "direct_dependents": direct, "dependents": total}));
    }
    counts.report(min, report);
    if !missing.is_empty() {
        report.notes.push(format!(
            "{} 个文件未匹配到当前工作区的包，仅计入文件数。",
            missing.len()
        ));
    }
    report.notes.push("契约归入 dtnext-contract。每次提交每包、每对包各计一次。依赖数来自当前 Cargo 工作区。可用 coupling --path <目录> 核对共改文件。".into());
    Ok(())
}
