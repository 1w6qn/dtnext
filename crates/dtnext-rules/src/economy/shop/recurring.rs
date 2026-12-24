//! Native shop schedules resolve period-independent quotes. The player's ordinary purchase ledger
//! remains authoritative; recurring stock never mutates another period or another shop's balance.
use super::*;
use dtnext_rules_core::calendar::{civil_from_days, days_from_civil};
use dtnext_rules_core::character::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_rules_core::item::item_type_name;
use dtnext_rules_core::tables::{ACTIVITY_TABLE, BUILDING_ROOT_CLASS, BUILDING_TABLE};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

const OFFSET: i64 = 4 * 3600;
const DAY: i64 = 86400;
pub(super) fn month(now: i64) -> (i64, i64, i64, i64) {
    let (y, m, _) = civil_from_days(now.saturating_add(OFFSET).div_euclid(DAY));
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    (
        y,
        m,
        days_from_civil(y, m, 1) * DAY - OFFSET,
        days_from_civil(ny, nm, 1) * DAY - OFFSET - 1,
    )
}
fn date(s: &str) -> Option<i64> {
    let mut p = s.split('-');
    let d = days_from_civil(
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
        p.next()?.parse().ok()?,
    );
    Some(d.checked_mul(DAY)?.checked_sub(OFFSET)?)
}
fn grantable(pkg: &Package, id: &str, ty: &str) -> bool {
    match ty {
        "CHAR" => pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id).is_some(),
        "CHAR_SKIN" => skin_exists(Some(pkg), id),
        _ => item_type_name(pkg, id).as_deref() == Some(ty),
    }
}
fn reward(pkg: &Package, id: &str, qty: i64) -> Option<Value> {
    (qty > 0).then_some(())?;
    let ty = item_type_name(pkg, id)?;
    Some(json!({"id":id,"count":qty,"type":ty}))
}
fn item_name<'a>(pkg: &'a Package, id: &str) -> Option<&'a str> {
    pkg.record(
        dtnext_rules_core::tables::ITEM_TABLE,
        dtnext_rules_core::tables::ITEMS_CONTAINER,
        id,
    )?
    .nonempty_str("Name")
}
fn char_name<'a>(pkg: &'a Package, id: &str) -> Option<&'a str> {
    pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, id)?
        .nonempty_str("Name")
}
pub(super) fn bind(t: &mut ShopTables, pkg: &Package) -> RuleResult {
    for catalog in [
        &mut t.low,
        &mut t.high,
        &mut t.classic,
        &mut t.extra,
        &mut t.rep,
        &mut t.epgs,
    ] {
        if let Some(goods) = catalog["goodList"].as_array_mut() {
            goods.retain(|r| {
                r.field_str("progressGoodId").is_some_and(|s| !s.is_empty())
                    || r["item"]
                        .field_str("id")
                        .zip(r["item"].field_str("type"))
                        .is_some_and(|(id, ty)| grantable(pkg, id, ty))
            });
        }
    }
    let mut levels = Vec::new();
    for (id, term) in t.exchange_facts["levelPacks"].object_entries() {
        let Some(raw) = pkg.record(SHOP_TABLE, SHOP_GP_CONTAINER, id) else {
            continue;
        };
        let Some((price, rewards)) = term[0].as_i64().zip(term[1].as_object()) else {
            continue;
        };
        let Some(gid) = raw.nonempty_str("GiftPackageId") else {
            continue;
        };
        let Some(lv) = gid.rsplit('_').next().and_then(|v| v.parse::<i64>().ok()) else {
            continue;
        };
        if raw.str("GoodId") != Some(id.as_str()) || !(id.strip_prefix("GP_") == Some(gid)) {
            continue;
        };
        let Some(mut items) = rewards
            .iter()
            .map(|(k, v)| reward(pkg, k, v.as_i64()?))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        if price > 0 {
            let Some(shard) = reward(pkg, "4003", price * 180) else {
                continue;
            };
            items.insert(0, shard);
        }
        levels.push(json!({"goodId":id,"giftPackageId":gid,"playerLevel":lv,"displayName":raw.str("DisplayName"),"priority":lv,
         "currencyUnit":"DIAMOND","currencyAvailableList":["DIAMOND"],"price":price,"originPrice":price,"availCount":1,
         "discount":0,"items":items,"specialItemInfos":{},"tab":["Tab_permPackage_24"]}));
    }
    levels.sort_by_key(|r| (r["playerLevel"].as_i64(), r["price"].as_i64()));
    t.gp["levelGP"] = Value::Array(levels);
    for key in [
        "oneTimeGP",
        "monthlySub",
        "chooseGroup",
        "condtionTriggerGroup",
    ] {
        if let Some(rows) = t.gp[key].as_array_mut() {
            rows.retain(|r| {
                r.field_str("goodId").is_some_and(|id| {
                    if key == "monthlySub" {
                        monthly_sub_good_id(Some(pkg)).as_deref() == Some(id)
                    } else {
                        pkg.record(SHOP_TABLE, SHOP_GP_CONTAINER, id)
                            .is_some_and(|def| {
                                def.nonempty_str("DisplayName") == r.field_str("displayName")
                                    && r["items"].array_items().all(|item| {
                                        item.field_str("id")
                                            .zip(item.field_str("type"))
                                            .is_some_and(|(id, ty)| grantable(pkg, id, ty))
                                    })
                            })
                    }
                })
            })
        }
    }
    let fi = crate::load_furniture_index(pkg);
    if let Some(rows) = t.furni["goods"].as_array_mut() {
        rows.retain(|r| r.field_str("furniId").is_some_and(|id| fi.contains(id)))
    }
    let known: BTreeSet<_> = t.furni["goods"]
        .array_items()
        .filter_map(|r| r.field_str("goodId").map(str::to_owned))
        .collect();
    if let Some(rows) = t.furni["groups"].as_array_mut() {
        rows.retain(|r| {
            r["goodList"]
                .array_items()
                .all(|g| g.field_str("goodId").is_some_and(|id| known.contains(id)))
                && r["eventGoodList"]
                    .array_items()
                    .all(|g| g.field_str("furniId").is_some_and(|id| fi.contains(id)))
        })
    }
    let conditions:Vec<Value>=t.exchange_facts["conditionPacks"].object_entries().filter_map(|(id,terms)|{
        let def=pkg.record(SHOP_TABLE,SHOP_GP_CONTAINER,id)?;
        let ty=def.i64("CondTrigPackageType")?;
        let (price,count)=(terms[0].as_i64()?,terms[1].as_i64()?);
        let items=terms.get(2).map(|tail|tail.object_entries().map(|(id,n)|reward(pkg,id,n.as_i64()?)).collect::<Option<Vec<_>>>()).unwrap_or(Some(Vec::new()))?;
        if !(1..=3).contains(&ty)||ty==2&&items.is_empty(){return None}
        Some(json!({"goodId":id,"giftPackageId":def.str("GiftPackageId"),"displayName":def.str("DisplayName"),"type":ty,"price":price,"originPrice":price,
          "currencyUnit":"CASH","currencyAvailableList":["CASH"],"availCount":count,"items":items,"gpTicketIdList":[],"discount":0,"specialItemInfos":{},"tab":["Tab_permPackage_24"]}))
    }).collect();
    t.gp["condtionTriggerGroup"] = Value::Array(conditions);
    add_native_offers(t, pkg)?;
    bind_rep(t, pkg);
    t.extra = red(t, pkg);
    Ok(())
}

