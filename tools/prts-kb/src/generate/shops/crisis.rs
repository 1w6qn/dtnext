use super::{parse::sheets, unique, Corpus, Native, Report};
use anyhow::{ensure, Result};
use serde_json::{json, Value};

pub fn generate(
    native: &Native,
    wiki: &mut Corpus,
    old: &Value,
    report: &mut Report,
) -> Result<Value> {
    ensure!(!native.cc.is_empty(), "缺少原生危机合约赛季");
    wiki.fetch(native.cc.values().cloned())?;
    let mut value = old.clone();
    let mut count = 0;
    for ((generation, id), title) in &native.cc {
        let Some(source) = wiki.get(title) else {
            report.skip("合约标题", title);
            continue;
        };
        let currency = if generation == "v1" {
            "CRISIS_SHOP_COIN"
        } else {
            "CRISIS_SHOP_COIN_V2"
        };
        let Some(correct_name) = native.items.get(currency).map(|x| x.name.as_str()) else {
            report.skip("原包缺合约货币", currency);
            continue;
        };
        let Some(sheet) = unique(
            sheets(source, native)
                .into_iter()
                .filter(|sheet| sheet.currency == correct_name),
        ) else {
            report.skip("合约同名货币货架不唯一", title);
            continue;
        };
        if !sheet.bad.is_empty() {
            report.skip(
                "合约未识别条目",
                format!("{title}: {}", sheet.bad.join(" / ")),
            );
            continue;
        }
        let rows: Vec<_> = sheet
            .offers()
            .map(|r| json!([r.it.id, r.count, r.avail, r.price]))
            .collect();
        if rows.is_empty() {
            report.skip("合约货架为空", title);
            continue;
        }
        report.fact("crisis", id, json!(rows));
        // 档期已结束的入库表若缩小，不用残页覆盖。
        if old
            .pointer(&format!("/{generation}/{id}"))
            .and_then(Value::as_array)
            .is_some_and(|x| !rows.starts_with(x))
        {
            report.skip("合约历史价格、库存或顺序冲突", title);
            continue;
        }
        count += rows.len();
        value[generation][id] = Value::Array(rows);
    }
    report.count("危机合约", "同版赛季货架商品", count);
    Ok(value)
}
