use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value;

pub(super) fn validate_config_shape(key: &str, value: &Value) -> Result<()> {
    if !value.is_object() && !value.is_array() {
        bail!("resource must be an object/array");
    }

    match key {
        "gacha/gacha_detail_table.json" => gacha_details(value),
        "depot/voucher.json" => vouchers(value),
        key if key.starts_with("crisis/") => crisis_v1(value),
        key if key.starts_with("crisisV2/") => crisis_v2(value),
        "shop/GPGoodList.json" => gp_goods(value),
        "shop/SkinGoodList.json" if value.get("windows").is_some() => skin_windows(value),
        "shop/FurniGoodList.json" => config_object_list(&value["goods"], "goods", "goodId"),
        key if key.starts_with("shop/") && key.ends_with("GoodList.json") => {
            config_object_list(&value["goodList"], "goodList", "goodId")
        }
        "shop/AllProductList.json" => products(value),
        "shop/shop-schedule.json" => {
            crate::shop_schedule::ShopSchedule::deserialize(value)?;
            Ok(())
        }
        "shop/credit-shop-rows.json" => credit_rows(value),
        "shop/templateShop.json" => template_shops(value),
        _ => Ok(()),
    }
}

fn config_object<'a>(value: &'a Value, field: &str) -> Result<&'a serde_json::Map<String, Value>> {
    value
        .as_object()
        .with_context(|| format!("{field} must be an object"))
}

fn config_array<'a>(value: &'a Value, field: &str) -> Result<&'a [Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .with_context(|| format!("{field} must be an array"))
}

fn config_id<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .as_str()
        .filter(|id| !id.is_empty())
        .with_context(|| format!("{field} must be a nonempty string"))
}

fn config_object_list(value: &Value, field: &str, id: &str) -> Result<()> {
    for entry in config_array(value, field)? {
        config_id(&entry[id], id)?;
    }
    Ok(())
}

fn optional_objects(value: &Value, fields: &[&str]) -> Result<()> {
    for &field in fields {
        if let Some(map) = value.get(field) {
            config_object(map, field)?;
        }
    }
    Ok(())
}

fn gacha_details(value: &Value) -> Result<()> {
    let details = config_object(&value["details"], "details")?;
    if details.is_empty() {
        bail!("details is empty");
    }
    let mut has_characters = false;
    for (pool, detail) in details {
        if pool.is_empty() {
            bail!("empty gacha pool id");
        }
        config_object(detail, "gacha detail")?;
        config_object(&detail["availCharInfo"], "availCharInfo")?;
        for entry in config_array(&detail["availCharInfo"]["perAvailList"], "perAvailList")? {
            config_object(entry, "perAvailList entry")?;
            if entry["rarityRank"].as_i64().is_none() {
                bail!("rarityRank must be an integer");
            }
            let characters = config_array(&entry["charIdList"], "charIdList")?;
            for character in characters {
                config_id(character, "charIdList entry")?;
            }
            has_characters |= !characters.is_empty();
            if entry.get("totalPercent").is_some_and(|v| !v.is_number()) {
                bail!("totalPercent must be numeric");
            }
        }
        if let Some(info) = detail.get("upCharInfo").filter(|v| !v.is_null()) {
            config_object(info, "upCharInfo")?;
            for entry in config_array(&info["perCharList"], "perCharList")? {
                config_object(entry, "perCharList entry")?;
                for character in config_array(&entry["charIdList"], "UP charIdList")? {
                    config_id(character, "UP charIdList entry")?;
                }
            }
        }
        for field in ["gachaObjList", "weightUpCharInfoList", "limitedChar"] {
            if let Some(list) = detail.get(field).filter(|v| !v.is_null()) {
                config_array(list, field)?;
            }
        }
    }
    if !has_characters {
        bail!("gacha details have no available characters");
    }
    Ok(())
}

fn vouchers(value: &Value) -> Result<()> {
    let vouchers = config_object(value, "voucher table")?;
    let mut has_items = false;
    for (id, entry) in vouchers {
        if id.is_empty() {
            bail!("empty voucher id");
        }
        config_object(entry, "voucher entry")?;
        let items = config_array(&entry["itemList"], "itemList")?;
        has_items |= !items.is_empty();
        for item in items {
            config_id(&item["id"], "voucher item id")?;
            if item.get("count").is_some_and(|v| v.as_i64().is_none()) {
                bail!("voucher item count must be an integer");
            }
            if let Some(ty) = item.get("type") {
                config_id(ty, "voucher item type")?;
            }
        }
        if let Some(ty) = entry.get("voucherType") {
            config_id(ty, "voucherType")?;
        }
        if entry.get("pickNum").is_some_and(|v| v.as_i64().is_none()) {
            bail!("pickNum must be an integer");
        }
        if let Some(extra) = entry.get("extraDataDic") {
            config_object(extra, "extraDataDic")?;
        }
        if let Some(time) = entry.get("validTimeInfo") {
            config_object(time, "validTimeInfo")?;
            for field in ["startTs", "endTs"] {
                if time.get(field).is_some_and(|v| v.as_i64().is_none()) {
                    bail!("validTimeInfo.{field} must be an integer");
                }
            }
        }
    }
    if !has_items {
        bail!("voucher table has no items");
    }
    Ok(())
}