// A month identifies the same issue in the list, transaction and persisted LS ledger.
pub(super) fn low(pattern: &Value, now: i64) -> Value {
    let (y, m, start, end) = month(now);
    let n = (y - 2019) * 12 + m - 4; // May 2019 = the first issue; historical 2026-11 = 91.
    if n < 1 {
        return json!({});
    }
    let period = format!("lggShdShopnumber{n}");
    let groups: Vec<_> = (1..=3).map(|i| format!("{period}_Group_{i}")).collect();
    let mut rows = Vec::new();
    let modern = now >= 1793505600;
    for q in pattern["goodList"].array_items() {
        let Some(idx) = q
            .field_str("groupId")
            .and_then(|g| g.rsplit('_').next())
            .and_then(|x| x.parse::<usize>().ok())
            .filter(|g| (1..=3).contains(g))
        else {
            continue;
        };
        let slot = q["slotId"].i64_or_zero();
        if slot <= 0 {
            continue;
        }
        let Some(serial) = q
            .field_str("goodId")
            .and_then(|s| s.rsplit('_').next())
            .and_then(|s| s.parse::<usize>().ok())
        else {
            continue;
        };
        let mut r = q.clone();
        r["goodId"] = json!(format!("LS_{period}_{serial}"));
        r["groupId"] = json!(groups[idx - 1]);
        if !modern && idx == 2 {
            match r["item"]["id"].as_str() {
                Some("30073" | "30083" | "30093") => r["availCount"] = json!(15),
                Some("30103") => r["availCount"] = json!(10),
                _ => {}
            }
        }
        rows.push(r)
    }
    let thresholds = [0, 1490, 11990];
    let gates: Vec<_> = groups
        .iter()
        .zip(thresholds)
        .map(|(g, th)| json!({"groupId":g,"lggThreshold":th}))
        .collect();
    let _ = start;
    json!({"type":1,"shopEndTime":end,"groups":groups,"groupsInfo":gates,"goodList":rows,"newFlag":[]})
}

