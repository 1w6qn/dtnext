use super::{BTreeMap, BTreeSet, Report, Result, ensure};
use anyhow::Context;

fn source(path: &str) -> bool {
    ((path.starts_with("crates/") || path.starts_with("tools/"))
        && (path.ends_with(".rs") || path.ends_with("/Cargo.toml"))
        && !path.ends_with("/generated.rs"))
        || (path.starts_with("contracts/") && path.ends_with(".json"))
}

pub(super) fn analyze(
    commits: usize,
    min: usize,
    max_files: usize,
    path: Option<&str>,
    report: &mut Report,
) -> Result<()> {
    ensure!(
        commits > 0 && min > 0 && max_files >= 2,
        "--commits 和 --min 必须为正，--max-files 至少为 2"
    );
    let filter = path.unwrap_or("").replace('\\', "/");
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
    let mut counts = BTreeMap::new();
    let mut pairs = BTreeMap::new();
    let (mut included, mut skipped) = (0, 0);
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
        if files.is_empty() {
            continue;
        }
        included += 1;
        for (i, &left) in files.iter().enumerate() {
            *counts.entry(left).or_insert(0usize) += 1;
            for &right in files.iter().skip(i + 1) {
                if left.starts_with(&filter) || right.starts_with(&filter) {
                    let pair = pairs.entry((left, right)).or_insert((0usize, commit));
                    pair.0 += 1;
                }
            }
        }
    }
    let mut ranked = pairs
        .into_iter()
        .filter(|(_, (n, _))| *n >= min)
        .collect::<Vec<_>>();
    ranked.sort_by_key(|&(files, (count, _))| (std::cmp::Reverse(count), files));
    for ((left, right), (n, latest)) in ranked {
        let union = counts[left] + counts[right] - n;
        report.add(
            "pair",
            format!("{n}/{union} 次共同变更  {left}  ↔  {right}  最近 {latest}"),
            "",
            0,
        );
    }
    report.notes.push(format!("计入 {included} 个涉及现存源码或契约的非合并提交，略过 {skipped} 个超过 {max_files} 个文件的提交。分母为改动任一文件的提交数，按 Git 识别的重命名归到 HEAD 路径。"));
    Ok(())
}
