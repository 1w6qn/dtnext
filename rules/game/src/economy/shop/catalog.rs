//! Store list sources. Native contract schedules and explicit local stock stay distinct.

pub mod credit;
pub mod limited;
pub(super) mod low_local;

use super::*;

pub(super) fn supplement_local_level_gp(src: &ConfigBlobs, gp: &mut Value) -> RuleResult {
    const FILE: &str = "local-level-gp.json";
    let bytes = some_or!(src.get(FILE), return Ok(()));
    let offers = some_or!(
        gp.get_mut("levelGP").and_then(Value::as_array_mut),
        return Ok(())
    );
    let extra: Value = dtnext_json::from_slice(bytes)
        .map_err(|err| RuleError::internal(format!("本机等级礼包配置无效：{err}")))?;
    let anchor = some_or!(extra["anchorGoodId"].as_str(), return Ok(()));
    if !offers.iter().any(|row| {
        row["goodId"] == anchor && crate::shop_buy::diamond_level_gp_price(row, "level").is_some()
    }) {
        return Ok(());
    }
    for row in extra["levelGP"].array_items() {
        let id = row["goodId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .or_internal("本机等级礼包缺商品 ID")?;
        if offers.iter().any(|existing| existing["goodId"] == id) {
            continue;
        }
        if crate::shop_buy::diamond_level_gp_price(row, "level").is_none()
            || row["items"].as_array().is_none_or(Vec::is_empty)
        {
            return Err(RuleError::internal("本机等级礼包缺游戏内价格或物品"));
        }
        let mut row = row.clone();
        row["displayName"] = json!(format!(
            "【本机】{}",
            row["displayName"].as_str().unwrap_or(id)
        ));
        offers.push(row);
    }
    Ok(())
}

pub(super) fn describe_rename_expiry(package: &Package, pack: &mut Value) {
    let (Some(good), Some(items)) = (pack["goodId"].as_str(), pack["items"].as_array()) else {
        return;
    };
    let updates: Vec<_> = items
        .iter()
        .filter(|row| row["type"] == "RENAMING_CARD" && row["count"] == 1)
        .filter_map(|row| {
            let id = row["id"].as_str()?;
            let days = crate::economy::shop_items::rename_valid_days(package, good, id).ok()??;
            Some((id.to_owned(), days))
        })
        .collect();
    for (id, days) in updates {
        if let Some(info) = pack["specialItemInfos"][id].as_object_mut() {
            let desc = info.field_str("specialDesc").unwrap_or_default();
            info.insert(
                "specialDesc".to_owned(),
                json!(format!("{desc}领取后 {days} 天到期。")),
            );
        }
    }
}

/// The two native level ladders are independent. Other payment shapes are
/// not interpreted as a level progression.
pub(super) fn level_gp_series(pack: &Value) -> Option<bool> {
    if crate::shop_buy::is_free_gp(pack) {
        Some(true)
    } else if crate::shop_buy::diamond_level_gp_price(pack, "level").is_some() {
        Some(false)
    } else {
        None
    }
}

// 内容包缺失时允许使用静态目录，加载后须核对 GP 商品 ID。
pub(super) fn gp_good_known(package: Option<&Package>, good_id: &str) -> bool {
    let package = some_or!(package, return true);
    if good_id.is_empty() {
        return false;
    }
    if package
        .record(SHOP_TABLE, SHOP_GP_CONTAINER, good_id)
        .is_some()
    {
        return true;
    }
    monthly_sub_good_id(Some(package)).is_some_and(|known| known == good_id)
}
