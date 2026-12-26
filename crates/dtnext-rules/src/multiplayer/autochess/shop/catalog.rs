use super::*;

const PERMANENT_STATE: [&str; 3] = [ROOT, "shop", "permShop"];

pub(super) enum Catalog<'a> {
    Permanent(Value),
    Season { shop: &'a Value, path: [&'a str; 4] },
}

impl<'a> Catalog<'a> {
    pub(super) fn resolve(
        data: &'a AutoChessData,
        tables: Option<&TemplateShopTables>,
        shop_id: &'a str,
        now: i64,
    ) -> RuleResult<Self> {
        if data.shared.field_str("permShopId") == Some(shop_id) {
            let shop = tables
                .and_then(|tables| tables.preview_goods(shop_id, now))
                .ok_or_else(|| {
                    RuleError::bad_request(format!(
                        "当前内容包没有开放的卫戍常驻商店货单：{shop_id}"
                    ))
                })?;

            return Ok(Self::Permanent(shop));
        }
        let versions = data.versions.as_object().or_internal("卫戍版本目录无效")?;
        let mut selected: Option<((i64, i64, &str), &Value)> = None;
        for (version_id, version) in versions {
            let activity_id = some_or!(version.field_str("activityId"), continue);
            let Some(shop) = data
                .season(activity_id, version_id)
                .and_then(|season| season.get("seasonShop"))
            else {
                continue;
            };
            if shop.field_str("shopId") != Some(shop_id) {
                continue;
            }
            let start = version.field_i64("startTime").unwrap_or(0);
            let order = (
                start,
                version.field_i64("sortId").unwrap_or(0),
                version_id.as_str(),
            );
            if start <= now
                && selected
                    .as_ref()
                    .is_none_or(|(previous, _)| order > *previous)
            {
                selected = Some((order, shop));
            }
        }
        let (_, shop) = selected.or_bad_request("未知或尚未开放的卫戍商店")?;

        // 客户端 GetCurShop 用 shopId 直接索引 seasonShop。
        Ok(Self::Season {
            shop,
            path: [ROOT, "shop", "seasonShop", shop_id],
        })
    }

    pub(super) fn goods(&self) -> &Value {
        match self {
            Self::Permanent(shop) => shop,
            Self::Season { shop, .. } => shop,
        }
    }

    pub(super) fn path(&self) -> &[&str] {
        match self {
            Self::Permanent(_) => &PERMANENT_STATE,
            Self::Season { path, .. } => path,
        }
    }

    pub(super) fn permanent(&self) -> bool {
        matches!(self, Self::Permanent(_))
    }

    pub(super) fn next_opening(&self, now: i64) -> i64 {
        self.goods()
            .field_object("shopGroup")
            .into_iter()
            .flat_map(|groups| groups.values())
            .filter_map(|group| group.field_i64("startTime"))
            .filter(|start| *start > now)
            .min()
            .unwrap_or(-1)
    }
}

pub(super) fn active_season_shop(data: &AutoChessData, now: i64) -> Option<&Value> {
    let (activity_id, version_id) = data.active_version(now)?;
    data.season(activity_id, version_id)?.get("seasonShop")
}

pub(super) fn find_good<'a>(
    shop: &'a Value,
    good_id: &str,
) -> RuleResult<(&'a str, &'a Value, &'a Value)> {
    let groups = shop
        .field_object("shopGroup")
        .or_internal("卫戍商店分组目录缺失")?;
    let mut found = None;
    for (group_id, group) in groups {
        if let Some(good) = group.get("shopGood").and_then(|goods| goods.get(good_id)) {
            RuleError::internal_if(found.is_some(), "卫戍商店商品编号重复")?;
            found = Some((group_id.as_str(), group, good));
        }
    }
    found.or_bad_request("未知卫戍商店商品")
}

pub(super) fn check_group(
    package: &Package,
    entry: &Ledger,
    shop: &Value,
    group_id: &str,
    now: i64,
) -> RuleResult {
    let group = &shop["shopGroup"][group_id];
    check_window(group, now)?;
    let Some(previous) = group.field_str("preGroup").filter(|id| !id.is_empty()) else {
        return Ok(());
    };
    let group = shop
        .get("shopGroup")
        .and_then(|groups| groups.get(previous))
        .or_internal("卫戍商店前置分组缺失")?;
    let goods = group
        .field_object("shopGood")
        .or_internal("卫戍商店前置商品缺失")?;
    for (id, good) in goods {
        let complete = if enum_name(package, good.get("goodType"), GOOD_TYPE)? == "PROGRESS" {
            let progress_id = required_string(good, "progressGoodId")?;
            let tiers = group
                .get("progressGoods")
                .and_then(|tiers| tiers.get(progress_id))
                .and_then(Value::as_array)
                .or_internal("卫戍商店前置阶梯缺失")?;
            let last = tiers
                .iter()
                .filter_map(|tier| tier.field_i64("order"))
                .max()
                .or_internal("卫戍商店前置阶梯为空")?;
            let (order, consumed) = entry.progress_state(progress_id)?;
            order == last && consumed == 1
        } else {
            let limit = good
                .field_i64("availCount")
                .or_internal("卫戍商店前置限购缺失")?;
            limit <= 0 || entry.bought_count(id) >= limit
        };
        RuleError::reject_if(!complete, "卫戍商店前置分组尚未兑换完毕")?;
    }
    Ok(())
}

pub(super) fn check_window(value: &Value, now: i64) -> RuleResult {
    if value
        .field_i64("startTime")
        .is_some_and(|start| start > now)
        || value
            .field_i64("endTime")
            .is_some_and(|end| end > 0 && now >= end)
    {
        return Err(RuleError::bad_request("卫戍商店或分组尚未开放或已结束"));
    }
    Ok(())
}
