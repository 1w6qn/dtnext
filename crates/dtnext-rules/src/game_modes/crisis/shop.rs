//! Both generations use the same shop protocol, with separate currencies and period ledgers.
use super::CrisisTables;
use dtnext_rules_core::character::{char_row, CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::item::item_type_name;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{ITEMS_CONTAINER, ITEM_TABLE};
use std::collections::BTreeMap;

const OLD_CLOSE: i64 = 1720490400;
const CURRENCY_TRANSFER: i64 = 1720512000;
const SHARED_FROM: i64 = 1700832600;

#[derive(Clone, Debug)]
pub(crate) struct Contract {
    cert: String,
    id: String,
    token: String,
    progress: String,
}

impl Contract {
    fn paths(&self) -> [[&str; 4]; 4] {
        [
            ["shop", "HS", "progressInfo", &self.cert],
            ["shop", "CLASSIC", "progressInfo", &self.cert],
            ["crisis", "shop", "progressInfo", &self.progress],
            ["crisisV2", "shop", "progressInfo", &self.progress],
        ]
    }
}

fn contracts(pkg: &Package) -> impl Iterator<Item = Contract> + '_ {
    let rows = [
        ("OLD1", "char_252_bibeak"),
        ("OLD2", "char_336_folivo"),
        ("OLD3", "char_402_tuye"),
        ("OLD4", "char_4043_erato"),
    ];
    rows.into_iter().filter_map(|(cert, id)| {
        let token = pkg
            .record(CHARACTER_TABLE, CHARS_CONTAINER, id)?
            .nonempty_str("PotentialItemId")?
            .to_owned();
        Some(Contract {
            cert: cert.into(),
            id: id.into(),
            token,
            progress: format!("char_{}_progress", id.rsplit('_').next()?),
        })
    })
}
pub(crate) fn shared_key(pkg: &Package, key: &str, tiers: &[Value]) -> Option<Contract> {
    contracts(pkg).find(|c| {
        c.cert == key
            && tiers.len() == 6
            && tiers[0]["item"]["id"] == c.id
            && tiers[1..].iter().all(|r| r["item"]["id"] == c.token)
    })
}
pub(crate) fn contract_order(state: &mut PlayerState, c: &Contract) -> i64 {
    let potential = state
        .get_i64(&["dexNav", "character", &c.id, "charInstId"])
        .and_then(|i| char_row(state, i))
        .filter(|row| row.get_str("charId").as_deref() == Some(c.id.as_str()))
        .map(|row| row.get_i64("potentialRank").unwrap_or(0));
    let mut order = potential.map_or(1, |rank| 2 + (rank + state.inventory_count(&c.token)).clamp(0, 5));
    for path in c.paths() {
        if let Some(progress) = state.object_row(&path) {
            order = order.max(if progress.get_i64_or_zero("count") > 0 {
                7
            } else {
                progress.get_i64_or_zero("order").clamp(1, 6)
            });
        }
    }
    if c.cert == "OLD4" {
        order = order.max(crate::template_shop::act38side::erato_order(state));
    }
    order
}
pub fn refresh_contracts(state: &mut PlayerState, pkg: Option<&Package>) -> RuleResult {
    let Some(pkg) = pkg else { return Ok(()) };
    for c in contracts(pkg) {
        let n = contract_order(state, &c);
        if n <= 1 {
            continue;
        }
        let order = n.min(6);
        let count = i64::from(n > 6);
        let mut value = None;
        for path in c.paths() {
            if state.object_row(&path).is_some_and(|row| {
                row.field_count() == Some(2)
                    && row.get_i64("order") == Some(order)
                    && row.get_i64("count") == Some(count)
            }) {
                continue;
            }
            let progress = value.get_or_insert_with(|| json!({"order": order, "count": count}));
            state.set_value(&path, &*progress)?;
        }
    }
    crate::template_shop::refresh_firework_exchange(state)?;
    Ok(())
}

pub fn refresh(state: &mut PlayerState, pkg: Option<&Package>, now: i64, v2: bool) -> RuleResult {
    if v2
        && now >= CURRENCY_TRANSFER
        && crate::ext::ext_get(state, &["crisis", "currencyTransfer"]).is_none()
    {
        let old = state.get_i64_or_zero(&["crisis", "shop", "coin"]);
        if old > 0 {
            let bal = state.get_i64_or_zero(&["crisisV2", "shop", "coin"]);
            let after = bal
                .checked_add(old)
                .filter(|n| *n <= i64::from(i32::MAX))
                .or_internal("危机合约赏金转换溢出")?;
            state.set_i64(&["crisis", "shop", "coin"], 0)?;
            state.set_i64(&["crisisV2", "shop", "coin"], after)?;
        }
        crate::ext::ext_set(state, &["crisis", "currencyTransfer"], json!(true))?;
    }
    refresh_contracts(state, pkg)
}

