use super::*;

pub(super) fn bind(t: &mut ShopTables, pkg: &Package) {
    let mut levels: Vec<_> = t.exchange_facts["levelPacks"]
        .object_entries()
        .filter_map(|(id, terms)| level_pack(pkg, id, terms))
        .collect();
    levels.sort_by_key(|r| (r["playerLevel"].as_i64(), r["price"].as_i64()));
    t.gp["levelGP"] = Value::Array(levels);
    for key in [
        "oneTimeGP",
        "monthlySub",
        "chooseGroup",
        "condtionTriggerGroup",
    ] {
        if let Some(rows) = t.gp[key].as_array_mut() {
            rows.retain(|row| matches_package(pkg, key, row));
        }
    }
}

fn matches_package(pkg: &Package, group: &str, row: &Value) -> bool {
    let Some(id) = row.field_str("goodId") else {
        return false;
    };
    if group == "monthlySub" {
        return monthly_sub_good_id(Some(pkg)).as_deref() == Some(id);
    }
    let Some(def) = pkg.record(SHOP_TABLE, SHOP_GP_CONTAINER, id) else {
        return false;
    };
    def.nonempty_str("DisplayName") == row.field_str("displayName")
        && row["items"].array_items().all(|item| grantable(pkg, item))
}

pub(super) fn pack_row(
    id: &str,
    def: Record<'_>,
    currency: &str,
    price: i64,
    limit: i64,
    items: Vec<RewardBundle>,
) -> Value {
    json!({
        "goodId": id,
        "giftPackageId": def.str("GiftPackageId"),
        "displayName": def.str("DisplayName"),
        "currencyUnit": currency,
        "currencyAvailableList": [currency],
        "price": price,
        "originPrice": price,
        "availCount": limit,
        "discount": 0,
        "items": items,
        "specialItemInfos": {},
    })
}

fn level_pack(pkg: &Package, id: &str, terms: &Value) -> Option<Value> {
    let def = pkg.record(SHOP_TABLE, SHOP_GP_CONTAINER, id)?;
    let (price, contents) = terms[0].as_i64().zip(terms[1].as_object())?;
    let gift_id = def.nonempty_str("GiftPackageId")?;
    let level = gift_id.rsplit('_').next()?.parse::<i64>().ok()?;
    if def.str("GoodId") != Some(id) || id.strip_prefix("GP_") != Some(gift_id) {
        return None;
    }
    let mut items = rewards(pkg, contents.iter())?;
    if price > 0 {
        items.insert(0, reward(pkg, "4003", price * 180)?);
    }
    let mut row = pack_row(id, def, "DIAMOND", price, 1, items);
    row["playerLevel"] = json!(level);
    row["priority"] = json!(level);
    row["tab"] = json!(["Tab_permPackage_24"]);
    Some(row)
}

pub(super) fn bind_conditions(t: &mut ShopTables, pkg: &Package) {
    let conditions = t.exchange_facts["conditionPacks"]
        .object_entries()
        .filter_map(|(id, terms)| condition_pack(pkg, id, terms))
        .collect();
    t.gp["condtionTriggerGroup"] = Value::Array(conditions);
}

fn condition_pack(pkg: &Package, id: &str, terms: &Value) -> Option<Value> {
    let def = pkg.record(SHOP_TABLE, SHOP_GP_CONTAINER, id)?;
    let kind = def.i64("CondTrigPackageType")?;
    let (price, count) = (terms[0].as_i64()?, terms[1].as_i64()?);
    let items = match terms.get(2) {
        Some(contents) => rewards(pkg, contents.object_entries())?,
        None => Vec::new(),
    };
    if !(1..=3).contains(&kind) || kind == 2 && items.is_empty() {
        return None;
    }
    let mut row = pack_row(id, def, "CASH", price, count, items);
    row["type"] = json!(kind);
    row["gpTicketIdList"] = json!([]);
    row["tab"] = json!(["Tab_permPackage_24"]);
    Some(row)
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
        let mut packages = Map::new();
        for (_, pack) in group["packages"].object_entries() {
            if let Some((id, row)) = monthly_pack(pack, &group_id, now) {
                packages.insert(id, row);
            }
        }
        let mut result = self.gp.clone();
        result["monthlyGroup"] = json!({
            "groupId": group_id,
            "startDateTime": begin,
            "endDateTime": end,
            "packages": packages,
        });
        Cow::Owned(result)
    }
}

fn monthly_pack(pack: &Value, group_id: &str, now: i64) -> Option<(String, Value)> {
    let id = pack.field_str("giftPackageId")?;
    let launch = |day: &str| date(day).map(|t| t + 12 * 3600).unwrap();
    let since = match id {
        "M_2" => Some(launch("2023-01-17")),
        "M_4" => Some(launch("2023-08-01")),
        "M_5" | "M_6" => Some(launch("2024-08-01")),
        _ => None,
    };
    if since.is_some_and(|start| now < start) {
        return None;
    }
    let old_material = id == "M_4" && now < launch("2024-08-01");
    if old_material && now >= date("2024-08-01").unwrap() {
        return None;
    }
    let good_id = format!("GP_{group_id}_{id}");
    let mut row = pack.clone();
    if old_material {
        use_expiring_vouchers(&mut row);
    }
    row["goodId"] = json!(good_id);
    row["groupId"] = json!(group_id);
    Some((good_id, row))
}

fn use_expiring_vouchers(row: &mut Value) {
    for item in row["items"].as_array_mut().into_iter().flatten() {
        if let Some(prefix) = item["id"]
            .as_str()
            .and_then(|s| s.strip_suffix("_voucher_perm"))
        {
            item["id"] = json!(format!("{prefix}_issue_voucher"));
        }
    }
    // 永久凭证的预览说明不适用于旧版限时凭证。
    row["specialItemInfos"] = json!({});
}
