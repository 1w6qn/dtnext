use crate::{html, now, save_json, Catalog, Entry, Index, Section, Snapshot, INDEX, PAGES};
use anyhow::{bail, ensure, Context, Result};
use clap::Args;
use indexmap::IndexMap;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use reqwest::{blocking::Client, header};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, path::Path, thread::sleep, time::Duration};

#[derive(Args)]
pub(super) struct Options {
    /// 忽略本地修订号，全部重抓
    #[arg(long)]
    force: bool,
    /// 只查询修订号并预览待抓取页面，不写入快照和索引
    #[arg(long)]
    dry_run: bool,
    /// 页面之间的间隔秒数
    #[arg(long, default_value_t = 1.0)]
    delay: f64,
}

#[derive(Deserialize)]
struct Response {
    query: Option<Query>,
    parse: Option<ParsedPage>,
}

#[derive(Deserialize)]
struct ApiError {
    code: String,
    info: String,
}

#[derive(Deserialize)]
struct Query {
    #[serde(default)]
    normalized: Vec<Alias>,
    #[serde(default)]
    redirects: Vec<Alias>,
    pages: Vec<PageInfo>,
}

#[derive(Deserialize)]
struct Alias {
    from: String,
    to: String,
}

#[derive(Deserialize)]
struct PageInfo {
    title: String,
    #[serde(default)]
    missing: bool,
    lastrevid: Option<u64>,
    #[serde(default)]
    revisions: Vec<Revision>,
}

#[derive(Deserialize)]
struct Revision {
    timestamp: String,
}

struct Remote {
    id: u64,
    timestamp: Option<String>,
}

#[derive(Deserialize)]
struct ParsedPage {
    title: String,
    pageid: u64,
    revid: u64,
    sections: Vec<Section>,
    text: String,
    wikitext: String,
}

pub(super) struct Wiki {
    client: Client,
    api: String,
}

impl Wiki {
    pub(super) fn new(site: &str) -> Result<Self> {
        let client = Client::builder()
            .user_agent("DoctorateNext-PRTS-KB/0.1 (local research)")
            .timeout(Duration::from_secs(90))
            .build()?;
        Ok(Self {
            client,
            api: format!("{site}/api.php"),
        })
    }

    fn request(&self, params: &[(&str, &str)]) -> Result<Response> {
        Ok(serde_json::from_value(self.raw(params)?)?)
    }

    pub(super) fn raw(&self, params: &[(&str, &str)]) -> Result<serde_json::Value> {
        for attempt in 0..4 {
            let response = self
                .client
                .get(&self.api)
                .header(header::ACCEPT, "application/json")
                .header(header::ACCEPT_LANGUAGE, "zh-CN,zh;q=0.9,en;q=0.8")
                .header(header::REFERER, self.api.trim_end_matches("api.php"))
                .query(&[("format", "json"), ("formatversion", "2")])
                .query(params)
                .send();
            let mut wait = 1 << attempt;
            match response {
                Ok(resp)
                    if attempt < 3
                        && matches!(resp.status().as_u16(), 429 | 500 | 502 | 503 | 504) =>
                {
                    wait = resp
                        .headers()
                        .get(header::RETRY_AFTER)
                        .and_then(|s| s.to_str().ok()?.parse().ok())
                        .unwrap_or(wait);
                    eprintln!("HTTP {}，{wait}s 后重试", resp.status());
                }
                Err(error) if attempt < 3 => eprintln!("请求失败（{error}），{wait}s 后重试"),
                response => {
                    let data: serde_json::Value = response?.error_for_status()?.json()?;
                    if let Some(raw) = data.get("error") {
                        let error: ApiError = serde_json::from_value(raw.clone())?;
                        bail!("{} {}", error.code, error.info);
                    }
                    return Ok(data);
                }
            }
            sleep(Duration::from_secs(wait));
        }
        unreachable!()
    }

    fn revisions(&self, titles: &[&str], index: &mut Index) -> Result<HashMap<String, Remote>> {
        let mut revisions = HashMap::new();
        for batch in titles.chunks(50) {
            let query = self
                .request(&[
                    ("action", "query"),
                    ("redirects", "1"),
                    ("titles", &batch.join("|")),
                    ("prop", "info|revisions"),
                    ("rvprop", "ids|timestamp"),
                ])?
                .query
                .context("PRTS 响应缺少 query")?;
            for alias in query.normalized.into_iter().chain(query.redirects) {
                index.aliases.insert(alias.from, alias.to);
            }
            for page in query.pages {
                if !page.missing {
                    let id = page
                        .lastrevid
                        .with_context(|| format!("{} 缺少修订号", page.title))?;
                    let timestamp = page.revisions.into_iter().next().map(|r| r.timestamp);
                    revisions.insert(page.title, Remote { id, timestamp });
                }
            }
        }
        Ok(revisions)
    }