fn bind_rep(t: &mut ShopTables, pkg: &Package) {
    let mut ids = BTreeMap::new();
    if let Some(rows) = t.rep["goodList"].as_array_mut() {
        for r in rows.iter_mut() {
            if let (Some(item), Some(id)) = (r["item"].field_str("id"), r.field_str("goodId")) {
                ids.insert(item.to_owned(), id.to_owned());
                r["availCount"] = json!(0);
            }
        }
    }
    let mut increases = Vec::new();
    for (activity, stock) in t.exchange_facts["repRestock"].object_entries() {
        let Some(start) = pkg
            .record(ACTIVITY_TABLE, "BasicInfo", activity)
            .and_then(|r| r.i64("StartTime"))
            .filter(|v| *v > 0)
        else {
            continue;
        };
        let mut goods = Map::new();
        for (item, quantity) in [("4003", 20), ("4001", 15), ("2004", 20), ("3303", 20)]
            .into_iter()
            .chain(stock.array_items().filter_map(|s| Some((s.as_str()?, 4))))
        {
            if let Some(id) = ids.get(item) {
                goods.insert(id.clone(), json!(quantity));
            }
        }
        increases.push(json!({"startTime":start,"goods":goods}));
    }
    t.rep["stockIncreases"] = Value::Array(increases)
}

fn red(t: &ShopTables, pkg: &Package) -> Value {
    let old = &t.extra["goodList"];
    let mut rows = Vec::new();
    for (i, term) in t.exchange_facts["redContracts"].array_items().enumerate() {
        let Some(start) = term[0].as_str().and_then(date) else {
            continue;
        };
        let end = term[1].as_str().and_then(date).map_or(-1, |n| n - 1);
        for (idx, price) in [(2, 150), (3, 600)] {
            let Some(id) = term[idx].as_str() else {
                continue;
            };
            let Some(name) = char_name(pkg, id) else {
                continue;
            };
            let good = old
                .array_items()
                .find(|r| r["item"]["id"] == id)
                .and_then(|r| r.field_str("goodId"))
                .map(str::to_owned)
                .unwrap_or_else(|| format!("ES_contract_{id}"));
            rows.push(json!({"goodId":good,"displayName":name,"originPrice":price,"price":price,"discount":0,"slotId":(8-i)*2+idx,
                "goodStartTime":start,"goodEndTime":end,"availCount":if i==0{1}else{6},"newFlagTimeStamp":start,"shopType":1,
                "item":{"id":id,"count":1,"type":"CHAR"}}))
        }
    }
    for (item, start) in [("32001", "2019-05-01"), ("STORY_REVIEW_COIN", "2021-10-15")] {
        if let Some(r) = old.array_items().find(|r| r["item"]["id"] == item) {
            let mut r = r.clone();
            r["goodStartTime"] = json!(date(start));
            rows.push(r)
        }
    }
    for (i, term) in t.exchange_facts["redTokens"].array_items().enumerate() {
        let Some(start) = term[0].as_str().and_then(date) else {
            continue;
        };
        let end = term[1].as_str().and_then(date).map_or(-1, |n| n - 1);
        let mut seq = 0;
        for (idx, rarity, price) in [(2, 4, 45), (3, 5, 180), (4, 6, 720)] {
            for job in term[idx].str_or_empty().split_whitespace() {
                seq += 1;
                let item = format!("tier{rarity}_{job}");
                let Some(r) = reward(pkg, &item, 1) else {
                    continue;
                };
                let legacy = if i == 2 {
                    old.array_items()
                        .find(|r| r["item"]["id"] == item)
                        .and_then(|r| r.field_str("goodId"))
                } else {
                    None
                };
                let id = legacy
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("ES_token_{start}_{item}"));
                rows.push(json!({"goodId":id,"displayName":item_name(pkg,&item),"originPrice":price,"price":price,"discount":0,"slotId":30+seq,
              "availCount":4,"shopType":2,"goodStartTime":start,"goodEndTime":end,"newFlagTimeStamp":start,"item":r}))
            }
        }
    }
    if let Some(r) = old
        .array_items()
        .find(|r| r["item"]["id"] == "mod_unlock_token")
    {
        rows.push(r.clone())
    }
    json!({"goodList":rows})
}

