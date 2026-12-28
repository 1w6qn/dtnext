use super::*;

mod pools;
use pools::PoolOffers;

impl ShopTables {
    pub(crate) fn exchange_at(
        &self,
        kind: ShopListKind,
        package: Option<&Package>,
        gacha: Option<&GachaTables>,
        now: i64,
    ) -> Cow<'_, Value> {
        let table = self.table(kind);
        let Some(pkg) = package.filter(|_| self.original) else {
            return Cow::Borrowed(table);
        };
        let mut rows: Vec<_> = table["goodList"]
            .array_items()
            .filter(|r| good_window_open(r, now))
            .cloned()
            .collect();
        let month = ExchangeMonth::at(now);
        if kind == ShopListKind::Extra {
            month.append_extra(table, &mut rows);
            return Cow::Owned(json!({"goodList":rows}));
        }
        let Some(gacha) = gacha else {
            return Cow::Borrowed(table);
        };
        let high = kind == ShopListKind::High;
        let prefix = if high { "HS" } else { "KS" };
        let progress = month.append_monthly(pkg, table, &mut rows, high, prefix);
        for pool in gacha.active_pools(now) {
            PoolOffers {
                rows: &mut rows,
                pool,
                pkg,
                prefix,
            }
            .append_goods(&self.exchange_facts, high, now);
        }
        Cow::Owned(finish(table, rows, progress))
    }
}

struct ExchangeMonth {
    index: i64,
    start: i64,
    end: i64,
}

impl ExchangeMonth {
    fn at(now: i64) -> Self {
        let (year, month, start, end) = month(now);
        Self {
            index: year * 12 + month,
            start,
            end,
        }
    }

    fn append_extra(&self, table: &Value, rows: &mut Vec<Value>) {
        let Some((old, anchor)) = table["goodList"]
            .array_items()
            .find(|r| r["item"]["id"] == "mod_unlock_token")
            .and_then(|old| Some((old, old.field_i64("goodEndTime")?)))
        else {
            return;
        };
        let (year, month, _, _) = month(anchor);
        let n = 22 + self.index - year * 12 - month;
        if n > 0 && !rows.iter().any(|r| r["item"]["id"] == "mod_unlock_token") {
            let mut row = old.clone();
            row["goodId"] = json!(format!("ES_xShdShopMonth{n}_1"));
            row["goodStartTime"] = json!(self.start);
            row["goodEndTime"] = json!(self.end);
            rows.push(row);
        }
    }

    fn append_monthly(
        &self,
        pkg: &Package,
        table: &Value,
        rows: &mut Vec<Value>,
        high: bool,
        prefix: &str,
    ) -> Map<String, Value> {
        let mut progress = Map::new();
        for old in table["goodList"].array_items() {
            let id = old["goodId"].str_or_empty();
            let prog = old["progressGoodId"].str_or_empty();
            let is_mod = high && old["item"]["id"] == "mod_unlock_token";
            let Some(base_index) = id
                .strip_prefix(prefix)
                .and_then(|s| s.strip_prefix('_'))
                .and_then(|s| s.parse::<i64>().ok())
            else {
                continue;
            };
            if !is_mod
                && !(prog.starts_with("AAA") || prog.starts_with("BBB") || prog.starts_with("CCC"))
            {
                continue;
            }
            let Some(anchor) = old["goodStartTime"].as_i64() else {
                continue;
            };
            let (by, bm, _, _) = month(anchor);
            let shift = self.index - by * 12 - bm;
            let prog_id = if is_mod {
                String::new()
            } else {
                let Ok(n) = prog[3..].parse::<i64>() else {
                    continue;
                };
                // 中坚寻访券 2023 年 4 至 12 月使用 CCC1..9，次年起与 AAA 同号。
                let issue = if prog.starts_with("CCC") && self.index < 2024 * 12 + 1 {
                    self.index - (2023 * 12 + 3)
                } else {
                    n + shift
                };
                if issue < 1 {
                    continue;
                }
                format!("{}{}", &prog[..3], issue)
            };
            let new_id = format!("{prefix}_{}", base_index + shift);
            if !rows.iter().any(|r| r["goodId"] == new_id) {
                let mut row = old.clone();
                row["goodId"] = json!(new_id);
                row["goodStartTime"] = json!(self.start);
                row["goodEndTime"] = json!(self.end);
                if !is_mod {
                    row["progressGoodId"] = json!(prog_id);
                }
                rows.push(row);
            }
            if !is_mod {
                if let Some(tiers) = table["progressGoodList"]
                    .get(&prog_id)
                    .or_else(|| table["progressGoodList"].get(prog))
                    .filter(|tiers| valid_tiers(pkg, tiers))
                {
                    progress.insert(prog_id, tiers.clone());
                }
            }
        }
        progress
    }
}

fn valid_tiers(pkg: &Package, tiers: &Value) -> bool {
    tiers.array_items().all(|row| grantable(pkg, &row["item"]))
}

fn finish(table: &Value, mut rows: Vec<Value>, mut progress: Map<String, Value>) -> Value {
    for q in &rows {
        if let Some(id) = q.field_str("progressGoodId").filter(|s| !s.is_empty()) {
            if let Some(tiers) = table["progressGoodList"].get(id) {
                progress
                    .entry(id.to_owned())
                    .or_insert_with(|| tiers.clone());
            }
        }
    }
    rows.retain(|r| {
        r.field_str("progressGoodId")
            .filter(|p| !p.is_empty())
            .is_none_or(|key| progress.contains_key(key))
    });
    rows.sort_by_key(|r| {
        (
            r.field_i64("priority"),
            r.field_i64("number"),
            r["goodId"].str_or_empty().to_owned(),
        )
    });
    json!({"goodList":rows,"progressGoodList":progress,"newFlag":[]})
}
