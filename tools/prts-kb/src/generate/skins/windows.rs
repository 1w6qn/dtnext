use super::super::native;
use super::{Corpus, Native, Report, Sale, Skin, Windows};
use chrono::{Datelike, FixedOffset, NaiveDate, TimeZone};
use regex::Regex;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};

static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\d{4})年\s*(\d{1,2})月\s*(\d{1,2})日\s*(\d{1,2})[:：](\d{2})").unwrap()
});
pub(super) fn window(v: &str) -> Option<(i64, i64)> {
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
        // 海猫通讯 2019-10-15 降价公告。横跨维护窗口的记录不分摊。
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
pub(super) fn notices(n: &Native, s: &Skin) -> BTreeSet<String> {
    let day = native::date(s.first);
    n.editions
        .values()
        .filter(|e| native::date(e.start) == day)
        .flat_map(|e| e.titles())
        .map(|t| format!("{t}/活动公告"))
        .collect()
}
fn confirmed_launch(wiki: &Corpus, ns: &Native, s: &Skin) -> Option<(i64, i64)> {
    let day = native::date(s.first)?;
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
                    if *a >= s.first && native::date(*a) == Some(day) && a < b {
                        offers.insert((*a, *b + 59));
                    }
                }
            }
        }
    }
    (offers.len() == 1).then(|| offers.pop_first()).flatten()
}

pub(super) struct Listing<'a> {
    pub(super) owner: &'a str,
    pub(super) skin: &'a str,
    pub(super) entry: &'a Skin,
    pub(super) fields: &'a BTreeMap<&'a str, &'a str>,
}

impl Listing<'_> {
    pub(super) fn sale(&self, key: &str, when: &str, report: &mut Report) -> Option<Sale> {
        let Self {
            owner,
            skin,
            entry: s,
            fields: f,
        } = *self;
        let recall = key.starts_with("回顾时间");
        if key != "限时时间" && !key.starts_with("复刻时间") && !recall {
            return None;
        };
        let pk = if key == "限时时间" {
            "价格".to_owned()
        } else {
            key.replace("时间", "价格")
        };
        let ck = pk.replace("价格", "价格单位");
        if !matches!(
            f.get(ck.as_str()).copied(),
            None | Some("") | Some("源石") | Some("至纯源石")
        ) {
            return None;
        }
        let raw = f.get(pk.as_str()).copied().unwrap_or("");
        let Some((a, b)) = (if raw == "0" && when.starts_with("常驻") && s.first > 0 {
            Some((s.first, -1))
        } else {
            window(when)
        }) else {
            if !raw.is_empty() {
                report.skip("时装档期", format!("{owner}/{skin}/{key}"));
            }
            return None;
        };
        let Some(n) = price(raw, a, b) else {
            report.skip("时装定价", format!("{owner}/{skin}/{pk}={raw}"));
            return None;
        };
        Some((a, b, n))
    }
}

pub(super) fn resolve_launch(
    native: &Native,
    wiki: &Corpus,
    s: &Skin,
    key: &str,
    sale: Sale,
    intervals: &mut Windows,
    report: &mut Report,
) -> Option<Sale> {
    let (a, _, n) = sale;
    if s.first <= a {
        return Some(sale);
    }
    if key != "限时时间" {
        report.skip("时装复刻早于原包", s.id.clone());
        return None;
    }
    let Some((start, end)) = confirmed_launch(wiki, native, s) else {
        report.skip(
            "时装起点早于同版 GetTime，运行时不开放",
            format!("{} / {a} < {}", s.id, s.first),
        );
        return None;
    };
    if let Some(prev) = intervals.get_mut(&s.id) {
        prev.remove(&sale);
    }
    report.count("时装", "原生上线日与同期开售公告纠正首期", 1);
    Some((start, end, n))
}
