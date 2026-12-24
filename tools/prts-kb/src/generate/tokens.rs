use super::{corpus::Corpus, native::Native, shops::source, Report};
use anyhow::{Context, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
static STAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{关卡链接\|([^|}]+)").unwrap());
static REWARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{关卡报酬\|([^{}]+)}}").unwrap());
type Fact = (String, String, String, bool);
pub(super) fn generate(
    n: &Native,
    p: &dtnext_data::Package,
    w: &Corpus,
    old: &Value,
    report: &mut Report,
) -> Result<Value> {
    let mut offered = BTreeMap::<Fact, i64>::new();
    let mut conflicting = BTreeSet::new();
    for e in n.editions.values() {
        let Some(src) = source(w, e) else { continue };
        if e.wallets.is_empty() {
            continue;
        }
        // 表头可能在同表中切换成普通/遭遇/突袭；按当前首通列和常规列分别取数。
        for table in src.split("{|").skip(1) {
            let Some((table, _)) = table.split_once("\n|}") else {
                continue;
            };
            let mut header: Vec<&str> = Vec::new();
            let mut row = String::new();
            let mut parse = |row: &str, head: &[&str]| {
                let Some((fi, re)) = head
                    .iter()
                    .position(|s| s.contains("首次掉落"))
                    .zip(head.iter().position(|s| s.contains("常规掉落")))
                else {
                    return;
                };
                if !head.iter().any(|s| s.contains("关卡")) {
                    return;
                }
                let mut cells = Vec::new();
                for line in row.trim().lines() {
                    if let Some(v) = line.trim_start().strip_prefix('|') {
                        cells.extend(v.split("||").map(str::trim))
                    }
                }
                let Some(c) = cells.first().and_then(|s| STAGE.captures(s)) else {
                    return;
                };
                let code = c[1].trim();
                if cells
                    .iter()
                    .take(fi.min(re))
                    .any(|s| s.contains("突袭") || s.contains("遭遇"))
                    || cells
                        .iter()
                        .any(|s| s.contains("colspan=") || s.contains("rowspan="))
                {
                    return;
                }
                let Some(sid) = n
                    .stage
                    .get(code)
                    .filter(|s| s.len() == 1)
                    .and_then(|s| s.first())
                else {
                    return;
                };
                for (i, first) in [(fi, true), (re, false)] {
                    let Some(cell) = cells.get(i) else { continue };
                    for m in REWARD.captures_iter(cell) {
                        let vs: Vec<_> = m[1].split('|').map(str::trim).collect();
                        let coin: Vec<_> = e
                            .wallets
                            .iter()
                            .filter(|(_, name)| Some(name.as_str()) == vs.first().copied())
                            .map(|(id, _)| id)
                            .collect();
                        let [id] = &coin[..] else { continue };
                        let cond = vs.get(1).copied().unwrap_or("");
                        if cond
                            != if first {
                                "三星获得"
                            } else {
                                "固定掉落"
                            }
                            || vs.iter().any(|v| v.contains("概率"))
                        {
                            continue;
                        }
                        let Some(q) = vs
                            .iter()
                            .find_map(|v| v.strip_prefix("n=").and_then(|n| n.parse::<i64>().ok()))
                            .filter(|v| *v > 0)
                        else {
                            continue;
                        };
                        let key = (e.id.clone(), (*id).clone(), sid.to_owned(), first);
                        if offered.insert(key.clone(), q).is_some_and(|prev| q != prev) {
                            conflicting.insert(key);
                        }
                    }
                }
            };
            for line in table.lines().chain(["|-"]) {
                let l = line.trim();
                if let Some(h) = l.strip_prefix('!') {
                    parse(&row, &header);
                    row.clear();
                    header = h.split("!!").collect();
                } else if l.starts_with("|-") {
                    parse(&row, &header);
                    row.clear()
                } else {
                    row.push_str(l);
                    row.push('\n')
                }
            }
        }
    }
    for k in &conflicting {
        offered.remove(k);
        report.skip("同表定额互斥", format!("{} {} {}", k.0, k.2, k.3));
    }
    for ((ed, coin, stage, first), qty) in &offered {
        report.fact(
            "tokens",
            &format!(
                "{ed}/{coin}/{stage}/{}",
                if *first { "first" } else { "repeat" }
            ),
            json!(qty),
        );
    }
    let mut result = old.clone();
    let mut facts: BTreeMap<String, BTreeMap<String, BTreeMap<String, [Option<i64>; 2]>>> = old
        .get("eventTokens")
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()?
        .unwrap_or_default();
    let mut matches = 0;
    let mut add = 0;
    let mut untouched = Vec::new();
    for row in old["fixed"].as_array().context("离线掉落缺少 fixed")? {
        let key = row["edition"]
            .as_str()
            .zip(row["item"].as_str())
            .zip(row["stage"].as_str())
            .zip(row["first"].as_bool())
            .map(|(((e, i), s), first)| (e.to_owned(), i.to_owned(), s.to_owned(), first));
        if row["rank"] == 3 {
            if let Some(k) = key {
                if let Some(q) = offered.get(&k).copied() {
                    if row["count"] == q {
                        matches += 1;
                    } else {
                        report.skip(
                            "公开定额与已验证值冲突",
                            format!("{}/{}/{:?}", k.0, k.2, k.3),
                        );
                        offered.remove(&k);
                        untouched.push(row);
                        continue;
                    }
                    if !super::stage_scope(p, &k.0, &k.2, &k.1) {
                        offered.remove(&k);
                        untouched.push(row);
                    }
                    continue;
                }
            }
        }
        untouched.push(row);
    }
    let count = offered.len();
    for ((e, i, s, first), value) in offered {
        if !super::stage_scope(p, &e, &s, &i) {
            report.skip("定额与原包活动/关卡无法关联", format!("{e}/{s}"));
            continue;
        }
        if first
            && p.record("stage_table", "Stages", &s)
                .and_then(|r| r.table("StageDropInfo"))
                .is_some_and(|v| {
                    ["FirstCompleteRewards", "FirstPassRewards"]
                        .iter()
                        .any(|k| {
                            v.records(k)
                                .any(|r| r.str("Id") == Some(&i) && r.i64("Count") == Some(value))
                        })
                })
        {
            report.count("掉落", "已由原包直接给定", 1);
            continue;
        }
        let slot = &mut facts
            .entry(e)
            .or_default()
            .entry(i)
            .or_default()
            .entry(s)
            .or_default()[usize::from(!first)];
        if slot.is_some_and(|prior| prior != value) {
            report.skip("新来源与原有活动定额矛盾", "保留已核对值");
            continue;
        }
        if slot.is_none() {
            add += 1
        }
        *slot = Some(value);
    }
    result["eventTokens"] = json!(facts);
    result["fixed"] = json!(untouched);
    report.count("掉落", "逐栏识别原包实体", count);
    report.count("掉落", "同值迁出旧版清单", matches);
    report.count("掉落", "核对后进入活动定额范围", add);
    Ok(result)
}