pub(super) fn native_offers(
    t: &ShopTables,
    pkg: &Package,
) -> Option<(Vec<Value>, Vec<Value>, Vec<Value>, Vec<Value>)> {
    let shop = pkg.root_record(SHOP_TABLE, SHOP_CLIENT_CLASS)?;
    let mut skins = BTreeMap::new();
    let mut gifts = BTreeMap::new();
    let mut pieces = BTreeMap::new();
    let mut sets = BTreeMap::new();
    let b = pkg
        .root_record(BUILDING_TABLE, BUILDING_ROOT_CLASS)
        .and_then(|r| r.table("CustomData"));
    let avatar = pkg
        .root_record("display_meta_table", "clz_Torappu_DisplayMetaData")
        .and_then(|r| r.table("PlayerAvatarData"));
    let timelines = skin_windows(&t.skin);
    for (id, windows) in &timelines {
        let Some(raw) = pkg.record(SKIN_TABLE, SKIN_CONTAINER, id) else {
            continue;
        };
        let Some(display) = raw.table("DisplaySkin") else {
            continue;
        };
        let Some(name) = display.nonempty_str("SkinName") else {
            continue;
        };
        let first = display.i64_or_zero("GetTime");
        for &[start, end, price] in windows {
            if start <= 0 || end != -1 && end < start || price < 0 || first > start {
                continue;
            }
            let mut row = json!({"goodId":format!("SS_{id}"),"skinId":id,"charId":raw.str("CharId"),"skinName":name,
                "price":price,"originPrice":price,"discount":0,"slotId":display.i64_or_zero("SortId"),"startDateTime":start,
                "endDateTime":end,"currencyUnit":"DIAMOND","desc1":null,"desc2":null});
            if first == start {
                let desc = format!("购买首次发售时装【{name}】获得");
                if let Some(bonus) = avatar
                    .and_then(|a| {
                        a.records("AvatarList").find(|x| {
                            x.str("AvatarDesc") == Some(desc.as_str())
                                && x.i64("AvatarStartTs") == Some(start)
                        })
                    })
                    .and_then(|a| a.nonempty_str("AvatarId"))
                {
                    row["firstSaleAvatar"] = json!(bonus)
                }
            }
            skins.insert((id.to_owned(), start), row);
        }
    }
    for tag in shop.records("RecommendList") {
        let Some((s, e)) = tag
            .i64("StartDatetime")
            .zip(tag.i64("EndDatetime"))
            .filter(|(s, e)| *s > 0 && *s < *e)
        else {
            continue;
        };
        let tmpl = tag.table("TemplateParam");
        for rec in tag.records("GroupList").flat_map(|g| g.records("DataList")) {
            let Some(id) = rec.nonempty_str("Param1") else {
                continue;
            };
            match rec.i64("Cmd") {
                Some(3) => {
                    if let Some(row) = rec
                        .nonempty_str("SkinId")
                        .and_then(|skin| skins.get_mut(&(skin.to_owned(), s)))
                    {
                        row["goodId"] = json!(id);
                        row["slotId"] = json!(tag.i64_or_zero("OrderNum"));
                    }
                }
                Some(2) => {
                    let Some(terms) = t.exchange_facts["giftContents"]
                        .get(id)
                        .and_then(Value::as_object)
                    else {
                        continue;
                    };
                    let Some(param) = tmpl
                        .and_then(|r| r.table("NormalGiftParam"))
                        .filter(|r| r.str("GoodId") == Some(id))
                    else {
                        continue;
                    };
                    let Some(def) = pkg.record(SHOP_TABLE, SHOP_GP_CONTAINER, id).filter(|r| {
                        r.nonempty_str("DisplayName") == param.nonempty_str("GiftPackageName")
                    }) else {
                        continue;
                    };
                    let Some(items) = terms
                        .iter()
                        .map(|(k, n)| reward(pkg, k, n.as_i64()?))
                        .collect::<Option<Vec<_>>>()
                    else {
                        continue;
                    };
                    let Some(price) = param.i64("Price").filter(|x| *x > 0) else {
                        continue;
                    };
                    let Some(limit) = param.i64("AvailCount").filter(|x| *x > 0) else {
                        continue;
                    };
                    gifts.insert(id.to_owned(),json!({"goodId":id,"giftPackageId":def.str("GiftPackageId"),"displayName":def.str("DisplayName"),
                    "priority":tag.i64_or_zero("OrderNum"),"availCount":limit,"currencyUnit":"CASH","currencyAvailableList":["CASH"],"price":price,"originPrice":price,
                    "discount":0,"items":items,"specialItemInfos":{},"tab":[],"startDateTime":param.i64("ShowStartTs"),"endDateTime":param.i64("ShowEndTs")}));
                }
                Some(8) => {
                    let Some((b, param)) = b.zip(tmpl.and_then(|p| p.table("NormalFurnParam")))
                    else {
                        continue;
                    };
                    let Some(theme) = param
                        .nonempty_str("FurnPackId")
                        .and_then(|id| b.dict_record("Themes", id))
                    else {
                        continue;
                    };
                    let mut goods = Vec::new();
                    let mut members = Vec::new();
                    let mut event = Vec::new();
                    let mut decor = 0;
                    let Some(ids) = theme.list("Furnitures") else {
                        continue;
                    };
                    let mut complete = true;
                    for i in 0..ids.len() {
                        let Some(fid) = ids.str(i) else { continue };
                        let Some(m) = b.dict_record("Furnitures", fid) else {
                            complete = false;
                            break;
                        };
                        let group = m
                            .nonempty_str("GroupId")
                            .and_then(|id| b.dict_record("Groups", id));
                        let section = group.and_then(|g| g.str("Name"));
                        let seq = group.and_then(|g| g.i64("SortId")).unwrap_or(0);
                        let quantity = m.i64_or_zero("Quantity").max(1);
                        decor += m.i64_or_zero("Comfort") * quantity;
                        if m.nonempty_str("ObtainApproach")
                            .is_some_and(|a| a.contains("家具商店"))
                        {
                            let quote = &t.exchange_facts["furniturePrices"][fid];
                            let archived =
                                t.furni["goods"].array_items().find(|q| q["furniId"] == fid);
                            let Some((dia, coin)) =
                                quote[0].as_i64().zip(quote[1].as_i64()).or_else(|| {
                                    let q = archived?;
                                    q["priceDia"].as_i64().zip(q["priceCoin"].as_i64())
                                })
                            else {
                                complete = false;
                                break;
                            };
                            let gid = format!("{id}_{fid}_{s}");
                            goods.push(json!({"goodId":gid,"furniId":fid,"shopDisplay":1,"displayName":m.str("Name"),"priceCoin":coin,"priceDia":dia,
                            "discount":0,"originPriceCoin":coin,"originPriceDia":dia,"saleBegin":s,"end":e,"count":if m.i64_or_zero("IsOnly")>0{quantity}else{-1},"sequence":seq}));
                            members.push(
                                json!({"goodId":gid,"count":quantity,"set":section,"sequence":seq}),
                            );
                        } else {
                            event.push(json!({"furniId":fid,"name":m.str("Name"),"count":quantity,"set":section,"sequence":seq}));
                        }
                    }
                    if !complete
                        || members.is_empty()
                        || members.len() != param.i64_or_zero("Count") as usize
                    {
                        continue;
                    }
                    if let Some(gs) = theme.list("Groups") {
                        for i in 0..gs.len() {
                            if let Some(g) = gs.str(i).and_then(|id| b.dict_record("Groups", id)) {
                                decor += g.i64_or_zero("Comfort");
                            }
                        }
                    }
                    for g in goods {
                        pieces.insert(g["goodId"].str_or_empty().to_owned(), g);
                    }
                    sets.insert((id.to_owned(),s),json!({"packageId":id,"icon":format!("icon_furngroup_{id}"),"name":theme.str("Name"),
                   "description":theme.str("Desc"),"sequence":tag.i64_or_zero("OrderNum"),"saleBegin":s,"saleEnd":e,"decoration":decor,
                   "goodList":members,"eventGoodList":event,"imageList":[]}));
                }
                _ => {}
            }
        }
    }
    Some((
        skins.into_values().collect(),
        gifts.into_values().collect(),
        pieces.into_values().collect(),
        sets.into_values().collect(),
    ))
}
fn add_native_offers(t: &mut ShopTables, pkg: &Package) -> RuleResult {
    let Some((skins, gifts, pieces, sets)) = native_offers(t, pkg) else {
        return Ok(());
    };
    fn merge(table: &mut Value, field: &str, rows: Vec<Value>, key: &str) {
        if !table[field].is_array() {
            table[field] = json!([])
        }
        let dest = table[field].as_array_mut().unwrap();
        let keys: BTreeSet<_> = rows.iter().filter_map(|row| row.field_str(key)).collect();
        dest.retain(|r| r.field_str(key).is_some_and(|id| !keys.contains(id)));
        dest.extend(rows);
    }
    t.skin["goodList"] = Value::Array(skins);
    if let Some(fields) = t.skin.as_object_mut() {
        fields.remove("windows");
        fields.remove("recall");
    }
    merge(&mut t.gp, "oneTimeGP", gifts, "goodId");
    merge(&mut t.furni, "goods", pieces, "goodId");
    merge(&mut t.furni, "groups", sets, "packageId");
    Ok(())
}

