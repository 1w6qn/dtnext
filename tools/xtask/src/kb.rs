use anyhow::{Context, Result, ensure};
use chrono::{SecondsFormat, Utc};
use clap::Parser;
use serde_json::{Map, Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Parser)]
#[command(bin_name = "cargo xtask kb", no_binary_name = true)]
enum Kb {
    /// 根据页面清单和本地 PRTS 快照离线重建索引
    RebuildIndex {
        #[arg(long, default_value = "data/prts/index.json")]
        output_path: PathBuf,
    },
}

struct Snapshot {
    page: Value,
    license: Value,
}

fn read_snapshot(path: &Path) -> Result<(String, Snapshot)> {
    let source: Value = serde_json::from_slice(&fs::read(path)?)?;
    let title = source["title"].as_str().context("缺少 title")?;
    let pageid = source["pageid"].as_u64().context("无效的 pageid")?;
    let revid = source["revid"].as_u64().context("无效的 revid")?;
    ensure!(!title.is_empty() && pageid > 0 && revid > 0, "快照标识无效");
    let timestamp = source.get("timestamp").context("缺少 timestamp")?;
    ensure!(
        timestamp.is_null() || timestamp.is_string(),
        "无效的 timestamp"
    );
    let sections = source["sections"].as_array().context("无效的 sections")?;
    let text = source["text"].as_str().context("缺少 text")?;
    let file = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("文件名无效")?;
    let page = json!({
        "pageid": pageid,
        "revid": revid,
        "timestamp": timestamp,
        "file": file,
        "topics": [],
        "section_count": sections.len(),
        "chars": text.chars().count(),
        "url": source["url"].as_str().context("缺少 url")?,
    });
    let license = json!({
        "name": source["license"].as_str().context("缺少 license")?,
        "url": source["license_url"].as_str().context("缺少 license_url")?,
    });
    Ok((title.into(), Snapshot { page, license }))
}

fn build_index() -> Result<Value> {
    let catalog: Value = serde_json::from_slice(&fs::read("tools/prts-kb/pages.json")?)?;
    ensure!(catalog["version"] == 1, "不支持的页面清单版本");
    let mut snapshots = HashMap::new();
    for entry in fs::read_dir("data/prts/pages")? {
        let path = entry?.path();
        if path.extension().is_none_or(|ext| ext != "json") || !path.metadata()?.is_file() {
            continue;
        }
        let (title, snapshot) =
            read_snapshot(&path).with_context(|| format!("读取快照失败 {}", path.display()))?;
        ensure!(
            snapshots.insert(title.clone(), snapshot).is_none(),
            "快照标题重复 {title}"
        );
    }

    let mut pages = Map::new();
    let mut license = None;
    for topic in catalog["topics"].as_array().context("清单缺少 topics")? {
        let id = topic["id"].as_str().context("主题缺少 id")?;
        for title in topic["pages"].as_array().context("主题缺少 pages")? {
            let title = title.as_str().context("页面标题无效")?;
            let snapshot = snapshots
                .get(title)
                .with_context(|| format!("缺少本地快照 {title}"))?;
            ensure!(
                *license.get_or_insert(&snapshot.license) == &snapshot.license,
                "快照许可声明不一致 {title}"
            );
            let page = pages.entry(title).or_insert_with(|| snapshot.page.clone());
            let topics = page["topics"].as_array_mut().unwrap();
            if !topics.iter().any(|topic| topic == id) {
                topics.push(Value::from(id));
            }
        }
    }
    ensure!(!pages.is_empty(), "页面清单为空");
    Ok(json!({
        "version": 1,
        "site": catalog["site"].as_str().context("清单缺少 site")?,
        "pages": pages,
        "aliases": {},
        "missing": [],
        "license": license,
        "generated_at": Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
    }))
}

pub(crate) fn run(args: &[String]) -> Result<()> {
    let Kb::RebuildIndex { output_path } = Kb::parse_from(args);
    let index = build_index()?;
    let mut output = NamedTempFile::new_in(output_path.parent().context("索引路径无效")?)?;
    writeln!(output, "{index:#}")?;
    output.persist(&output_path)?;
    println!("已重建 PRTS 索引 {}", output_path.display());
    Ok(())
}
