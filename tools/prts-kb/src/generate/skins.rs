use super::{corpus::Corpus, native::Native, Report};
use anyhow::{ensure, Context, Result};
use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d{4})年\s*(\d{1,2})月\s*(\d{1,2})日\s*(\d{1,2})[:：](\d{2})").unwrap()
});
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
fn window(v: &str) -> Option<(i64, i64)> {
    let mut times = DATE.captures_iter(v).filter_map(|m| {
        let t =
            NaiveDate::from_ymd_opt(m[1].parse().ok()?, m[2].parse().ok()?, m[3].parse().ok()?)?
                .and_hms_opt(m[4].parse().ok()?, m[5].parse().ok()?, 0)?;
        Some(
            FixedOffset::east_opt(8 * 3600)?
                .from_local_datetime(&t)
                .single()?
                .timestamp(),
        )
    });
    let a = times.next()?;
    let b = times.next()?.checked_add(59)?;
    (a < b && times.next().is_none()).then_some((a, b))
}
fn price(s: &str, a: i64, b: i64) -> Option<i64> {
    if s == "18→15" {
        // 海猫通讯 2019-10-15 降价公告；横跨维护窗口的记录不分摊。
        let utc8 = FixedOffset::east_opt(8 * 3600)?;
        let lo = utc8
            .with_ymd_and_hms(2019, 10, 15, 0, 0, 0)
            .single()?
            .timestamp();
        let hi = lo + 86400;
        return if b >= 0 && b < lo {
            Some(18)
        } else if a >= hi {
            Some(15)
        } else {
            None
        };
    }
    let n = s.trim().parse::<i64>().ok()?;
    (n >= 0).then_some(n)
}
static PARTDATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:(\d{4})年)?\s*(\d{1,2})月\s*(\d{1,2})日\s*(\d{1,2})[:：](\d{2})").unwrap()
});
fn notices(n: &Native, s: &super::native::Skin) -> BTreeSet<String> {
    let day = super::native::date(s.first);
    n.editions
        .values()
        .filter(|e| super::native::date(e.start) == day)
        .flat_map(|e| e.titles())
        .map(|t| format!("{t}/活动公告"))
        .collect()
}
fn confirmed_launch(wiki: &Corpus, ns: &Native, s: &super::native::Skin) -> Option<(i64, i64)> {
    let day = super::native::date(s.first)?;
    let mut offers = BTreeSet::new();
    for title in notices(ns, s) {
        let Some(text) = wiki.get(&title) else {
            continue;
        };
        for section in text.split("\n==") {
            let mut lines = section.lines();
            let heading = lines.next().unwrap_or("");
            if !heading.contains("新装") || !heading.contains("上架") {
                continue;
            }
            if !section.lines().any(|l| {
                l.contains(&format!("“{}”", s.name))
                    && l.rsplit('-')
                        .next()
                        .is_some_and(|name| name.trim_matches([' ', '}', '\'']).trim() == s.owner)
            }) {
                continue;
            }
            for line in lines.filter(|s| s.contains("贩售时间") || s.contains("活动时间")) {
                let moments: Vec<_> = PARTDATE
                    .captures_iter(line)
                    .filter_map(|c| {
                        let year = c
                            .get(1)
                            .and_then(|a| a.as_str().parse().ok())
                            .unwrap_or(day.year());
                        let d =
                            NaiveDate::from_ymd_opt(year, c[2].parse().ok()?, c[3].parse().ok()?)?
                                .and_hms_opt(c[4].parse().ok()?, c[5].parse().ok()?, 0)?;
                        FixedOffset::east_opt(8 * 3600)?
                            .from_local_datetime(&d)
                            .single()
                            .map(|t| t.timestamp())
                    })
                    .collect();
                if let [a, b] = moments.as_slice() {
                    if *a >= s.first && super::native::date(*a) == Some(day) && a < b {
                        offers.insert((*a, *b + 59));
                    }
                }
            }
        }
    }
    (offers.len() == 1).then(|| offers.pop_first()).flatten()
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
fn members(
    v: &Value,
    first: Option<usize>,
    ns: &Native,
    out: &mut BTreeMap<String, usize>,
    issues: &mut Report,
) -> Result<()> {
    if let Some(a) = v.as_array() {
        let i = first.context("风尚列表缺少批次编号")?;
        for s in a {
            let word = s.as_str().context("风尚回顾条目不是文本")?;
            let a: Vec<_> = word.splitn(3, '|').collect();
            let Some(skin) = a
                .get(2)
                .and_then(|n| ns.find_skin(a[0], n))
                .filter(|s| native_shop(&s.via))
            else {
                issues.skip("风尚回顾", word);
                continue;
            };
            ensure!(
                out.insert(skin.id.clone(), i).is_none(),
                "风尚回顾成员重复 {}",
                skin.id
            );
        }
    } else if let Some(o) = v.as_object() {
        for (n, w) in o {
            let batch = n.strip_prefix('e').and_then(|i| i.parse().ok()).or(first);
            members(w, batch, ns, out, issues)?;
        }
    } else {
        anyhow::bail!("风尚回顾结构变化")
    }
    Ok(())
}
pub(super) fn generate(
    native: &Native,
    wiki: &mut Corpus,
    old: &Value,
    report: &mut Report,
) -> Result<Value> {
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
    let recall_title = "模板:RhodesFashion/data";
    wiki.fetch([recall_title.to_owned()])?;
    let recall: Value = serde_json::from_str(wiki.confirmed(recall_title)?)?;
    let mut join = BTreeMap::new();
    members(&recall["retroSkin"], None, native, &mut join, report)?;
    let calendar = recall["event"].as_array().context("未找到风尚期次")?;
    let mut valid_batch = BTreeSet::new();
    for v in calendar {
        let b = v["ecount"].as_u64().context("风尚期次缺失")? as usize;
        ensure!(valid_batch.insert(b), "风尚批次重复 {b}");
    }
    ensure!(
        valid_batch.iter().copied().eq(1..=valid_batch.len()) && !valid_batch.is_empty(),
        "风尚期次不连续"
    );
    let mut seen = BTreeSet::new();
    let mut intervals: BTreeMap<String, BTreeSet<(i64, i64, i64)>> = BTreeMap::new();
    if let Some(x) = old.get("windows") {
        intervals = serde_json::from_value(x.clone())?;
    }
    let mut periods: BTreeMap<usize, BTreeSet<(i64, i64)>> = BTreeMap::new();
    let mut intro: BTreeMap<String, (usize, i64)> = BTreeMap::new();
    let mut first_recall: BTreeMap<String, BTreeSet<(i64, i64, i64)>> = BTreeMap::new();
    let mut direct = BTreeMap::<String, BTreeSet<(i64, i64, i64)>>::new();
    let mut count = 0;
    for t in &titles {
        let body = wiki.confirmed(t)?;
        for block in super::templates(body, "干员时装") {
            let f = fields(block);
            if !f.get("获得途径").is_some_and(|s| wiki_shop(s)) {
                continue;
            }
            let owner = f.get("干员名").copied().unwrap_or("");
            let skin = f.get("时装名").copied().unwrap_or("");
            let Some(s) = native
                .find_skin(owner, skin)
                .filter(|s| native_shop(&s.via))
            else {
                report.skip("原包时装", format!("{owner}/{skin}"));
                continue;
            };
            ensure!(seen.insert(s.id.clone()), "时装在源目录中不唯一 {skin}");
            let mut written = 0;
            for (key, when) in &f {
                let recall = key.starts_with("回顾时间");
                if *key != "限时时间" && !key.starts_with("复刻时间") && !recall {
                    continue;
                };
                let pk = if *key == "限时时间" {
                    "价格".to_owned()
                } else {
                    key.replace("时间", "价格")
                };
                let ck = pk.replace("价格", "价格单位");
                if !matches!(
                    f.get(ck.as_str()).copied(),
                    None | Some("") | Some("源石") | Some("至纯源石")
                ) {
                    continue;
                }
                let raw = f.get(pk.as_str()).copied().unwrap_or("");
                let Some((mut a, mut b)) = (if raw == "0" && when.starts_with("常驻") && s.first > 0
                {
                    Some((s.first, -1))
                } else {
                    window(when)
                }) else {
                    if !raw.is_empty() {
                        report.skip("时装档期", format!("{owner}/{skin}/{key}"));
                    }
                    continue;
                };
                let Some(n) = price(raw, a, b) else {
                    report.skip("时装定价", format!("{owner}/{skin}/{pk}={raw}"));
                    continue;
                };
                if s.first > a {
                    if *key == "限时时间" {
                        if let Some(next) = confirmed_launch(wiki, native, s) {
                            if let Some(prev) = intervals.get_mut(&s.id) {
                                prev.remove(&(a, b, n));
                            }
                            (a, b) = next;
                            report.count("时装", "原生上线日与同期开售公告纠正首期", 1);
                        } else {
                            report.skip(
                                "时装起点早于同版 GetTime，运行时不开放",
                                format!("{} / {a} < {}", s.id, s.first),
                            );
                            continue;
                        }
                    } else {
                        report.skip("时装复刻早于原包", s.id.clone());
                        continue;
                    }
                }
                let value = (a, b, n);
                written += 1;
                if *key == "回顾时间1" {
                    if let Some(batch) = join.get(&s.id).copied() {
                        periods.entry(batch).or_default().insert((a, b));
                        intro.insert(s.id.clone(), (batch, n));
                        first_recall.entry(s.id.clone()).or_default().insert(value);
                        continue;
                    }
                }
                direct.entry(s.id.clone()).or_default().insert(value);
            }
            if written > 0 {
                count += 1
            }
        }
    }
    ensure!(
        count > 0
            && valid_batch
                .iter()
                .all(|b| periods.get(b).is_some_and(|p| p.len() == 1)),
        "风尚来源缺少唯一时间窗口；保留原文件"
    );
    report.fact("skins", "direct", json!(direct));
    report.fact("skins", "recallPeriods", json!(periods));
    report.fact("skins", "recallMembers", json!(intro));
    for (id, rows) in &first_recall {
        if let Some(prev) = intervals.get_mut(id) {
            for r in rows {
                prev.remove(r);
            }
        }
    }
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
    for id in join.keys().filter(|id| !intro.contains_key(*id)) {
        report.skip("风尚回顾无确证价", id);
    }
    let ranges: Vec<_> = valid_batch
        .iter()
        .map(|b| *periods[b].first().unwrap())
        .collect();
    ensure!(ranges.windows(2).all(|v| v[0].0 < v[1].0), "风尚期序异常");
    if let Some(existing) = old.get("recall") {
        let before: Vec<(i64, i64)> = serde_json::from_value(existing["periods"].clone())?;
        ensure!(
            ranges.starts_with(&before),
            "风尚期次不再是已知日历的延伸；保留原表"
        );
        let before: BTreeMap<String, (usize, i64)> =
            serde_json::from_value(existing["members"].clone())?;
        ensure!(
            before.iter().all(|(id, fact)| intro.get(id) == Some(fact)),
            "风尚成员/历史价格范围缩短或变化；保留原表"
        );
    }
    let mut result = old.clone();
    result["windows"] = json!(intervals);
    result["recall"] = json!({"periods":ranges,"members":intro});
    report.count("时装", "原包与PRTS匹配的采购中心时装", count);
    report.count(
        "时装",
        "直售窗口",
        intervals.values().map(BTreeSet::len).sum(),
    );
    report.count("时装", "风尚首批成员", intro.len());
    report.count("时装", "共享风尚批次", ranges.len());
    Ok(result)
}