#[derive(Clone)]
struct Quote {
    good: String,
    item: RewardBundle,
    price: i64,
    limit: i64,
    supply: i64,
    end: i64,
    season: String,
    perm: bool,
    slot: i64,
    rarity: String,
    shared: bool,
    tiers: Option<(Contract, Vec<i64>)>,
}

struct Ledger {
    root: &'static str,
    rows: Value,
    counts: BTreeMap<String, i64>,
}

impl Ledger {
    fn load(state: &mut PlayerState, v2: bool) -> Self {
        let root = if v2 { "crisisV2" } else { "crisis" };
        let rows = state.get(&[root, "shop", "info"]).unwrap_or_else(|| json!([]));
        let mut counts = BTreeMap::<String, i64>::new();
        for row in rows.array_items() {
            let Some(id) = row.field_str("id") else { continue };
            let count = row["count"].i64_or_zero();
            counts.entry(id.to_owned()).and_modify(|n| *n = (*n).max(count)).or_insert(count);
        }
        Self { root, rows, counts }
    }

    fn count(&self, id: &str) -> i64 {
        self.counts.get(id).copied().unwrap_or_default()
    }

    fn record(mut self, state: &mut PlayerState, id: &str, total: i64) -> RuleResult {
        let rows = self.rows.as_array_mut().or_internal("危机合约商店库存记录无效")?;
        if let Some(row) = rows.iter_mut().find(|row| row["id"] == id) {
            row["count"] = json!(total);
        } else {
            rows.push(json!({"id": id, "count": total}));
        }
        state.set_value(&[self.root, "shop", "info"], self.rows)?;
        Ok(())
    }
}

impl Quote {
    fn purchases(&self, current: &Ledger, shared: Option<&Ledger>) -> i64 {
        let own = current.count(&self.good);
        shared.map_or(own, |other| own.max(other.count(&self.good)))
    }

    fn wire(&self, elsewhere: i64) -> (Value, Option<(String, Value)>) {
        let limit = if self.limit < 0 {
            -1
        } else {
            (self.limit - elsewhere).max(0)
        };
        let mut row = json!({"goodId":self.good,"displayName":null,"item":&self.item,"progressGoodId":null,"price":self.price,"availCount":limit,"itemSupplyTime":self.supply});
        if self.perm {
            row["isSingle"] = json!(i64::from(self.limit == 1 && self.tiers.is_none()));
            row["slotId1"] = json!(self.slot);
            row["slotId2"] = json!(0);
            row["seasonId"] = json!(self.season);
            row["title"] = json!(if self.season.is_empty() { 2 } else { 0 });
        } else {
            row["slotId"] = json!(self.slot);
            row["rarity"] = json!(self.rarity);
        }
        let tiers = self.tiers.as_ref().map(|(contract, prices)| {
            let items = prices.iter().enumerate().map(|(index, price)| {
                let (id, ty) = if index == 0 { (&contract.id, "CHAR") } else { (&contract.token, "MATERIAL") };
                json!({
                    "item": {"id": id, "type": ty, "count": 1},
                    "displayName": null, "order": index + 1, "price": price,
                })
            }).collect();
            row["progressGoodId"] = json!(contract.progress);
            (contract.progress.clone(), Value::Array(items))
        });
        (row, tiers)
    }
}

