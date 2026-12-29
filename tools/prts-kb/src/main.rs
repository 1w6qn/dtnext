mod generate;
mod html;
mod query;
mod sync;

use anyhow::{ensure, Context, Result};
use chrono::{SecondsFormat, Utc};
use clap::Parser;
use indexmap::IndexMap;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const PAGES: &str = "data/prts/pages";
const INDEX: &str = "data/prts/index.json";

/// DoctorateNext · Oracle PRTS 机制知识库同步与检索
#[derive(Parser)]
#[command(bin_name = "cargo xtask kb")]
enum Kb {
    /// 从 PRTS 与指定原包生成服务端所需的业务数据
    Generate(generate::Options),
    /// 根据页面清单和本地快照离线重建索引
    RebuildIndex {
        #[arg(long, default_value = INDEX)]
        output_path: PathBuf,
    },
    /// 按主题列出本地收录状态
    List,
    /// 输出单页正文
    Show(query::Show),
    /// 在本地快照中检索
    Search(query::Search),
    /// 比对远端修订号
    Status,
    /// 增量抓取清单页面
    Sync(sync::Options),
}

#[derive(Deserialize)]
struct Catalog {
    version: u32,
    site: String,
    topics: Vec<Topic>,
}

#[derive(Deserialize)]
struct Topic {
    id: String,
    title: String,
    note: String,
    pages: Vec<String>,
}

impl Catalog {
    fn pages(&self) -> IndexMap<&str, Vec<&str>> {
        let mut pages = IndexMap::<&str, Vec<&str>>::new();
        for topic in &self.topics {
            for title in &topic.pages {
                let topics = pages.entry(title).or_default();
                if !topics.contains(&topic.id.as_str()) {
                    topics.push(&topic.id);
                }
            }
        }
        pages
    }

