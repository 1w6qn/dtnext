use super::{corpus::Corpus, native::Native, skins::fields, Report};
use anyhow::{ensure, Result};
use chrono::{FixedOffset, TimeZone};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
static CHAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{\{干员头像\s*\|\s*([^}|]+)").unwrap());
static INCLUDE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\{\{\s*#lst\s*:\s*([^{}|]+)\|\s*pick\s*}}").unwrap());
static YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[（(](20\d{2})(?:[^）)]*)[）)]").unwrap());
static CLOCK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:(\d{4})年)?\s*(\d{1,2})月\s*(\d{1,2})日\s*(\d{1,2})[:：](\d{2})").unwrap()
});
fn announcement(title: &str) -> Option<(String, i32)> {
    let year = YEAR.captures(title)?[1].parse::<i32>().ok()?;
    let ordinal = year - 2019;
    if title.contains("感谢") {
        Some((format!("感谢庆典{year}/活动公告"), year))
    } else if title.contains("周年") {
        let names = [
            "零", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十",
        ];
        Some((
            format!(
                "{}周年庆典/活动公告",
                names.get(usize::try_from(ordinal).ok()?)?
            ),
            year,
        ))
    } else {
        None
    }
}
fn moment(s: &str, year: i32, require_year: bool) -> Option<i64> {
    let c = CLOCK.captures(s)?;
    if require_year && c.get(1).is_none() {
        return None;
    }
    let y = c
        .get(1)
        .map(|x| x.as_str().parse())
        .transpose()
        .ok()?
        .unwrap_or(year);
    FixedOffset::east_opt(8 * 3600)?
        .with_ymd_and_hms(
            y,
            c[2].parse().ok()?,
            c[3].parse().ok()?,
            c[4].parse().ok()?,
            c[5].parse().ok()?,
            0,
        )
        .single()
        .map(|v| v.timestamp())
}
fn period(doc: &str, display: &str, year: i32) -> Option<(i64, i64)> {
    let lines: Vec<_> = doc.lines().collect();
    let hits: Vec<_> = lines
        .iter()
        .enumerate()
        .filter(|(_, s)| {
            s.contains(&format!("【{display}】"))
                && (s.contains("过期时间") || s.contains("使用期限截止"))
        })
        .collect();
    let [(i, expiry)] = &hits[..] else {
        return None;
    };
    let end = moment(expiry, year, true)? + 60; // Rules 的 endTs 是排他上界，公告 03:59 包含整分钟。
    let section = lines[..*i]
        .iter()
        .rposition(|line| line.trim_start().starts_with("=="))
        .unwrap_or(0);
    let prior = &lines[section..*i];
    let sale = prior.iter().rposition(|l| {
        l.contains("售卖时间") || l.contains("售卖期间") || l.contains("售卖时段")
    })?;
    if !prior[sale..]
        .iter()
        .any(|s| s.contains("组合包内容") && s.contains(display))
    {
        return None;
    }
    let start_line = prior[sale].split(['-', '~', '～', '—', '－']).next()?;
    let start = moment(start_line, year, false)?;
    (start < end).then_some((start, end))
}
pub fn generate(n: &Native, w: &mut Corpus, old: &Value, report: &mut Report) -> Result<Value> {
    let mut names: BTreeSet<_> = n.vouchers.values().cloned().collect();
    names.retain(|s| !s.is_empty());
    let mut titles = BTreeSet::new();
    for name in names {
        titles.extend(w.prefix(&name)?);
    }
    ensure!(!titles.is_empty(), "未获得凭证目录");
    w.fetch(titles.clone())?;
    let mut look = BTreeSet::new();
    for title in &titles {
        if let Some(body) = w.get(title) {
            if let Some(c) = INCLUDE.captures(body) {
                look.insert(c[1].trim().to_owned());
            }
            if let Some((a, _)) = announcement(title) {
                look.insert(a);
            }
        }
    }
    w.fetch(look)?;
    let mut result = old.clone();
    let mut unique = BTreeMap::<String, (String, Vec<String>, Option<(i64, i64)>)>::new();
    let mut ambiguous = BTreeSet::new();
    for title in &titles {
        let Some(body) = w.get(title) else { continue };
        let Some(info) = super::templates(body, "道具信息").next() else {
            continue;
        };
        let f = fields(info);
        let Some(raw) = f.get("itemId") else { continue };
        let display = f
            .get("显示名称")
            .or_else(|| f.get("名称"))
            .copied()
            .unwrap_or("");
        let icon = f.get("iconId").copied().unwrap_or("");
        let desc = f.get("描述").copied().unwrap_or("");
        let id = if n.vouchers.get(*raw).is_some_and(|name| name == display) {
            (*raw).to_owned()
        } else {
            let matches: Vec<_> = n
                .identity
                .iter()
                .filter(|(_, (name, i, d))| {
                    name == display
                        && i == icon
                        && d == desc
                        && !icon.is_empty()
                        && !desc.is_empty()
                })
                .map(|(id, _)| id)
                .collect();
            let [mapped] = &matches[..] else {
                report.skip("凭证原包ID不匹配", &title);
                continue;
            };
            (*mapped).clone()
        };
        if n.identity
            .get(&id)
            .is_some_and(|(_, _, d)| d.starts_with("可从") && d.ends_with("名干员之中选择其一。"))
        {
            report.count("凭证", "选择范围由原包闭合描述直接给出", 1);
            continue;
        }
        let source = if let Some(c) = INCLUDE.captures(body) {
            let Some(s) = w.get(c[1].trim()) else {
                report.skip("缺少被引用的凭证名单", title);
                continue;
            };
            s
        } else {
            body
        };
        let tables: Vec<_> = source
            .split("{|")
            .skip(1)
            .filter_map(|s| s.split_once("\n|}").map(|v| v.0))
            .filter(|s| s.contains("{{干员头像"))
            .collect();
        let table = if let [only] = &tables[..] {
            *only
        } else {
            let scope = if display.contains("中坚") {
                "中坚寻访范围"
            } else {
                "标准寻访范围"
            };
            let set: Vec<_> = tables
                .into_iter()
                .filter(|s| {
                    s.split("{{干员头像")
                        .next()
                        .is_some_and(|b| b.contains(scope))
                })
                .collect();
            let [matched] = &set[..] else {
                report.skip("凭证标准/中坚范围未唯一分列", title);
                continue;
            };
            *matched
        };
        let Some(ids) = CHAR
            .captures_iter(table)
            .map(|c| n.find_operator(c[1].trim()).cloned())
            .collect::<Option<Vec<_>>>()
        else {
            report.skip("凭证名单有未能唯一确认的干员", title);
            continue;
        };
        let check: BTreeSet<_> = ids.iter().collect();
        if ids.is_empty() || check.len() != ids.len() {
            report.skip("空或重复的凭证候选", title);
            continue;
        }
        let dates = announcement(title).and_then(|(a, y)| period(w.get(&a)?, display, y));
        let entry = (title.clone(), ids, dates);
        if unique
            .get(&id)
            .is_some_and(|prior| prior.1 != entry.1 || prior.2 != entry.2)
        {
            ambiguous.insert(id.clone());
        }
        unique.insert(id, entry);
    }
    for (id, (title, ids, period)) in unique {
        if ambiguous.contains(&id) {
            report.skip("凭证ID关联多个不一致期次", title);
            continue;
        }
        report.fact("vouchers", &id, json!([title, ids, period]));
        let value = &mut result[&id];
        if value.is_null() {
            *value = json!({"voucherType":"CHAR_VOUCHER","pickNum":1})
        }
        if value["voucherType"] != "CHAR_VOUCHER" || value["pickNum"] != 1 {
            report.skip("凭证协议并非单选", id);
            continue;
        }
        value["itemList"] = json!(ids
            .iter()
            .map(|id| json!({"id":id,"count":1,"type":"CHAR"}))
            .collect::<Vec<_>>());
        if let Some((s, e)) = period {
            value["validTimeInfo"] = json!({"startTs":s,"endTs":e});
            report.count("凭证", "公告核实实际可用期间", 1)
        } else if announcement(&title).is_some() {
            value.as_object_mut().unwrap().remove("validTimeInfo");
            report.skip("凭证无可核实有效期，仅预览", title)
        }
        report.count("凭证", "可唯一还原的自选名单", 1);
    }
    Ok(result)
}
