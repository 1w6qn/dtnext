use super::details::{GachaKind, random_info};
use super::*;

pub(super) struct WeightedPool {
    pub(super) items: Vec<(RewardBundle, u64)>,
    total: u64,
}

pub(super) fn observed_material_pool(pkg: &Package, id: &str) -> Option<WeightedPool> {
    if item_type_name(pkg, id).as_deref() != Some("VOUCHER_MGACHA") {
        return None;
    }
    let rows = crate::battle::drop_patterns::mode_pool(pkg, "voucher.singleMaterial", id)?;
    let mut items = Vec::with_capacity(rows.len());
    let mut ids = std::collections::BTreeSet::new();
    for (weight, item, qty) in rows {
        let item = item.as_ref()?;
        let ty = reward_type_name(pkg, item)?;
        if *qty != 1 || ty != "MATERIAL" || !ids.insert(item.as_str()) {
            return None;
        }
        items.push((RewardBundle::new(item.clone(), *qty, ty), *weight));
    }
    WeightedPool::new(items)
}

pub(super) fn redemption_pool(
    package: &Package,
    table: Option<&VoucherTable>,
    id: &str,
    kind: GachaKind,
    now: i64,
) -> RuleResult<Option<WeightedPool>> {
    const MISSING_RULES: &str = "当前发行缺少此凭证已核实的完整抽取规则，暂不能使用。未扣除凭证。";
    let observed = || {
        (kind == GachaKind::Material)
            .then(|| observed_material_pool(package, id))
            .flatten()
    };
    let native = || (kind == GachaKind::Material)
        .then(|| material_gacha::fallback_pool(package, id))
        .flatten();
    let Some(info) = random_info(package, table, id, kind) else {
        if let Some(pool) = observed().or_else(native) {
            // An empirical observation window is not an item expiry. Existing instance expiry and stock
            // are always checked in redeem_voucher. Never ignore an explicit item/voucher restriction.
            if package.contains_key(ITEM_TABLE, "ItemTimeLimit", id).or_bad_request(MISSING_RULES)? {
                return Err(RuleError::bad_request(MISSING_RULES));
            }
            if let Some(row) = table.and_then(|t| t.raw.get(id)) {
                let limit = row
                    .get("validTimeInfo")
                    .and_then(explicit_window)
                    .or_bad_request(MISSING_RULES)?;
                if !in_time(limit.0, limit.1, now) {
                    return Ok(None);
                }
                if row.get("materialGacha").is_some() {
                    return Err(RuleError::bad_request(MISSING_RULES));
                }
            }
            return Ok(Some(pool));
        }
        return if item_type_name(package, id).as_deref() == Some(kind.item_type()) {
            Err(RuleError::bad_request(MISSING_RULES))
        } else {
            Ok(None)
        };
    };
    let (start, end) = info
        .field_i64("startTime")
        .zip(info.field_i64("endTime"))
        .or_bad_request(MISSING_RULES)?;
    if !in_time(start, end, now) {
        return Ok(None);
    }
    if let Some(pool) = weighted_pool(package, info, kind) {
        return Ok(Some(pool));
    }
    let pool = observed().or_else(native).or_bad_request(MISSING_RULES)?;
    let offered = info.field_array("pool").or_bad_request(MISSING_RULES)?;
    if info.field_i64("pickNum") != Some(1)
        || offered.len() != pool.items.len()
        || !pool.items.iter().all(|(candidate, _)| {
            offered.iter().any(|row| {
                row.field_str("itemId") == Some(candidate.id.as_str())
                    && row.field_i64("itemNum") == Some(candidate.count)
                    && row.field_str("itemType") == Some(candidate.item_type.as_str())
            })
        })
    {
        return Err(RuleError::bad_request(MISSING_RULES));
    }
    Ok(Some(pool))
}

/// 只从可兑换配置读正权重。发布内的独立预览数据不会参与兑换。
fn weighted_pool(package: &Package, info: &Value, kind: GachaKind) -> Option<WeightedPool> {
    let char_pool = kind == GachaKind::Character;
    if info.get("pickNum")?.as_i64()? != 1 {
        return None;
    }
    if char_pool {
        if info.get("hasSecurity")?.as_bool()? {
            return None;
        }
        if !matches!(
            info.get("voucherType")?.as_str()?,
            "PickUpVoucherWith6" | "PickUpVoucherWith56" | "AdvancedVoucher"
        ) {
            return None;
        }
    }
    let list = info.get("pool")?.as_array()?;
    if list.len() > MAX_VOUCHER_BATCH as usize {
        return None;
    }
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in list {
        let id = row
            .get(if char_pool { "charId" } else { "itemId" })?
            .as_str()?;
        let count = if char_pool {
            1
        } else {
            row.get("itemNum")?.as_i64()?
        };
        let ty = reward_type_name(package, id)?;
        if count <= 0 || !seen.insert((id, count)) || (char_pool && ty != "CHAR") {
            return None;
        }
        if !char_pool && row.get("itemType")?.as_str()? != ty {
            return None;
        }
        items.push((RewardBundle::new(id, count, ty), row.get("weight")?.as_u64()?));
    }
    WeightedPool::new(items)
}

impl WeightedPool {
    pub(super) fn new(rows: impl IntoIterator<Item = (RewardBundle, u64)>) -> Option<Self> {
        let mut total = 0u64;
        let mut items = Vec::new();
        for (item, weight) in rows {
            total = total.checked_add(weight)?;
            if weight == 0 || total > i64::MAX as u64 {
                return None;
            }
            items.push((item, total));
        }
        (!items.is_empty()).then_some(Self { items, total })
    }

    pub(super) fn weight(&self, item: &RewardBundle) -> Option<u64> {
        let mut previous = 0;
        for (candidate, end) in &self.items {
            if candidate.id == item.id && candidate.count == item.count && candidate.item_type == item.item_type {
                return Some(*end - previous);
            }
            previous = *end;
        }
        None
    }

    pub(super) fn draw(&self, seed: &mut u64) -> &RewardBundle {
        let value = crate::random::uniform(seed, self.total);
        let index = self.items.partition_point(|(_, end)| *end <= value);
        &self.items[index].0
    }
}