    fn list(&self, index: &Index) {
        for topic in &self.topics {
            println!("\n## {} ({})\n{}", topic.title, topic.id, topic.note);
            for title in &topic.pages {
                match index.pages.get(index.resolve(title)) {
                    Some(page) => println!(
                        "  {title:<24} r{}  {:>3} 节  {:>7} 字  {}",
                        page.revid, page.section_count, page.chars, page.file
                    ),
                    None => println!("  {title:<24} 未抓取"),
                }
            }
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Index {
    version: u32,
    site: String,
    pages: IndexMap<String, Entry>,
    aliases: IndexMap<String, String>,
    missing: Vec<String>,
    license: License,
    generated_at: String,
}

#[derive(Deserialize, Serialize, PartialEq)]
struct License {
    name: String,
    url: String,
}

#[derive(Deserialize, Serialize)]
struct Entry {
    pageid: u64,
    revid: u64,
    timestamp: Option<String>,
    file: String,
    topics: Vec<String>,
    section_count: usize,
    chars: usize,
    url: String,
}

impl Entry {
    fn load(&self, title: &str) -> Result<Snapshot> {
        let page: Snapshot = read_json(&Path::new(PAGES).join(&self.file))?;
        ensure!(
            page.title == title && page.pageid == self.pageid && page.revid == self.revid,
            "{title} 的快照与索引不一致，请先运行 cargo xtask kb rebuild-index"
        );
        Ok(page)
    }
}

#[derive(Deserialize, Serialize)]
struct Snapshot {
    title: String,
    pageid: u64,
    revid: u64,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    timestamp: Option<String>,
    url: String,
    license: String,
    license_url: String,
    #[serde(skip_deserializing)]
    fetched_at: String,
    sections: Vec<Section>,
    #[serde(skip_deserializing)]
    sha256: serde_json::Value,
    text: String,
    #[serde(skip_deserializing)]
    wikitext: String,
}

#[derive(Deserialize, Serialize)]
struct Section {
    number: String,
    line: String,
    level: String,
    anchor: String,
}

impl Snapshot {
    fn entry(&self, file: String) -> Result<Entry> {
        ensure!(
            !self.title.is_empty() && self.pageid > 0 && self.revid > 0,
            "快照标识无效"
        );
        Ok(Entry {
            pageid: self.pageid,
            revid: self.revid,
            timestamp: self.timestamp.clone(),
            file,
            topics: Vec::new(),
            section_count: self.sections.len(),
            chars: self.text.chars().count(),
            url: self.url.clone(),
        })
    }
}

impl Index {
    fn new(catalog: &Catalog) -> Self {
        Self {
            version: 1,
            site: catalog.site.clone(),
            pages: IndexMap::new(),
            aliases: IndexMap::new(),
            missing: Vec::new(),
            license: License {
                name: "CC BY-NC-SA 4.0".into(),
                url: "https://creativecommons.org/licenses/by-nc-sa/4.0/".into(),
            },
            generated_at: now(),
        }
    }

    fn resolve<'a>(&'a self, mut title: &'a str) -> &'a str {
        for _ in 0..self.aliases.len() {
            let Some(next) = self.aliases.get(title) else {
                break;
            };
            title = next;
        }
        title
    }

    fn rebuild(catalog: &Catalog, output: &Path) -> Result<()> {
        let mut snapshots = HashMap::new();
        for entry in fs::read_dir(PAGES)? {
            let path = entry?.path();
            if path.extension().is_none_or(|ext| ext != "json") || !path.metadata()?.is_file() {
                continue;
            }
            let page: Snapshot = read_json(&path)?;
            let file = path
                .file_name()
                .and_then(|s| s.to_str())
                .context("文件名无效")?;
            let entry = page
                .entry(file.into())
                .with_context(|| format!("读取快照失败 {}", path.display()))?;
            let title = page.title;
            let license = License {
                name: page.license,
                url: page.license_url,
            };
            ensure!(
                snapshots.insert(title.clone(), (entry, license)).is_none(),
                "快照标题重复 {title}"
            );
        }
        let mut index = Self::new(catalog);
        for (title, topics) in catalog.pages() {
            let (mut page, license) = snapshots
                .remove(title)
                .with_context(|| format!("缺少本地快照 {title}"))?;
            if index.pages.is_empty() {
                index.license = license;
            } else {
                ensure!(index.license == license, "快照许可声明不一致 {title}");
            }
            page.topics = topics.into_iter().map(String::from).collect();
            index.pages.insert(title.into(), page);
        }
        ensure!(!index.pages.is_empty(), "页面清单为空");
        save_json(output, &index, true)?;
        println!("已重建 PRTS 索引 {}", output.display());
        Ok(())
    }
}

fn now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("读取失败 {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("解析失败 {}", path.display()))
}

fn save_json(path: &Path, value: &impl Serialize, pretty: bool) -> Result<()> {
    let dir = path.parent().context("输出路径无效")?;
    fs::create_dir_all(dir)?;
    let mut file = NamedTempFile::new_in(dir)?;
    let json = if pretty {
        serde_json::to_vec_pretty(value)?
    } else {
        serde_json::to_vec(value)?
    };
    file.write_all(&json)?;
    writeln!(file)?;
    file.persist(path)?;
    Ok(())
}

fn main() -> Result<()> {
    let command = Kb::parse();
    let catalog: Catalog = read_json(Path::new("tools/prts-kb/pages.json"))?;
    ensure!(catalog.version == 1, "不支持的页面清单版本");
    let load_index = |required: bool| -> Result<Index> {
        if !Path::new(INDEX).try_exists()? {
            ensure!(
                !required,
                "缺少本地索引，请先运行 cargo xtask kb rebuild-index"
            );
            return Ok(Index::new(&catalog));
        }
        let index: Index = read_json(Path::new(INDEX))?;
        ensure!(index.version == 1, "不支持的索引版本");
        Ok(index)
    };
    match command {
        Kb::Generate(options) => options.run(&catalog.site),
        Kb::RebuildIndex { output_path } => Index::rebuild(&catalog, &output_path),
        Kb::List => Ok(catalog.list(&load_index(true)?)),
        Kb::Show(show) => show.run(&load_index(true)?),
        Kb::Search(search) => search.run(&catalog, &load_index(true)?),
        Kb::Status => sync::run(&catalog, load_index(false)?, None),
        Kb::Sync(options) => sync::run(&catalog, load_index(false)?, Some(options)),
    }
}
