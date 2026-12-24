use crate::sync::Wiki;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::{thread, time::Duration};

#[derive(Default, Deserialize, Serialize)]
pub(super) struct Sources {
    pub site: String,
    pub license: String,
    #[serde(default)]
    lists: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pages: BTreeMap<String, Option<String>>,
    #[serde(default)]
    aliases: BTreeMap<String, String>,
    #[serde(default)]
    pub resolved: BTreeMap<String, BTreeMap<String, Value>>,
}
pub(super) struct Corpus {
    pub data: Sources,
    api: Option<Wiki>,
    delay: Duration,
}
impl Corpus {
    pub fn new(input: Option<&Path>, site: &str, delay_ms: u64) -> Result<Self> {
        let data = if let Some(path) = input {
            let data: Sources = crate::read_json(path)?;
            ensure!(
                data.site == site && data.license == "CC BY-NC-SA 4.0",
                "调查输入的站点或许可与清单不符"
            );
            data
        } else {
            Sources {
                site: site.to_owned(),
                license: "CC BY-NC-SA 4.0".into(),
                ..Default::default()
            }
        };
        Ok(Self {
            data,
            api: if input.is_some() {
                None
            } else {
                Some(Wiki::new(site)?)
            },
            delay: Duration::from_millis(delay_ms),
        })
    }
    pub fn prefix(&mut self, prefix: &str) -> Result<Vec<String>> {
        if let Some(t) = self.data.lists.get(prefix) {
            return Ok(t.clone());
        }
        let api = self
            .api
            .as_ref()
            .with_context(|| format!("离线输入缺少标题索引 {prefix}"))?;
        let mut next = None::<String>;
        let mut found = BTreeSet::new();
        let mut cursors = BTreeSet::new();
        loop {
            let mut p = vec![
                ("action", "query"),
                ("list", "allpages"),
                ("apprefix", prefix),
                ("aplimit", "500"),
            ];
            if let Some(cursor) = next.as_deref() {
                p.push(("apcontinue", cursor))
            }
            let v: Value = api.raw(&p)?;
            let rows = v
                .pointer("/query/allpages")
                .and_then(Value::as_array)
                .context("PRTS 缺少 allpages")?;
            for row in rows {
                let title = row["title"].as_str().context("PRTS 标题缺失")?;
                ensure!(title.starts_with(prefix), "意外的标题 {title}");
                found.insert(title.to_owned());
            }
            next = v
                .pointer("/continue/apcontinue")
                .and_then(Value::as_str)
                .map(str::to_owned);
            thread::sleep(self.delay);
            if let Some(k) = &next {
                ensure!(cursors.insert(k.clone()), "PRTS 分页游标重复")
            } else {
                break;
            }
        }
        let found: Vec<_> = found.into_iter().collect();
        self.data.lists.insert(prefix.to_owned(), found.clone());
        Ok(found)
    }
    pub fn fetch(&mut self, titles: impl IntoIterator<Item = String>) -> Result<()> {
        let titles: Vec<_> = titles
            .into_iter()
            .filter(|t| !self.data.pages.contains_key(t) && !self.data.aliases.contains_key(t))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if titles.is_empty() {
            return Ok(());
        }
        let api = self.api.as_ref().with_context(|| {
            format!(
                "离线输入缺少{}条标题（首个 {}），不会使用不完整源",
                titles.len(),
                titles[0]
            )
        })?;
        for batch in titles.chunks(10) {
            let joined = batch.join("|");
            let v: Value = api.raw(&[
                ("action", "query"),
                ("prop", "revisions"),
                ("rvprop", "content"),
                ("rvslots", "main"),
                ("titles", &joined),
                ("redirects", "1"),
            ])?;
            let q = v.get("query").context("PRTS 缺少 query")?;
            let mut alias = BTreeMap::new();
            let mut mapped = BTreeMap::new();
            for key in ["normalized", "redirects"] {
                for a in q[key].as_array().into_iter().flatten() {
                    alias.insert(
                        a["from"].as_str().context("缺少来源标题")?,
                        a["to"].as_str().context("缺少跳转标题")?,
                    );
                }
            }
            for a in q["pages"].as_array().context("PRTS 缺少 pages")? {
                let name = a["title"].as_str().context("缺少标题")?;
                let body = if a["missing"] == true {
                    None
                } else {
                    let text = a
                        .pointer("/revisions/0/slots/main/content")
                        .and_then(Value::as_str)
                        .with_context(|| format!("{name} 缺少可读修订"))?;
                    ensure!(!text.trim().is_empty(), "{name} 为空");
                    Some(text.to_owned())
                };
                mapped.insert(name, body);
            }
            for title in batch {
                let mut name = title.as_str();
                let mut seen = BTreeSet::new();
                while let Some(new) = alias.get(name) {
                    ensure!(seen.insert(name), "跳转循环 {name}");
                    name = new;
                }
                let body = mapped
                    .get(name)
                    .with_context(|| format!("PRTS 结果截断：{title}"))?
                    .clone();
                if title != name {
                    self.data.aliases.insert(title.clone(), name.to_owned());
                }
                self.data.pages.insert(name.to_owned(), body);
            }
            thread::sleep(self.delay);
        }
        Ok(())
    }
    pub fn get(&self, title: &str) -> Option<&str> {
        self.data
            .pages
            .get(
                self.data
                    .aliases
                    .get(title)
                    .map(String::as_str)
                    .unwrap_or(title),
            )?
            .as_deref()
    }
    pub fn confirmed(&self, title: &str) -> Result<&str> {
        self.get(title)
            .with_context(|| format!("PRTS 找不到 {title}，保留已有数据"))
    }
    pub fn select<'a>(&'a self, titles: &[String], pred: impl Fn(&str) -> bool) -> Option<&'a str> {
        let mut hits = titles
            .iter()
            .filter_map(|t| self.get(t))
            .filter(|b| pred(b))
            .collect::<BTreeSet<_>>();
        (hits.len() == 1).then(|| hits.pop_first()).flatten()
    }
}