#[derive(Default)]
struct Book {
    v1: Vec<Quote>,
    v2: Vec<Quote>,
}
fn book(pkg: &Package) -> RuleResult<std::sync::Arc<Book>> {
    pkg.cached_projection(|| {
        let seed: Value = dtnext_json::from_slice(include_bytes!(
            "../../../../../data/shop/crisis-season.json"
        ))
        .expect("embedded crisis store data");
        let fixed: Value =
            dtnext_json::from_slice(include_bytes!("../../../../../data/shop/recurring.json"))
                .expect("embedded recurring store data");
        let furniture = crate::load_furniture_index(pkg)?;
        let mut result = Book::default();
        for (v2, rows) in [(false, &mut result.v1), (true, &mut result.v2)] {
            let v = if v2 { "v2" } else { "v1" };
            let mut windows = BTreeMap::new();
            for (season, items) in seed[v].object_entries() {
                let (table, dict) = if v2 {
                    ("crisis_v2_table", "SeasonInfoDataMap")
                } else {
                    ("crisis_table", "SeasonInfo")
                };
                let Some(window) = pkg.record(table, dict, season) else {
                    continue;
                };
                let Some((mut start, end)) = window
                    .i64("StartTs")
                    .zip(window.i64("EndTs"))
                    .filter(|(a, b)| *a > 0 && a < b)
                else {
                    continue;
                };
                if !v2
                    && matches!(
                        season.as_str(),
                        "rune_season_0_1" | "rune_season_1_1" | "rune_season_4_1"
                    )
                {
                    start += 4 * 3600;
                }
                windows.insert(season.to_owned(), (start, end));
                let mut ids = BTreeMap::new();
                for (i, terms) in items.array_items().enumerate() {
                    let (Some(item), Some(qty), Some(limit), Some(price)) = (
                        terms[0].as_str(),
                        terms[1].as_i64(),
                        terms[2].as_i64(),
                        terms[3].as_i64(),
                    ) else {
                        continue;
                    };
                    let Some(ty) = item_type_name(pkg, item) else {
                        continue;
                    };
                    let idx = ids.entry(item.to_owned()).or_insert(0);
                    *idx += 1;
                    let rarity = pkg
                        .record(ITEM_TABLE, ITEMS_CONTAINER, item)
                        .and_then(|r| r.enum_name("Rarity", "enum__Torappu_RarityRank"))
                        .or_internal("危机合约商店物品稀有度无效")?;
                    rows.push(Quote {
                        good: format!("cc_{season}_{item}_{idx}"),
                        item: RewardBundle::new(item, qty, ty.as_str()),
                        price,
                        limit,
                        supply: start,
                        end,
                        season: season.clone(),
                        perm: false,
                        slot: (i + 1) as i64,
                        rarity: rarity.into(),
                        shared: false,
                        tiers: None,
                    });
                }
            }
            for (raw, term) in fixed["crisisPermanent"][v].object_entries() {
                let Some(start) = term[0].as_i64() else {
                    continue;
                };
                let Some(price) = term[1].as_i64() else {
                    continue;
                };
                let Some(limit) = term[2].as_i64() else {
                    continue;
                };
                let Some(ty) = term[3].as_str() else { continue };
                let season = term[4].as_str().unwrap_or("");
                let start = if start < 0 {
                    let Some((a, b)) = windows.get(season) else {
                        continue;
                    };
                    if start == -2 {
                        b + 1
                    } else {
                        *a
                    }
                } else {
                    start
                };
                let mut tiers = None;
                let valid = match ty {
                    "CHAR" => {
                        let Some(c) = contracts(pkg).find(|c| c.id == *raw) else {
                            continue;
                        };
                        let prices = if v2 {
                            vec![980, 60, 80, 100, 120, 130]
                        } else {
                            vec![300, 100, 120, 140, 160, 200]
                        };
                        tiers = Some((c, prices));
                        true
                    }
                    "FURN" => furniture.contains(raw),
                    "CHAR_SKIN" => pkg.record("skin_table", "CharSkins", raw).is_some(),
                    _ => item_type_name(pkg, raw).as_deref() == Some(ty),
                };
                if valid {
                    let key = if let Some((c, _)) = &tiers {
                        c.progress.clone()
                    } else {
                        format!("cc_permanent_{raw}")
                    };
                    rows.push(Quote {
                        good: key,
                        item: RewardBundle::new(raw, 1, ty),
                        price,
                        limit,
                        supply: start,
                        end: -1,
                        season: season.into(),
                        perm: true,
                        slot: rows.len() as i64 + 1,
                        rarity: String::new(),
                        shared: term[5].as_bool().unwrap_or(false),
                        tiers,
                    });
                }
            }
        }
        Ok(std::sync::Arc::new(result))
    }).as_ref().clone()
}
fn active<'a>(
    b: &'a Book,
    t: &CrisisTables,
    now: i64,
    v2: bool,
) -> impl Iterator<Item = &'a Quote> {
    let id = t.v2_season_id();
    let shifted = t.v2_schedule.shop_start() > 0;
    let open = t.v2_schedule.shop_open(now);
    (if v2 { &b.v2 } else { &b.v1 }).iter().filter(move |q| {
        if !v2 && now >= OLD_CLOSE {
            return false;
        }
        if !q.perm && v2 && shifted && q.season == id {
            return open;
        }
        q.supply <= now && (q.end <= 0 || now <= q.end)
    })
}

