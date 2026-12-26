use super::{
    corpus::Corpus,
    native::{Native, Skin},
    Report,
};
use anyhow::{ensure, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

mod recall;
mod windows;
use recall::Recall;
use windows::{notices, window};

type Sale = (i64, i64, i64);
type Windows = BTreeMap<String, BTreeSet<Sale>>;

static FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*\|\s*([^=\n|}{]+?)\s*=\s*([^\n]*)").unwrap());
pub(super) fn fields(src: &str) -> BTreeMap<&str, &str> {
    FIELD
        .captures_iter(src)
        .map(|c| {
            (
                c.get(1).unwrap().as_str().trim(),
                c.get(2).unwrap().as_str().trim(),
            )
        })
        .collect()
}
fn native_shop(approach: &str) -> bool {
    approach
        .split(['、', '/', '，'])
        .any(|part| part.trim() == "采购中心")
}
fn wiki_shop(approach: &str) -> bool {
    approach
        .trim()
        .strip_prefix("采购中心")
        .is_some_and(|s| s.is_empty() || s.starts_with(['/', '、', '，']))
}

fn fetch_catalog(native: &Native, wiki: &mut Corpus) -> Result<Vec<String>> {
    let titles = wiki.prefix("时装回廊/")?;
    ensure!(!titles.is_empty(), "没有时装目录");
    wiki.fetch(titles.clone())?;
    let mut other = BTreeSet::new();
    for t in &titles {
        for row in super::templates(wiki.confirmed(t)?, "干员时装") {
            let f = fields(row);
            let Some(s) = f
                .get("干员名")
                .zip(f.get("时装名"))
                .and_then(|(a, b)| native.find_skin(a, b))
            else {
                continue;
            };
            if f.get("限时时间")
                .and_then(|v| window(v))
                .is_some_and(|(a, _)| s.first > a)
            {
                other.extend(notices(native, s));
            }
        }
    }
    wiki.fetch(other)?;
    Ok(titles)
}

pub(super) fn generate(
    native: &Native,
    wiki: &mut Corpus,
    old: &Value,
    report: &mut Report,
) -> Result<Value> {
    let titles = fetch_catalog(native, wiki)?;
    let recall = Recall::load(native, wiki, report)?;
    let intervals = old
        .get("windows")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?
        .unwrap_or_default();
    let mut catalog = Catalog {
        recall,
        intervals,
        seen: BTreeSet::new(),
        direct: Windows::new(),
        count: 0,
    };
    for title in &titles {
        for block in super::templates(wiki.confirmed(title)?, "干员时装") {
            catalog.record(native, wiki, block, report)?;
        }
    }
    catalog.finish(old, report)
}

struct Catalog {
    recall: Recall,
    intervals: Windows,
    direct: Windows,
    seen: BTreeSet<String>,
    count: usize,
}

impl Catalog {
    fn record(
        &mut self,
        native: &Native,
        wiki: &Corpus,
        block: &str,
        report: &mut Report,
    ) -> Result<()> {
        let f = fields(block);
        if !f.get("获得途径").is_some_and(|s| wiki_shop(s)) {
            return Ok(());
        }
        let owner = f.get("干员名").copied().unwrap_or("");
        let skin = f.get("时装名").copied().unwrap_or("");
        let Some(s) = native
            .find_skin(owner, skin)
            .filter(|s| native_shop(&s.via))
        else {
            report.skip("原包时装", format!("{owner}/{skin}"));
            return Ok(());
        };
        ensure!(
            self.seen.insert(s.id.clone()),
            "时装在源目录中不唯一 {skin}"
        );
        let listing = windows::Listing {
            owner,
            skin,
            entry: s,
            fields: &f,
        };
        let mut written = false;
        for (key, when) in &f {
            let Some(sale) = listing.sale(key, when, report) else {
                continue;
            };
            let Some(sale) =
                windows::resolve_launch(native, wiki, s, key, sale, &mut self.intervals, report)
            else {
                continue;
            };
            written = true;
            if *key == "回顾时间1" && self.recall.record(&s.id, sale) {
                continue;
            }
            self.direct.entry(s.id.clone()).or_default().insert(sale);
        }
        if written {
            self.count += 1;
        }
        Ok(())
    }

    fn finish(self, old: &Value, report: &mut Report) -> Result<Value> {
        let Self {
            count,
            mut intervals,
            direct,
            recall,
            ..
        } = self;
        ensure!(
            count > 0 && recall.complete(),
            "风尚来源缺少唯一时间窗口；保留原文件"
        );
        report.fact("skins", "direct", json!(direct));
        recall.report(report);
        recall.remove_windows(&mut intervals);
        merge_direct(&mut intervals, direct, report);
        let ranges = recall.ranges(old, report)?;
        let mut result = old.clone();
        result["windows"] = json!(intervals);
        result["recall"] = json!({"periods":ranges,"members":recall.intro});
        report.count("时装", "原包与PRTS匹配的采购中心时装", count);
        report.count(
            "时装",
            "直售窗口",
            intervals.values().map(BTreeSet::len).sum(),
        );
        report.count("时装", "风尚首批成员", recall.intro.len());
        report.count("时装", "共享风尚批次", ranges.len());
        Ok(result)
    }
}

fn merge_direct(intervals: &mut Windows, direct: Windows, report: &mut Report) {
    for (id, rows) in direct {
        let prev = intervals.entry(id.clone()).or_default();
        for row in rows {
            if prev
                .iter()
                .any(|x| x.0 == row.0 && x.1 == row.1 && x.2 != row.2)
            {
                report.skip("保留已有时装同窗价格冲突", format!("{id}/{}", row.0));
                continue;
            }
            prev.insert(row);
        }
    }
}
