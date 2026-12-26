use super::{native_shop, Corpus, Native, Report, Sale, Windows};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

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

#[derive(Default)]
pub(super) struct Recall {
    members: BTreeMap<String, usize>,
    batches: BTreeSet<usize>,
    periods: BTreeMap<usize, BTreeSet<(i64, i64)>>,
    pub(super) intro: BTreeMap<String, (usize, i64)>,
    windows: Windows,
}

impl Recall {
    pub(super) fn load(native: &Native, wiki: &mut Corpus, report: &mut Report) -> Result<Self> {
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
        Ok(Self {
            members: join,
            batches: valid_batch,
            ..Self::default()
        })
    }

    pub(super) fn record(&mut self, id: &str, sale: Sale) -> bool {
        let Some(batch) = self.members.get(id).copied() else {
            return false;
        };
        let (start, end, price) = sale;
        self.periods.entry(batch).or_default().insert((start, end));
        self.intro.insert(id.to_owned(), (batch, price));
        self.windows.entry(id.to_owned()).or_default().insert(sale);
        true
    }

    pub(super) fn complete(&self) -> bool {
        self.batches
            .iter()
            .all(|b| self.periods.get(b).is_some_and(|p| p.len() == 1))
    }

    pub(super) fn report(&self, report: &mut Report) {
        report.fact("skins", "recallPeriods", json!(self.periods));
        report.fact("skins", "recallMembers", json!(self.intro));
    }

    pub(super) fn remove_windows(&self, intervals: &mut Windows) {
        for (id, rows) in &self.windows {
            if let Some(prev) = intervals.get_mut(id) {
                for r in rows {
                    prev.remove(r);
                }
            }
        }
    }

    pub(super) fn ranges(&self, old: &Value, report: &mut Report) -> Result<Vec<(i64, i64)>> {
        for id in self
            .members
            .keys()
            .filter(|id| !self.intro.contains_key(*id))
        {
            report.skip("风尚回顾无确证价", id);
        }
        let ranges: Vec<_> = self
            .batches
            .iter()
            .map(|b| *self.periods[b].first().unwrap())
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
                before
                    .iter()
                    .all(|(id, fact)| self.intro.get(id) == Some(fact)),
                "风尚成员/历史价格范围缩短或变化；保留原表"
            );
        }
        Ok(ranges)
    }
}
