use super::{parse::sheets, source, unique, Corpus, Edition, Native, Offer, Report, Sheet};
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::BTreeMap;

mod local;

type Candidates<'a> = BTreeMap<&'a str, Vec<(Value, usize)>>;

pub fn generate(native: &Native, wiki: &Corpus, old: &Value, report: &mut Report) -> Result<Value> {
    let mut result = old.clone();
    let mut matched = 0;
    let mut old_verified = 0;
    let mut candidates = Candidates::new();
    for edition in native.editions.values().filter(|e| !e.shop.is_empty()) {
        let Some((coin, sheet)) = match_sheet(native, wiki, edition, report) else {
            continue;
        };
        let rows = sheet.offers().count();
        matched += rows;
        report.fact("activities", &edition.id, facts(coin, &sheet));
        if !sheet.bad.is_empty() {
            report.skip(
                "无法完整还原的货架",
                format!("{}: {}", edition.id, sheet.bad.join(" / ")),
            );
            continue;
        }

        let previous = old.get(&edition.shop);
        if let Some(shop) = previous {
            if shop.is_null() {
                continue;
            }
            if !local::belongs_to(shop, edition) {
                old_verified += verify_existing(edition, shop, coin, &sheet, report);
                continue;
            }
        }
        let Some(shop) = local::build(edition, coin, &sheet) else {
            if previous.is_none() {
                report.skip("有特殊分组或门槛，不新增", &edition.id);
            }
            continue;
        };
        if previous.is_some_and(|old| !local::preserves_goods(old, &shop)) {
            report.skip("保留已发本地商品的ID、价格和库存", &edition.shop);
            continue;
        }
        candidates
            .entry(&edition.shop)
            .or_default()
            .push((shop, rows));
    }

    let published = publish(native, candidates, &mut result, report);
    report.count("活动商店", "唯一关联原包实体的行", matched);
    report.count("活动商店", "原有货架同时验证数量限购价格", old_verified);
    report.count("活动商店", "补齐缺失货架行数", published);
    Ok(result)
}

fn match_sheet<'a>(
    native: &Native,
    wiki: &Corpus,
    edition: &'a Edition,
    report: &mut Report,
) -> Option<(&'a str, Sheet)> {
    let Some(src) = source(wiki, edition) else {
        report.skip("活动页与原包开服日不符", &edition.id);
        return None;
    };
    let matched = unique(sheets(src, native).into_iter().filter_map(|sheet| {
        let (coin, _) = unique(
            edition
                .wallets
                .iter()
                .filter(|(_, name)| **name == sheet.currency),
        )?;
        Some((coin.as_str(), sheet))
    }));
    if matched.is_none() {
        report.skip("没有唯一同币种货架", &edition.id);
    }
    matched
}

fn facts(coin: &str, sheet: &Sheet) -> Value {
    json!([
        coin,
        sheet.title,
        sheet
            .groups
            .iter()
            .map(|g| json!([
                g.name,
                g.rows
                    .iter()
                    .map(|r| json!([r.it.id, r.it.ty, r.count, r.avail, r.price, r.step]))
                    .collect::<Vec<_>>()
            ]))
            .collect::<Vec<_>>(),
        sheet.bad
    ])
}

fn publish(
    native: &Native,
    candidates: Candidates<'_>,
    result: &mut Value,
    report: &mut Report,
) -> usize {
    let mut published = 0;
    for (id, options) in candidates {
        let Some((shop, rows)) = unique(options.into_iter()) else {
            report.skip("多期复用同一货架需独立映射", id);
            continue;
        };
        if native.editions.values().filter(|e| e.shop == id).count() != 1 {
            report.skip("原包跨期复用同一货架", id);
            continue;
        }
        result[id] = shop;
        published += rows;
    }
    published
}

fn entries(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten().chain(
        value
            .as_object()
            .into_iter()
            .flat_map(|object| object.values()),
    )
}

fn goods(shop: &Value) -> impl Iterator<Item = &Value> {
    entries(&shop["shopGroup"]).flat_map(|group| entries(&group["shopGood"]))
}

fn verify_existing(
    edition: &Edition,
    shop: &Value,
    coin: &str,
    sheet: &Sheet,
    report: &mut Report,
) -> usize {
    if shop["type"] != "SHOP_RARITY_GROUP"
        || shop
            .as_object()
            .is_some_and(|o| o.keys().any(|k| k.starts_with("dtnext")))
    {
        report.skip("保留已有专用结算目录", &edition.shop);
        return 0;
    }
    if shop["price"]["id"] != coin {
        report.skip("抓包钱包与公开货币不符", &edition.shop);
        return 0;
    }

    let items: Vec<_> = goods(shop).collect();
    let mut verified = 0;
    let mut grouped = BTreeMap::<_, Vec<&Offer>>::new();
    for row in sheet.offers() {
        if items.iter().any(|item| {
            item["item"]["id"] == row.it.id
                && item["item"]["count"] == row.count
                && item["price"] == row.price
                && item["availCount"] == row.avail
        }) {
            verified += 1;
        }
        if row.step.is_none() {
            grouped
                .entry((&row.it.id, row.count, row.avail == -1))
                .or_default()
                .push(row);
        }
    }

    // 抓包与社区不一致时保留服务端货单，只报告同一币、同一奖励与库存类型的唯一差异。
    for ((id, count, unlimited), found) in grouped {
        let [row] = found.as_slice() else {
            continue;
        };
        let Some(good) = unique(items.iter().filter(|item| {
            item["goodType"] == "NORMAL"
                && item["item"]["id"] == *id
                && item["item"]["count"] == count
                && item["availCount"]
                    .as_i64()
                    .is_some_and(|n| (n == -1) == unlimited)
        })) else {
            continue;
        };
        if good["price"] != row.price || good["availCount"] != row.avail {
            report.skip(
                "保留已有货价或库存冲突",
                format!(
                    "{}/{} {}×{} vs PRTS {}×{}",
                    edition.id, id, good["price"], good["availCount"], row.price, row.avail
                ),
            );
        }
    }
    verified
}
