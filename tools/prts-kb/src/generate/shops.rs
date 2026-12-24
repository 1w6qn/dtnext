use super::{
    corpus::Corpus,
    native::{date, Edition, Item, Native},
    Report,
};
use anyhow::{ensure, Result};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::LazyLock,
};
static MODULE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\{\{\s*#invoke\s*:\s*EventShopList\s*\|\s*list\s*\r?\n").unwrap()
});
static ICON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{([^{}|]+)\|([^{}]+?)}}").unwrap());
static QTY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"×\s*([\d,]+)").unwrap());
static PROGRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"阶段商品\s*(\d+)\s*[：:]").unwrap());
static FILE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\[\[(?:file|文件):[^]]+\]\]").unwrap());
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[(?:[^]|]+\|)?([^]\n]+)\]\]").unwrap());
static HEAD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^={2,4}\s*([^=\n]+?)\s*={2,4}\s*$").unwrap());
pub struct Group {
    pub name: String,
    pub rows: Vec<Offer>,
}
#[derive(Debug)]
pub struct Offer {
    pub it: Item,
    pub count: i64,
    pub avail: i64,
    pub price: i64,
    pub step: Option<i64>,
}
struct Sheet {
    currency: String,
    title: String,
    groups: Vec<Group>,
    bad: Vec<String>,
}
fn parse_offer(s: &[&str], native: &Native) -> Option<Offer> {
    if s.len() < 4 {
        return None;
    }
    let mut w = FILE.replace_all(s[1], "").into_owned();
    let step = PROGRESS.captures(&w).and_then(|m| m[1].parse().ok());
    w = PROGRESS.replace_all(&w, "").into_owned();
    let a = ICON.captures(&w)?;
    let tag = a[1].trim();
    let args: Vec<&str> = a[2]
        .split('|')
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.contains('='))
        .collect();
    let first = args.first().copied()?;
    let name = &w[a.get(0)?.end()..];
    let clean = LINK
        .replace_all(name, "$1")
        .replace("'''", "")
        .replace("<small>", "")
        .replace("</small>", "");
    let clean = QTY.replace_all(&clean, "");
    let clean = clean.trim();
    let it = if tag == "招聘合同" {
        let id = native.find_operator(first)?;
        Item {
            id: id.clone(),
            name: first.to_owned(),
            ty: "CHAR".to_owned(),
        }
    } else if tag == "皮肤头像" {
        let skin = clean
            .split("专属时装")
            .last()?
            .trim()
            .trim_matches(['：', ':', '“', '”', '「', '」', ' ']);
        let s = native.find_skin(first, skin)?;
        Item {
            id: s.id.clone(),
            name: s.name.clone(),
            ty: "CHAR_SKIN".into(),
        }
    } else if matches!(
        tag,
        "材料消耗" | "道具图标" | "关卡报酬" | "家具" | "道具图"
    ) {
        let mut cand = BTreeSet::new();
        for n in [first, clean] {
            cand.extend(native.names.get(n).into_iter().flatten().cloned())
        }
        if cand.len() != 1 {
            return None;
        }
        cand.pop_first()?
    } else {
        return None;
    };
    let mut nums = QTY
        .captures_iter(&w)
        .map(|m| m[1].replace(',', "").parse::<i64>());
    let count = nums.next().transpose().ok()?.unwrap_or(1);
    if nums.next().is_some() {
        return None;
    }
    let stock = match s[2] {
        "∞" => -1,
        v => v.parse().ok()?,
    };
    let price = s[3].parse().ok()?;
    (count > 0 && price >= 0 && (stock > 0 || stock == -1)).then_some(Offer {
        it,
        count,
        avail: stock,
        price,
        step,
    })
}
fn sheets(src: &str, native: &Native) -> Vec<Sheet> {
    let mut out = Vec::new();
    for m in MODULE.find_iter(src) {
        let Some((block, _)) = src[m.end()..].split_once("\n}}") else {
            continue;
        };
        let mut currency = String::new();
        let mut groups = Vec::<Group>::new();
        let mut bad = Vec::new();
        for line in block.lines().map(str::trim) {
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == "|token_alias" {
                    currency = v.trim().trim_start_matches("带框_").into();
                    continue;
                }
            }
            let a: Vec<_> = line.split(";;").map(str::trim).collect();
            match a[0] {
                "X" => groups.push(Group {
                    name: a.get(1).copied().unwrap_or("").to_owned(),
                    rows: Vec::new(),
                }),
                "0" | "1" => {
                    if groups.is_empty() {
                        groups.push(Group {
                            name: String::new(),
                            rows: Vec::new(),
                        })
                    }
                    if let Some(row) = parse_offer(&a, native) {
                        groups.last_mut().unwrap().rows.push(row)
                    } else {
                        bad.push(a.get(1).unwrap_or(&"").to_string())
                    }
                }
                "G" => bad.push(format!("组合商品要求独立规则: {}", a.get(1).unwrap_or(&""))),
                _ => {
                    if line.contains(";;") {
                        bad.push(format!("未知格式 {line}"))
                    }
                }
            }
        }
        if currency.is_empty() || groups.is_empty() {
            continue;
        }
        let title = HEAD
            .captures_iter(&src[..m.start()])
            .last()
            .and_then(|c| c.get(1))
            .map(|x| x.as_str().to_owned())
            .unwrap_or_default();
        out.push(Sheet {
            currency,
            title,
            groups,
            bad,
        })
    }
    out
}
pub fn crisis(ns: &Native, wiki: &mut Corpus, old: &Value, report: &mut Report) -> Result<Value> {
    ensure!(!ns.cc.is_empty(), "缺少原生危机合约赛季");
    wiki.fetch(ns.cc.values().cloned())?;
    let mut value = old.clone();
    let mut count = 0;
    for ((generation, id), title) in &ns.cc {
        let Some(source) = wiki.get(title) else {
            report.skip("合约标题", title);
            continue;
        };
        let currency = if generation == "v1" {
            "CRISIS_SHOP_COIN"
        } else {
            "CRISIS_SHOP_COIN_V2"
        };
        let Some(correct_name) = ns.items.get(currency).map(|x| x.name.as_str()) else {
            report.skip("原包缺合约货币", currency);
            continue;
        };
        let mut options: Vec<_> = sheets(source, ns)
            .into_iter()
            .filter(|s| s.currency == correct_name)
            .collect();
        if options.len() != 1 {
            report.skip("合约同名货币货架不唯一", title);
            continue;
        }
        let sh = options.remove(0);
        if !sh.bad.is_empty() {
            report.skip("合约未识别条目", format!("{title}: {}", sh.bad.join(" / ")));
            continue;
        }
        let rows: Vec<_> = sh
            .groups
            .iter()
            .flat_map(|g| g.rows.iter())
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
pub fn source<'a>(wiki: &'a Corpus, ed: &Edition) -> Option<&'a str> {
    let day = date(ed.start)?.to_string();
    wiki.select(&ed.titles(), |s| {
        s.lines()
            .filter_map(|l| l.trim().split_once('='))
            .any(|(k, v)| k.trim() == "|活动开始时间" && v.trim().starts_with(&day))
    })
}
fn entries(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(m) => m.values().collect(),
        _ => vec![],
    }
}
fn group_label(s: &str) -> Option<&'static str> {
    match s.trim() {
        "金色阶段" => Some("gold"),
        "紫色阶段" => Some("purple"),
        "灰色阶段" => Some("grey"),
        _ => None,
    }
}
fn bundle(r: &Offer) -> Value {
    json!({"id":r.it.id,"count":r.count,"type":r.it.ty})
}
fn authored(ed: &Edition, coin: &str, sh: &Sheet) -> Option<Value> {
    // 不按维基显示序号冒充服务器 goodId。稳定名称独立于商品插入顺序，客户端照原样回传。
    if sh.title.trim().is_empty() || sh.title == "活动商店" || sh.title.contains("[[") {
        return None;
    }
    let mut groups = Map::new();
    let mut sort = 0;
    for (i, g) in sh.groups.iter().enumerate() {
        let label = group_label(&g.name)?;
        let gid = format!("local_{}_{}", ed.id, label);
        if groups.contains_key(&gid) || g.rows.is_empty() {
            return None;
        }
        let mut goods = Map::new();
        let mut progress = Map::new();
        let mut it = g.rows.iter().peekable();
        while let Some(r) = it.next() {
            sort += 1;
            let kind = if r.step.is_some() {
                "steps"
            } else if r.avail < 0 {
                "repeat"
            } else {
                "stock"
            };
            let identifier = format!("{}_{}_{}_{}", gid, r.it.id, r.count, kind);
            if goods.contains_key(&identifier) {
                return None;
            }
            let object = if let Some(n) = r.step {
                if n != 1 || r.avail != 1 {
                    return None;
                }
                let mut steps = vec![
                    json!({"order":1,"price":r.price,"displayName":r.it.name,"item":bundle(r)}),
                ];
                while let Some(x) = it.peek() {
                    if x.step.is_none() || x.step == Some(1) {
                        break;
                    }
                    let x = it.next().unwrap();
                    if x.step != Some(steps.len() as i64 + 1) || x.avail != 1 {
                        return None;
                    }
                    steps.push(json!({"order":steps.len()+1,"price":x.price,"displayName":x.it.name,"item":bundle(x)}));
                }
                let pid = format!("{identifier}_steps");
                progress.insert(pid.clone(), Value::Array(steps));
                json!({"goodId":identifier,"sortId":sort,"goodType":"PROGRESS","item":null,"progressGoodId":pid,"price":0,"availCount":0})
            } else {
                json!({"goodId":identifier,"sortId":sort,"goodType":"NORMAL","item":bundle(r),"progressGoodId":null,"price":r.price,"availCount":r.avail})
            };
            goods.insert(identifier, object);
        }
        groups.insert(gid.clone(),json!({"shopGroupId":gid,"sortId":i+1,"preGroup":null,"lockDesc":null,"shopGood":goods,"progressGoods":progress}));
    }
    if groups.is_empty() {
        return None;
    }
    Some(
        json!({"shopId":ed.shop,"shopName":sh.title,"type":"SHOP_RARITY_GROUP","price":{"id":coin,"count":1,"type":"ACTIVITY_ITEM"},"shopGroup":groups}),
    )
}
pub fn event(ns: &Native, wiki: &Corpus, old: &Value, report: &mut Report) -> Result<Value> {
    let mut result = old.clone();
    let mut published = 0;
    let mut matched = 0;
    let mut old_verified = 0;
    let mut cand = BTreeMap::<String, Vec<(&Edition, Value, usize)>>::new();
    for ed in ns.editions.values().filter(|e| !e.shop.is_empty()) {
        let Some(src) = source(wiki, ed) else {
            report.skip("活动页与原包开服日不符", &ed.id);
            continue;
        };
        let sets: Vec<_> = sheets(src, ns)
            .into_iter()
            .filter_map(|s| {
                let id: Vec<_> = ed
                    .wallets
                    .iter()
                    .filter(|(_, n)| **n == s.currency)
                    .collect();
                (id.len() == 1).then(|| (id[0].0.clone(), s))
            })
            .collect();
        let [(coin, sh)] = &sets[..] else {
            report.skip("没有唯一同币种货架", &ed.id);
            continue;
        };
        let observations: Vec<_> = sh.groups.iter().flat_map(|g| &g.rows).collect();
        matched += observations.len();
        report.fact(
            "activities",
            &ed.id,
            json!([
                coin,
                sh.title,
                sh.groups
                    .iter()
                    .map(|g| json!([
                        g.name,
                        g.rows
                            .iter()
                            .map(|r| json!([r.it.id, r.it.ty, r.count, r.avail, r.price, r.step]))
                            .collect::<Vec<_>>()
                    ]))
                    .collect::<Vec<_>>(),
                sh.bad
            ]),
        );
        if !sh.bad.is_empty() {
            report.skip(
                "无法完整还原的货架",
                format!("{}: {}", ed.id, sh.bad.join(" / ")),
            );
            continue;
        }
        if let Some(auth) = result.get(&ed.shop) {
            if auth.is_null() {
                continue;
            }
            let is_local = !entries(&auth["shopGroup"]).is_empty()
                && entries(&auth["shopGroup"]).iter().all(|grp| {
                    grp["shopGroupId"]
                        .as_str()
                        .is_some_and(|k| k.starts_with(&format!("local_{}_", ed.id)))
                });
            if is_local {
                if let Some(v) = authored(ed, coin, sh) {
                    let prior: BTreeSet<_> = entries(&auth["shopGroup"])
                        .iter()
                        .flat_map(|g| entries(&g["shopGood"]))
                        .filter_map(|g| g["goodId"].as_str())
                        .collect();
                    let next: BTreeSet<_> = entries(&v["shopGroup"])
                        .iter()
                        .flat_map(|g| entries(&g["shopGood"]))
                        .filter_map(|g| g["goodId"].as_str())
                        .collect();
                    let known_prices = entries(&auth["shopGroup"]).into_iter().all(|g| {
                        let Some(key) = g["shopGroupId"].as_str() else {
                            return false;
                        };
                        let next = &v["shopGroup"][key];
                        entries(&g["shopGood"]).into_iter().all(|r| {
                            let Some(rid) = r["goodId"].as_str() else {
                                return false;
                            };
                            let n = &next["shopGood"][rid];
                            ["goodType", "price", "item", "availCount", "progressGoodId"]
                                .iter()
                                .all(|k| r[*k] == n[*k])
                                && r["progressGoodId"].as_str().is_none_or(|pid| {
                                    g["progressGoods"][pid] == next["progressGoods"][pid]
                                })
                        })
                    });
                    if prior.is_subset(&next) && known_prices {
                        cand.entry(ed.shop.clone())
                            .or_default()
                            .push((ed, v, observations.len()));
                    } else {
                        report.skip("保留已发本地商品的ID、价格和库存", &ed.shop);
                    }
                }
                continue;
            }
            if auth["type"] != "SHOP_RARITY_GROUP"
                || auth
                    .as_object()
                    .is_some_and(|o| o.keys().any(|k| k.starts_with("dtnext")))
            {
                report.skip("保留已有专用结算目录", &ed.shop);
                continue;
            }
            if auth["price"]["id"] != *coin {
                report.skip("抓包钱包与公开货币不符", &ed.shop);
                continue;
            }

            let items: Vec<_> = entries(&auth["shopGroup"])
                .into_iter()
                .flat_map(|g| entries(&g["shopGood"]))
                .collect();
            for r in &observations {
                if items.iter().any(|v| {
                    v["item"]["id"] == r.it.id
                        && v["item"]["count"] == r.count
                        && v["price"] == r.price
                        && v["availCount"] == r.avail
                }) {
                    old_verified += 1;
                }
            }
            // 抓包与社区不一致时保留服务端货单；只报告同一币、同一奖励与库存类型的唯一差异。
            let mut groupings = BTreeMap::<_, Vec<&Offer>>::new();
            for r in &observations {
                if r.step.is_none() {
                    groupings
                        .entry((&r.it.id, r.count, r.avail == -1))
                        .or_default()
                        .push(*r);
                }
            }
            for ((id, q, inf), found) in groupings {
                let old = items
                    .iter()
                    .filter(|v| {
                        v["goodType"] == "NORMAL"
                            && v["item"]["id"] == *id
                            && v["item"]["count"] == q
                            && v["availCount"].as_i64().is_some_and(|n| (n == -1) == inf)
                    })
                    .collect::<Vec<_>>();
                if let ([r], [g]) = (found.as_slice(), old.as_slice()) {
                    if g["price"] != r.price || g["availCount"] != r.avail {
                        report.skip(
                            "保留已有货价或库存冲突",
                            format!(
                                "{}/{} {}×{} vs PRTS {}×{}",
                                ed.id, id, g["price"], g["availCount"], r.price, r.avail
                            ),
                        );
                    }
                }
            }
            continue;
        }
        if let Some(v) = authored(ed, coin, sh) {
            cand.entry(ed.shop.clone())
                .or_default()
                .push((ed, v, observations.len()));
        } else {
            report.skip("有特殊分组或门槛，不新增", &ed.id);
        }
    }
    for (id, v) in cand {
        let [(ed, value, num)] = &v[..] else {
            report.skip("多期复用同一货架需独立映射", id);
            continue;
        };
        if ns.editions.values().filter(|e| e.shop == ed.shop).count() != 1 {
            report.skip("原包跨期复用同一货架", id);
            continue;
        }
        result[&id] = value.clone();
        published += *num;
    }
    report.count("活动商店", "唯一关联原包实体的行", matched);
    report.count("活动商店", "原有货架同时验证数量限购价格", old_verified);
    report.count("活动商店", "补齐缺失货架行数", published);
    Ok(result)
}