pub fn list(
    state: &mut PlayerState,
    pkg: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    v2: bool,
) -> RuleResult<Value> {
    if v2 {
        super::v2_check_entry(state)?
    } else {
        super::v1::check_entry(state)?;
    }
    let pkg = pkg.or_internal("危机合约商店需要当前内容包")?;
    let b = book(pkg)?;
    let mut permanent = Vec::new();
    let mut season = Vec::new();
    let mut tiers = Map::new();
    let mut current = None;
    let mut shared = None;
    for q in active(&b, tables, now, v2) {
        let elsewhere = if q.limit >= 0 && q.shared && now >= SHARED_FROM {
            let own = current.get_or_insert_with(|| Ledger::load(state, v2));
            let other = shared.get_or_insert_with(|| Ledger::load(state, !v2));
            q.purchases(own, Some(other)) - own.count(&q.good)
        } else {
            0
        };
        let (row, t) = q.wire(elsewhere);
        if let Some((key, items)) = t {
            tiers.insert(key, items);
        }
        if q.perm {
            permanent.push(row)
        } else {
            season.push(row)
        }
    }
    Ok(json!({"permanent":permanent,"season":season,"progressGoodList":tiers}))
}

pub fn buy(
    state: &mut PlayerState,
    pkg: Option<&Package>,
    t: &CrisisTables,
    now: i64,
    v2: bool,
    good: &str,
    count: i64,
    perm: Option<i64>,
) -> RuleResult<Vec<Value>> {
    if v2 {
        super::v2_check_entry(state)?
    } else {
        super::v1::check_entry(state)?
    }
    let pkg = pkg.or_internal("危机合约商店需要当前内容包")?;
    let b = book(pkg)?;
    let q = active(&b, t, now, v2)
        .find(|q| q.good == good && perm.is_none_or(|p| p == i64::from(q.perm)))
        .or_bad_request("当前危机合约商店没有此商品")?;
    RuleError::reject_if(count <= 0 || count > i64::from(i32::MAX), "购买数量无效")?;
    state.try_update(|draft| {
        refresh(draft, Some(pkg), now, v2)?;
        let mut bundle = q.item.clone();
        let mut price = q.price;
        let stage = q.tiers.as_ref().map(|(c, prices)| (c, prices, contract_order(draft, c)));
        let stock = if let Some((contract, prices, order)) = stage {
            RuleError::reject_if(count != 1 || order > prices.len() as i64, "阶梯商品已兑完或数量错误")?;
            price = prices[(order - 1) as usize];
            if order > 1 {
                bundle = RewardBundle::new(&contract.token, 1, "MATERIAL");
            }
            None
        } else {
            let current = Ledger::load(draft, v2);
            let shared = (q.shared && now >= SHARED_FROM).then(|| Ledger::load(draft, !v2));
            let purchased = q.purchases(&current, shared.as_ref()).checked_add(count);
            RuleError::reject_if(q.limit >= 0 && purchased.is_none_or(|n| n > q.limit), "超过兑换上限")?;
            RuleError::reject_if(
                bundle.item_type == "CHAR_SKIN" && draft.get_i64_or_zero(&["skin", "characterSkins", &bundle.id]) > 0,
                "时装已经持有",
            )?;
            Some((current, shared, purchased))
        };
        let root = if v2 { "crisisV2" } else { "crisis" };
        let total = price.checked_mul(count).or_bad_request("兑换金额溢出")?;
        let balance = draft.get_i64_or_zero(&[root, "shop", "coin"]);
        RuleError::reject_if(total > balance, "合约赏金不足")?;
        bundle.count = bundle.count.checked_mul(count).filter(|n| *n <= i64::from(i32::MAX))
            .or_bad_request("兑换数量溢出")?;
        let grant = crate::shop_buy::grant_single_shop_reward(draft, Some(pkg), None, now, bundle, false)?;
        draft.set_i64(&[root, "shop", "coin"], balance - total)?;
        if let Some((contract, prices, order)) = stage {
            let last = prices.len() as i64;
            draft.set_value(
                &[root, "shop", "progressInfo", &contract.progress],
                json!({"order": (order + 1).min(last), "count": i64::from(order == last)}),
            )?;
            refresh_contracts(draft, Some(pkg))?;
        }
        if let Some((current, shared, purchased)) = stock {
            let purchased = purchased.or_bad_request("累计数量溢出")?;
            current.record(draft, &q.good, purchased)?;
            if let Some(other) = shared {
                other.record(draft, &q.good, purchased)?;
            }
        }
        Ok(if grant.reward_items.is_empty() {
            grant.items.iter().map(GrantedItem::to_json).collect()
        } else {
            grant.reward_items
        })
    })
}