impl ShopTables {
    pub(crate) fn gp_at(&self, now: i64) -> Cow<'_, Value> {
        if !self.original {
            return Cow::Borrowed(&self.gp);
        }
        let group = &self.gp["monthlyGroup"];
        let Some(first) = group["startDateTime"].as_i64() else {
            return Cow::Borrowed(&self.gp);
        };
        let (y, m, begin, end) = month(now);
        let (by, bm, _, _) = month(first);
        let shift = (y - by) * 12 + m - bm;
        if shift == 0 {
            return Cow::Borrowed(&self.gp);
        }
        let Some(base) = group["groupId"]
            .as_str()
            .and_then(|x| x.strip_prefix("gM_"))
            .and_then(|n| n.parse::<i64>().ok())
        else {
            return Cow::Borrowed(&self.gp);
        };
        let group_id = format!("gM_{}", base + shift);
        let mut all = Map::new();
        for (_, pack) in group["packages"].object_entries() {
            let Some(id) = pack.field_str("giftPackageId") else {
                continue;
            };
            let hour = |date: &str| self::date(date).map(|t| t + 12 * 3600).unwrap();
            let since = match id {
                "M_2" => Some(hour("2023-01-17")),
                "M_4" => Some(hour("2023-08-01")),
                "M_5" | "M_6" => Some(hour("2024-08-01")),
                _ => None,
            };
            if since.is_some_and(|start| now < start) {
                continue;
            }
            let old_material = id == "M_4" && now < hour("2024-08-01");
            if old_material && now >= self::date("2024-08-01").unwrap() {
                continue;
            }
            let gid = format!("GP_{group_id}_{id}");
            let mut row = pack.clone();
            if old_material {
                for item in row["items"].as_array_mut().into_iter().flatten() {
                    if let Some(prefix) = item["id"]
                        .as_str()
                        .and_then(|s| s.strip_suffix("_voucher_perm"))
                    {
                        item["id"] = json!(format!("{prefix}_issue_voucher"));
                    }
                }
                // Preview labels of permanent vouchers do not describe the expiring edition.
                row["specialItemInfos"] = json!({});
            }
            row["goodId"] = json!(gid);
            row["groupId"] = json!(group_id);
            all.insert(gid, row);
        }
        let mut result = self.gp.clone();
        result["monthlyGroup"] =
            json!({"groupId":group_id,"startDateTime":begin,"endDateTime":end,"packages":all});
        Cow::Owned(result)
    }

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
        let (y, m, start, end) = month(now);
        let index = y * 12 + m;
        if kind == ShopListKind::Extra {
            if let Some(old) = table["goodList"]
                .array_items()
                .find(|r| r["item"]["id"] == "mod_unlock_token")
            {
                let anchor = old["goodEndTime"].i64_or_zero();
                let (by, bm, _, _) = month(anchor);
                let n = 22 + index - by * 12 - bm;
                if n > 0 && !rows.iter().any(|r| r["item"]["id"] == "mod_unlock_token") {
                    let mut r = old.clone();
                    r["goodId"] = json!(format!("ES_xShdShopMonth{n}_1"));
                    r["goodStartTime"] = json!(start);
                    r["goodEndTime"] = json!(end);
                    rows.push(r)
                }
            }
            return Cow::Owned(json!({"goodList":rows}));
        }
        let Some(gacha) = gacha else {
            return Cow::Borrowed(table);
        };
        let hs = kind == ShopListKind::High;
        let prefix = if hs { "HS" } else { "KS" };
        let mut progress = Map::new();
        for old in table["goodList"].array_items() {
            let id = old["goodId"].str_or_empty();
            let prog = old["progressGoodId"].str_or_empty();
            let is_mod = hs && old["item"]["id"] == "mod_unlock_token";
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
            let shift = index - by * 12 - bm;
            let prog_id = if is_mod {
                String::new()
            } else {
                let Ok(n) = prog[3..].parse::<i64>() else {
                    continue;
                };
                if n + shift < 1 {
                    continue;
                }
                format!("{}{}", &prog[..3], n + shift)
            };
            let new_id = format!("{prefix}_{}", base_index + shift);
            if !rows.iter().any(|r| r["goodId"] == new_id) {
                let mut row = old.clone();
                row["goodId"] = json!(new_id);
                row["goodStartTime"] = json!(start);
                row["goodEndTime"] = json!(end);
                if !is_mod {
                    row["progressGoodId"] = json!(prog_id);
                }
                rows.push(row);
            }
            if !is_mod {
                if let Some(tiers) = table["progressGoodList"].get(prog) {
                    if tiers.array_items().all(|r| {
                        r["item"]
                            .field_str("id")
                            .zip(r["item"].field_str("type"))
                            .is_some_and(|(id, ty)| grantable(pkg, id, ty))
                    }) {
                        progress.insert(prog_id, tiers.clone());
                    }
                }
            }
        }
        for pool in gacha.active_pools(now) {
            let pool_id = pool.pool_id.as_str();
            let core = matches!(
                pool.rule_type.as_str(),
                "CLASSIC" | "CLASSIC_DOUBLE" | "FESCLASSIC"
            );
            let mut append = |slot: i64,
                              item: &str,
                              price: i64,
                              limit: i64,
                              display: Option<&str>,
                              ty: &str| {
                if rows
                    .iter()
                    .any(|r| r["item"]["id"] == item && r["goodStartTime"] == pool.open_time)
                {
                    return;
                }
                let id = format!("{prefix}_{pool_id}_{slot}");
                rows.push(json!({"goodId":id,"displayName":display,"priority":if slot<=4{1}else{2},"number":slot,"goodType":"NORMAL","item":{"id":item,"type":ty,"count":1},"progressGoodId":null,"price":price,"originPrice":price,"discount":0,
                 "availCount":limit,"goodStartTime":pool.open_time,"goodEndTime":pool.end_time}));
            };
            if hs || core {
                let terms = &self.exchange_facts["contracts"][pool_id];
                for (i, slot) in [(0, 1), (1, 2)] {
                    let named = terms[i].as_str().filter(|id| {
                        crate::gacha::char_rarity(pkg, id) == Some(if i == 0 { 5 } else { 4 })
                    });
                    let dynamic = if pool.rule_type == "FESCLASSIC" {
                        pkg.record(
                            dtnext_rules_core::tables::GACHA_TABLE,
                            "FesGachaPoolRelateItem",
                            pool_id,
                        )
                        .and_then(|r| {
                            r.nonempty_str(if i == 0 {
                                "RarityRank6ItemId"
                            } else {
                                "RarityRank5ItemId"
                            })
                        })
                    } else {
                        None
                    };
                    let Some(item) = named.or(dynamic) else {
                        continue;
                    };
                    let ty = if named.is_some() {
                        "CHAR".to_owned()
                    } else {
                        let Some(t) = item_type_name(pkg, item) else {
                            continue;
                        };
                        t
                    };
                    let price = if hs {
                        if i == 0 {
                            180
                        } else {
                            45
                        }
                    } else if now >= 1746072000 {
                        if i == 0 {
                            1800
                        } else {
                            450
                        }
                    } else if i == 0 {
                        2000
                    } else {
                        500
                    };
                    append(
                        if hs && core { slot + 2 } else { slot },
                        item,
                        price,
                        1,
                        char_name(pkg, item).or_else(|| item_name(pkg, item)),
                        &ty,
                    );
                }
            }
            if matches!(pool.rule_type.as_str(), "FESCLASSIC" | "CLASSIC_ATTAIN") {
                let item = "classic_gacha_10";
                if let Some(ty) = item_type_name(pkg, item) {
                    append(
                        if hs { 7 } else { 4 },
                        item,
                        if hs { 60 } else { 700 },
                        1,
                        item_name(pkg, item),
                        &ty,
                    );
                }
            }
            if hs && self.exchange_facts["contracts"].get(pool_id).is_some() && !core {
                if let Some(ty) = item_type_name(pkg, "32001") {
                    append(12, "32001", 15, 30, item_name(pkg, "32001"), &ty);
                }
                if let Some(rotation) = self.exchange_facts["rotations"].get(pool_id) {
                    let mut slot = 13;
                    for (tier, price) in [(5, 35), (6, 135)] {
                        for role in rotation["tokens"].array_items().filter_map(Value::as_str) {
                            let item = format!("tier{tier}_{role}");
                            if let Some(ty) = item_type_name(pkg, &item) {
                                append(slot, &item, price, 4, item_name(pkg, &item), &ty);
                                slot += 1;
                            }
                        }
                    }
                    for (item, n) in rotation["materials"].object_entries() {
                        if let Some((ty, price)) = item_type_name(pkg, item).zip(n.as_i64()) {
                            append(slot, item, price, -1, item_name(pkg, item), &ty);
                            slot += 1;
                        }
                    }
                }
            }
        }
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
                r["priority"].i64_or_zero(),
                r["number"].i64_or_zero(),
                r["goodId"].str_or_empty().to_owned(),
            )
        });
        Cow::Owned(json!({"goodList":rows,"progressGoodList":progress,"newFlag":[]}))
    }
}