fn crisis_v1(value: &Value) -> Result<()> {
    let data = &value["data"];
    config_object(data, "data")?;
    let seasons = config_array(&data["seasonInfo"], "seasonInfo")?;
    for season in seasons {
        config_object(season, "seasonInfo entry")?;
        config_id(&season["seasonId"], "seasonId")?;
        if let Some(stages) = season.get("stages") {
            config_object(stages, "stages")?;
        }
    }
    if let Some(training) = data.get("trainingInfo") {
        config_object(training, "trainingInfo")?;
        optional_objects(training, &["stages", "runeInfo"])?;
    }
    optional_objects(data, &["runeInfoList", "stageRune"])?;
    if seasons.is_empty()
        && data["trainingInfo"]["stages"]
            .as_object()
            .is_none_or(|stages| stages.is_empty())
    {
        bail!("crisis data has neither seasons nor training stages");
    }
    Ok(())
}

fn crisis_v2(value: &Value) -> Result<()> {
    let info = &value["info"];
    config_object(info, "info")?;
    config_id(&info["seasonId"], "seasonId")?;
    let stages = config_object(&info["mapStageDataMap"], "mapStageDataMap")?;
    let details = config_object(&info["mapDetailDataMap"], "mapDetailDataMap")?;
    if stages.is_empty() && details.is_empty() {
        bail!("crisisV2 info has no maps");
    }
    for map in stages.values().chain(details.values()) {
        config_object(map, "crisisV2 map entry")?;
    }
    optional_objects(info, &["seasonConst", "achievementDataMap"])?;
    Ok(())
}

fn gp_goods(value: &Value) -> Result<()> {
    config_object(value, "GP shop")?;
    config_object_list(&value["monthlySub"], "monthlySub", "goodId")?;
    for field in ["levelGP", "oneTimeGP"] {
        if let Some(list) = value.get(field) {
            config_object_list(list, field, "goodId")?;
        }
    }
    for field in ["weeklyGroup", "monthlyGroup"] {
        if let Some(group) = value.get(field) {
            config_object(group, field)?;
            let packages = config_object(&group["packages"], "packages")?;
            for (id, package) in packages {
                if id.is_empty() {
                    bail!("empty GP package id");
                }
                config_object(package, "GP package")?;
            }
        }
    }
    for field in [
        "chooseGroup",
        "conditionChooseGroup",
        "condtionTriggerGroup",
    ] {
        if let Some(list) = value.get(field) {
            config_array(list, field)?;
        }
    }
    Ok(())
}

fn skin_windows(value: &Value) -> Result<()> {
    for (id, periods) in config_object(&value["windows"], "skin sale windows")? {
        if id.is_empty() {
            bail!("empty skin id");
        }
        let mut starts = std::collections::BTreeSet::new();
        for row in config_array(periods, "skin sale periods")? {
            let window = config_array(row, "skin sale window")?;
            let (Some(start), Some(end), Some(price)) =
                (row[0].as_i64(), row[1].as_i64(), row[2].as_i64())
            else {
                bail!("invalid skin sale window: {id}")
            };
            if window.len() != 3
                || start <= 0
                || end != -1 && end < start
                || price < 0
                || !starts.insert(start)
            {
                bail!("invalid or repeated skin sale window: {id}")
            };
        }
    }
    Ok(())
}

fn products(value: &Value) -> Result<()> {
    for product in config_array(&value["productList"], "productList")? {
        config_object(product, "product")?;
        if product["store_id"].as_i64().is_none() {
            bail!("product store_id must be an integer");
        }
    }
    Ok(())
}

fn credit_rows(value: &Value) -> Result<()> {
    for row in config_array(&value["rows"], "rows")? {
        config_object_list(row, "credit row", "id")?;
    }
    Ok(())
}

fn template_shops(value: &Value) -> Result<()> {
    let shops = config_object(value, "template shops")?;
    for (id, shop) in shops {
        if id.is_empty() {
            bail!("empty template shop id");
        }
        if shop.is_null() {
            continue;
        }
        config_object(shop, "template shop")?;
        let groups: Vec<_> = match &shop["shopGroup"] {
            Value::Object(groups) => groups.values().collect(),
            Value::Array(groups) => groups.iter().collect(),
            _ => bail!("shopGroup must be an object/array"),
        };
        for group in groups {
            config_object(group, "template shop group")?;
            for field in ["shopGood", "progressGoods"] {
                if let Some(goods) = group.get(field) {
                    if !goods.is_object() && !goods.is_array() {
                        bail!("{field} must be an object/array");
                    }
                }
            }
        }
    }
    Ok(())
}