    fn fetch(&self, index: &Index, remote: Remote) -> Result<Entry> {
        let revid = remote.id;
        let page = self
            .request(&[
                ("action", "parse"),
                ("oldid", &revid.to_string()),
                ("prop", "text|wikitext|sections|revid"),
            ])?
            .parse
            .context("PRTS 响应缺少 parse")?;
        ensure!(page.revid == revid, "PRTS 返回的修订号与请求不符");
        let text = html::extract_text(&page.text);
        let safe = page
            .title
            .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "-");
        let file = format!("{}_{}.json", page.pageid, safe.trim().replace(' ', "_"));
        const PATH: &AsciiSet = &NON_ALPHANUMERIC
            .remove(b'-')
            .remove(b'_')
            .remove(b'.')
            .remove(b'~')
            .remove(b'/');
        let title = page.title.replace(' ', "_");
        let url = format!(
            "{}/w/{}?oldid={revid}",
            index.site,
            utf8_percent_encode(&title, PATH)
        );
        let snapshot = Snapshot {
            title: page.title,
            pageid: page.pageid,
            revid,
            timestamp: remote.timestamp,
            url,
            license: index.license.name.clone(),
            license_url: index.license.url.clone(),
            fetched_at: now(),
            sections: page.sections,
            sha256: serde_json::json!({
                "text": format!("{:x}", Sha256::digest(text.as_bytes())),
                "wikitext": format!("{:x}", Sha256::digest(page.wikitext.as_bytes())),
            }),
            text,
            wikitext: page.wikitext,
        };
        let entry = snapshot.entry(file)?;
        save_json(&Path::new(PAGES).join(&entry.file), &snapshot, false)?;
        Ok(entry)
    }
}

struct PlannedPage<'a> {
    requested: &'a str,
    topics: Vec<String>,
    local: Option<Entry>,
    remote: Option<Remote>,
}

impl PlannedPage<'_> {
    fn local_revision(&self) -> Option<u64> {
        self.local
            .as_ref()
            .filter(|entry| Path::new(PAGES).join(&entry.file).is_file())
            .map(|entry| entry.revid)
    }
}

fn status(plan: IndexMap<String, PlannedPage<'_>>) {
    let (mut current, mut stale, mut missing_local, mut missing_remote) = (0, 0, 0, 0);
    for (title, page) in plan {
        match (&page.remote, page.local_revision()) {
            (None, _) => {
                missing_remote += 1;
                println!("[远端缺失] {} -> {title}", page.requested);
            }
            (Some(remote), None) => {
                missing_local += 1;
                println!("[本地缺失] {title} (远端 r{})", remote.id);
            }
            (Some(remote), Some(id)) if id != remote.id => {
                stale += 1;
                println!("[有更新] {title}: 本地 r{id} -> 远端 r{}", remote.id);
            }
            _ => current += 1,
        }
    }
    println!("一致 {current}，有更新 {stale}，本地缺失 {missing_local}，远端缺失 {missing_remote}");
}

pub(super) fn run(catalog: &Catalog, mut old: Index, options: Option<Options>) -> Result<()> {
    let wiki = Wiki::new(&catalog.site)?;
    let pages = catalog.pages();
    let mut index = Index::new(catalog);
    index.aliases = old.aliases;
    let mut remote = wiki.revisions(&pages.keys().copied().collect::<Vec<_>>(), &mut index)?;
    let mut plan = IndexMap::new();
    for (requested, topics) in pages {
        let title = index.resolve(requested);
        let page = plan.entry(title.to_owned()).or_insert_with(|| PlannedPage {
            requested,
            topics: Vec::new(),
            local: old.pages.swap_remove(title),
            remote: remote.remove(title),
        });
        for topic in topics {
            if !page.topics.iter().any(|id| id == topic) {
                page.topics.push(topic.into());
            }
        }
    }
    let Some(options) = options else {
        status(plan);
        return Ok(());
    };
    let delay = Duration::try_from_secs_f64(options.delay).context("--delay 必须是非负秒数")?;
    let (mut fetched, mut skipped, mut failed) = (0, 0, 0);
    for (title, page) in plan {
        let revision = page.local_revision();
        let requested = page.requested;
        let Some(remote) = page.remote else {
            println!("[缺失] {requested} -> {title}");
            index.missing.push(title);
            continue;
        };
        let entry = if revision == Some(remote.id) && !options.force {
            skipped += 1;
            page.local
        } else if options.dry_run {
            println!("[待抓取] {requested} -> {title} (r{})", remote.id);
            fetched += 1;
            continue;
        } else {
            println!("[抓取] {requested} -> {title} (r{})", remote.id);
            match wiki.fetch(&index, remote) {
                Ok(entry) => {
                    fetched += 1;
                    sleep(delay);
                    Some(entry)
                }
                Err(error) => {
                    failed += 1;
                    eprintln!("  失败：{error:#}");
                    page.local
                }
            }
        };
        if let Some(mut entry) = entry {
            entry.topics = page.topics;
            index.pages.insert(title, entry);
        }
    }
    let missing = index.missing.len();
    if options.dry_run {
        println!("预览：待抓取 {fetched}，跳过 {skipped}，缺失 {missing}");
        return Ok(());
    }
    index.generated_at = now();
    save_json(Path::new(INDEX), &index, true)?;
    println!("完成：抓取 {fetched}，跳过 {skipped}，失败 {failed}，缺失 {missing}；索引 {INDEX}");
    ensure!(failed == 0, "有 {failed} 个页面同步失败");
    Ok(())
}
