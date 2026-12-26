use super::{BTreeMap, BTreeSet, Report, Result, ensure};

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
    let history = String::from_utf8(crate::git(&[
        "log",
        "--no-merges",
        "--no-renames",
        "-z",
        "--name-only",
        "--format=format:%x1e%h",
        "-n",
        &commits.to_string(),
        "HEAD",
        "--",
    ])?)?;
    let mut counts = BTreeMap::new();
    let mut pairs = BTreeMap::new();
    let (mut included, mut skipped) = (0, 0);
    for record in history.split('\x1e').skip(1) {
        let Some((commit, names)) = record.split_once('\n') else {
            continue;
        };
        let commit = commit.trim_end_matches('\0');
        let files: BTreeSet<_> = names
            .split('\0')
            .filter(|p| {
                ((p.starts_with("crates/") || p.starts_with("tools/"))
                    && (p.ends_with(".rs") || p.ends_with("/Cargo.toml"))
                    && !p.ends_with("/generated.rs"))
                    || (p.starts_with("contracts/") && p.ends_with(".json"))
            })
            .collect();
        if files.len() > max_files {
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
    report.notes.push(format!("计入 {included} 个含源码或契约的非合并提交，略过 {skipped} 个超过 {max_files} 个文件的提交。分母为改动任一文件的提交数，按历史路径统计。"));
    Ok(())
}