fn skin_windows(facts: &Value) -> BTreeMap<String, Vec<[i64; 3]>> {
    let mut direct = BTreeMap::<String, Vec<[i64; 3]>>::new();
    for (id, rows) in facts["windows"].object_entries() {
        for r in rows.array_items() {
            if let (Some(start), Some(end), Some(price)) =
                (r[0].as_i64(), r[1].as_i64(), r[2].as_i64())
            {
                if start > 0 && (end == -1 || end >= start) && price >= 0 {
                    direct
                        .entry(id.clone())
                        .or_default()
                        .push([start, end, price]);
                }
            }
        }
    }
    let periods: Vec<_> = facts["recall"]["periods"]
        .array_items()
        .map(|r| r[0].as_i64().zip(r[1].as_i64()))
        .collect();
    for (id, entry) in facts["recall"]["members"].object_entries() {
        let Some((index, price)) = entry[0]
            .as_u64()
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| usize::try_from(i).ok())
            .zip(entry[1].as_i64())
        else {
            continue;
        };
        if price < 0 || index >= periods.len() {
            continue;
        }
        let rows = direct.entry(id.clone()).or_default();
        let base = rows.clone();
        for &(start, end) in periods[index..].iter().flatten() {
            if start <= 0 || end < start {
                continue;
            }
            let mut spans = vec![(start, end)];
            for &[a, b, _] in &base {
                let b = if b == -1 { i64::MAX } else { b };
                let mut passthrough = Vec::new();
                for (lo, hi) in spans {
                    if b < lo || a > hi {
                        passthrough.push((lo, hi));
                    } else {
                        if lo < a {
                            passthrough.push((lo, a - 1))
                        }
                        if b < hi {
                            passthrough.push((b + 1, hi))
                        }
                    }
                }
                spans = passthrough;
            }
            rows.extend(spans.into_iter().map(|(a, b)| [a, b, price]));
        }
    }
    for rows in direct.values_mut() {
        rows.sort_unstable();
        rows.dedup();
    }
    direct
}
