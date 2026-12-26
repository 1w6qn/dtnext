use super::{source, Corpus, DropKey, Edition, Native, Offers, Report};
use regex::Regex;
use serde_json::json;
use std::{collections::BTreeSet, sync::LazyLock};

static STAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{关卡链接\|([^|}]+)").unwrap());
static REWARD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{关卡报酬\|([^{}]+)}}").unwrap());

#[derive(Default)]
struct Observations {
    offers: Offers,
    conflicting: BTreeSet<DropKey>,
}

pub(super) fn collect(native: &Native, wiki: &Corpus, report: &mut Report) -> Offers {
    let mut observations = Observations::default();
    for edition in native.editions.values() {
        let Some(src) = source(wiki, edition) else {
            continue;
        };
        if edition.wallets.is_empty() {
            continue;
        }
        for table in src.split("{|").skip(1) {
            if let Some((body, _)) = table.split_once("\n|}") {
                observations.table(native, edition, body);
            }
        }
    }
    let Observations {
        mut offers,
        conflicting,
    } = observations;
    for key in conflicting {
        offers.remove(&key);
        report.skip(
            "同表定额互斥",
            format!("{} {} {}", key.edition, key.stage, key.first),
        );
    }
    for (
        DropKey {
            edition,
            item,
            stage,
            first,
        },
        qty,
    ) in &offers
    {
        report.fact(
            "tokens",
            &format!(
                "{edition}/{item}/{stage}/{}",
                if *first { "first" } else { "repeat" }
            ),
            json!(qty),
        );
    }
    offers
}

#[derive(Clone, Copy)]
struct Columns {
    first: usize,
    repeat: usize,
}

impl Columns {
    fn parse(header: &str) -> Option<Self> {
        let names: Vec<_> = header.split("!!").collect();
        if !names.iter().any(|name| name.contains("关卡")) {
            return None;
        }
        Some(Self {
            first: names.iter().position(|name| name.contains("首次掉落"))?,
            repeat: names.iter().position(|name| name.contains("常规掉落"))?,
        })
    }
}

impl Observations {
    fn table(&mut self, native: &Native, edition: &Edition, body: &str) {
        let mut columns = None;
        let mut row = String::new();
        // 表中途会切换难度，遇到新表头时先按旧列定义结算上一行。
        for line in body.lines().chain(["|-"]) {
            let line = line.trim();
            let header = line.strip_prefix('!');
            if header.is_some() || line.starts_with("|-") {
                if let Some(columns) = columns {
                    self.row(native, edition, columns, &row);
                }
                row.clear();
                if let Some(header) = header {
                    columns = Columns::parse(header);
                }
            } else {
                row.push_str(line);
                row.push('\n');
            }
        }
    }

    fn row(&mut self, native: &Native, edition: &Edition, columns: Columns, row: &str) {
        let mut cells = Vec::new();
        for line in row.trim().lines() {
            if let Some(v) = line.trim_start().strip_prefix('|') {
                cells.extend(v.split("||").map(str::trim));
            }
        }
        let Some(c) = cells.first().and_then(|s| STAGE.captures(s)) else {
            return;
        };
        let code = c[1].trim();
        if cells
            .iter()
            .take(columns.first.min(columns.repeat))
            .any(|s| s.contains("突袭") || s.contains("遭遇"))
            || cells
                .iter()
                .any(|s| s.contains("colspan=") || s.contains("rowspan="))
        {
            return;
        }

        let Some(stage) = native
            .stage
            .get(code)
            .filter(|ids| ids.len() == 1)
            .and_then(|ids| ids.first())
        else {
            return;
        };
        for (index, first) in [(columns.first, true), (columns.repeat, false)] {
            let Some(cell) = cells.get(index) else {
                continue;
            };
            for reward in REWARD.captures_iter(cell) {
                let Some((item, amount)) = parse_reward(edition, &reward[1], first) else {
                    continue;
                };
                let key = DropKey {
                    edition: edition.id.clone(),
                    item: item.to_owned(),
                    stage: stage.clone(),
                    first,
                };
                if self
                    .offers
                    .insert(key.clone(), amount)
                    .is_some_and(|prev| amount != prev)
                {
                    self.conflicting.insert(key);
                }
            }
        }
    }
}

fn parse_reward<'a>(edition: &'a Edition, text: &str, first: bool) -> Option<(&'a str, i64)> {
    let fields: Vec<_> = text.split('|').map(str::trim).collect();
    let name = *fields.first()?;
    let mut items = edition
        .wallets
        .iter()
        .filter(|(_, title)| title.as_str() == name);
    let (item, _) = items.next()?;
    let condition = if first {
        "三星获得"
    } else {
        "固定掉落"
    };
    if items.next().is_some()
        || fields.get(1).copied() != Some(condition)
        || fields.iter().any(|s| s.contains("概率"))
    {
        return None;
    }
    let amount = fields
        .iter()
        .find_map(|s| s.strip_prefix("n=").and_then(|n| n.parse::<i64>().ok()))
        .filter(|n| *n > 0)?;
    Some((item, amount))
}
