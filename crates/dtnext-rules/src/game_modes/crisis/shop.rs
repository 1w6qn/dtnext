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
    for (root, id) in [
        ("HS", &c.cert),
        ("CLASSIC", &c.cert),
        ("crisis", &c.progress),
        ("crisisV2", &c.progress),
    ] {
        let progress = if root.starts_with("crisis") {
            state.get(&[root, "shop", "progressInfo", id])
        } else {
            state.get(&["shop", root, "progressInfo", id])
        };
        if let Some(p) = progress {
            order = order.max(if p["count"].i64_or_zero() > 0 {
                7
            } else {
                p["order"].i64_or_zero().clamp(1, 6)
            })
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
        let value = json!({"order":n.min(6),"count":i64::from(n>6)});
        for path in [
            vec!["shop", "HS", "progressInfo", c.cert.as_str()],
            vec!["shop", "CLASSIC", "progressInfo", c.cert.as_str()],
            vec!["crisis", "shop", "progressInfo", c.progress.as_str()],
            vec!["crisisV2", "shop", "progressInfo", c.progress.as_str()],
        ] {
            if state.get(&path).as_ref() != Some(&value) {
                state.set_value(&path, value.clone())?;
            }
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
            state.set_value(&["crisis", "shop", "coin"], json!(0))?;
            state.set_value(&["crisisV2", "shop", "coin"], json!(after))?;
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
impl Quote {
    fn root(v2: bool) -> &'static str {
        if v2 {
            "crisisV2"
        } else {
            "crisis"
        }
    }
    fn hist(&self, state: &mut PlayerState, v2: bool) -> i64 {
        state
            .get(&[Self::root(v2), "shop", "info"])
            .as_ref()
            .map_or(0, |rows| {
                rows.array_items()
                    .filter(|r| r["id"] == self.good)
                    .map(|r| r["count"].i64_or_zero())
                    .max()
                    .unwrap_or(0)
            })
    }
    fn purchased(&self, state: &mut PlayerState, v2: bool, now: i64) -> i64 {
        let own = self.hist(state, v2);
        if self.shared && now >= SHARED_FROM {
            own.max(self.hist(state, !v2))
        } else {
            own
        }
    }
    fn wire(
        &self,
        state: &mut PlayerState,
        v2: bool,
        now: i64,
    ) -> (Value, Option<(String, Value)>) {
        let own = self.hist(state, v2);
        let audited = self.purchased(state, v2, now);
        let limit = if self.limit < 0 {
            -1
        } else {
            (self.limit - (audited - own)).max(0)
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
        let tiers=self.tiers.as_ref().map(|(c,prices)|{
            let l=prices.iter().enumerate().map(|(i,p)|json!({"item":{"id":if i==0{&c.id}else{&c.token},"type":if i==0{"CHAR"}else{"MATERIAL"},"count":1},
            "displayName":null,"order":i+1,"price":p})).collect::<Vec<_>>();
            row["progressGoodId"]=json!(c.progress);(c.progress.clone(),json!(l))
        });
        (row, tiers)
    }
    fn record(&self, state: &mut PlayerState, v2: bool, total: i64) -> RuleResult {
        let mut rows = state
            .get(&[Self::root(v2), "shop", "info"])
            .unwrap_or_else(|| json!([]));
        let array = rows
            .as_array_mut()
            .or_internal("危机合约商店库存记录无效")?;
        if let Some(row) = array.iter_mut().find(|r| r["id"] == self.good) {
            row["count"] = json!(total)
        } else {
            array.push(json!({"id":self.good,"count":total}))
        }
        state.set_value(&[Self::root(v2), "shop", "info"], rows)?;
        Ok(())
    }
}

#[derive(Default)]
struct Book {
    v1: Vec<Quote>,
    v2: Vec<Quote>,
}
fn book(pkg: &Package) -> std::sync::Arc<Book> {
    pkg.cached_projection(|| {
        let seed: Value = dtnext_json::from_slice(include_bytes!(
            "../../../../../data/shop/crisis-season.json"
        ))
        .expect("embedded crisis store data");
        let fixed: Value =
            dtnext_json::from_slice(include_bytes!("../../../../../data/shop/recurring.json"))
                .expect("embedded recurring store data");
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
                        .and_then(|r| {
                            pkg.enum_name("enum__Torappu_RarityRank", r.i64_or_zero("Rarity"))
                        })
                        .unwrap_or("TIER_1");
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
                    "FURN" => crate::load_furniture_index(pkg).contains(raw),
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
        result
    })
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
    let b = book(pkg);
    let mut permanent = Vec::new();
    let mut season = Vec::new();
    let mut tiers = Map::new();
    for q in active(&b, tables, now, v2) {
        let (row, t) = q.wire(state, v2, now);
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
    let b = book(pkg);
    let q = active(&b, t, now, v2)
        .find(|q| q.good == good && perm.is_none_or(|p| p == i64::from(q.perm)))
        .or_bad_request("当前危机合约商店没有此商品")?;
    RuleError::reject_if(count <= 0 || count > i64::from(i32::MAX), "购买数量无效")?;
    state.try_update(|s|{
        refresh(s,Some(pkg),now,v2)?;
        let mut bundle=q.item.clone();let mut price=q.price;
        let stage=q.tiers.as_ref().map(|(c,prices)|(c,prices,contract_order(s,c)));
        if let Some((c,prices,order))=stage{RuleError::reject_if(count!=1||order>prices.len() as i64,"阶梯商品已兑完或数量错误")?;
            price=prices[(order-1) as usize];if order>1{bundle=RewardBundle::new(&c.token,1,"MATERIAL");}
        }else{
            RuleError::reject_if(q.limit>=0&&q.purchased(s,v2,now).checked_add(count).is_none_or(|n|n>q.limit),"超过兑换上限")?;
            RuleError::reject_if(bundle.item_type=="CHAR_SKIN"&&s.get_i64_or_zero(&["skin","characterSkins",&bundle.id])>0,"时装已经持有")?;
        }
        let root=Quote::root(v2);let total=price.checked_mul(count).or_bad_request("兑换金额溢出")?;
        let balance=s.get_i64_or_zero(&[root,"shop","coin"]);RuleError::reject_if(total>balance,"合约赏金不足")?;
        bundle.count=bundle.count.checked_mul(count).filter(|n|*n<=i64::from(i32::MAX)).or_bad_request("兑换数量溢出")?;
        let o=crate::shop_buy::grant_single_shop_reward(s,Some(pkg),None,now,bundle,false)?;
        s.set_value(&[root,"shop","coin"],json!(balance-total))?;
        if let Some((c,prices,n))=stage {
            s.set_value(&[root,"shop","progressInfo",&c.progress],json!({"order":(n+1).min(prices.len() as i64),"count":i64::from(n==prices.len() as i64)}))?;
            refresh_contracts(s,Some(pkg))?;
        }else{
            let n=q.purchased(s,v2,now).checked_add(count).or_bad_request("累计数量溢出")?;
            q.record(s,v2,n)?;if q.shared&&now>=SHARED_FROM{q.record(s,!v2,n)?;}
        }
        Ok(if o.reward_items.is_empty(){o.items.iter().map(GrantedItem::to_json).collect()}else{o.reward_items})
    })
}
