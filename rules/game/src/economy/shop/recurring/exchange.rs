use super::*;

mod pools;
use pools::PoolOffers;

const FIRST_CLASSIC: &str = "CLASSIC_37_0_1";

// 2023-04-06 的首池预载时间在维护期间，两个凭证区随版本开放才可兑换。
fn classic_launch(pkg: &Package) -> Option<i64> {
    let open = pkg.gacha_pool(FIRST_CLASSIC)?.i64("OpenTime")?;
    Some(open.max(date("2023-04-06 16:00")?))
}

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
        let month = ExchangeMonth::at(now);
        let mut rows: Vec<_> = table["goodList"]
            .array_items()
            .filter_map(|row| {
                if kind == ShopListKind::Extra && row["item"]["id"] == "mod_unlock_token" {
                    month.extra_module(row)
                } else {
                    good_window_open(row, now).then(|| row.clone())
                }
            })
            .collect();
        if kind == ShopListKind::Extra {
            return Cow::Owned(json!({"goodList":rows}));
        }
        let Some(gacha) = gacha else {
            return Cow::Borrowed(table);
        };
        let high = kind == ShopListKind::High;
        let prefix = if high { "HS" } else { "KS" };
        let progress = month.append_monthly(pkg, table, &mut rows, high, prefix);
        for pool in gacha.active_pools(now) {
            let start = if pool.pool_id == FIRST_CLASSIC {
                let Some(open) = classic_launch(pkg).filter(|&ts| ts <= now) else { continue };
                open
            } else {
                pool.open_time
            };
            PoolOffers { rows: &mut rows, pool, start, pkg, prefix }
                .append_goods(&self.exchange_facts, high, now);
        }
        Cow::Owned(finish(table, rows, progress))
    }
}

struct ExchangeMonth {
    now: i64,
    index: i64,
    start: i64,
    end: i64,
}

impl ExchangeMonth {
    fn at(now: i64) -> Self {
        let (year, month, start, end) = month(now);
        Self {
            now,
            index: year * 12 + month,
            start,
            end,
        }
    }

    fn extra_module(&self, template: &Value) -> Option<Value> {
        // 采购凭证区的历史货单只有截止时间。从第九章开放起，每个游戏月独立限购。
        let start = self.start.max(date("2021-09-17 16:00")?);
        if self.now < start {
            return None;
        }
        let anchor = Self::at(template.field_i64("goodEndTime")?);
        let issue = template.field_str("goodId")?
            .strip_prefix("ES_xShdShopMonth")?.strip_suffix("_1")?.parse::<i64>().ok()?;
        let issue = issue + self.index - anchor.index;
        let mut row = template.clone();
        row["goodId"] = json!(format!("ES_xShdShopMonth{issue}_1"));
        row["goodStartTime"] = json!(start);
        row["goodEndTime"] = json!(self.end);
        Some(row)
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
            let launch = if is_mod {
                date("2021-08-03 16:00")
            } else if !high || prog.starts_with("CCC") {
                classic_launch(pkg)
            } else {
                Some(self.start)
            };
            let Some(start) = launch.filter(|&ts| ts <= self.now) else { continue };
            let new_id = format!("{prefix}_{}", base_index + shift);
            if !rows.iter().any(|r| r["goodId"] == new_id) {
                let mut row = old.clone();
                row["goodId"] = json!(new_id);
                row["goodStartTime"] = json!(self.start.max(start));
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
