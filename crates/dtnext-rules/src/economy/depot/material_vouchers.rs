use std::collections::{HashMap, HashSet};

use dtnext_data::Package;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use super::{ITEM_TABLE, ITEMS_CONTAINER, VoucherItem, item_type_name, real_type};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CapturedPreviews {
    #[serde(rename = "source")]
    _source: String,
    previews: HashMap<String, CapturedVoucher>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CapturedVoucher {
    voucher_id: String,
    pick_num: i32,
    pic_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start_time: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_time: Option<i64>,
    pool: Vec<CapturedReward>,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CapturedReward {
    item_id: String,
    item_type: String,
    item_num: i32,
    group_id: String,
    sort_id: i32,
}

pub(super) fn captured_preview(package: &Package, id: &str) -> Option<Value> {
    if item_type_name(package, id).as_deref() != Some("VOUCHER_MGACHA") {
        return None;
    }
    let captured = package.cached_projection(|| {
        let bytes = package.rule_data("material-voucher-previews")?;
        match dtnext_json::from_slice::<CapturedPreviews>(bytes) {
            Ok(value) => Some(value),
            Err(error) => {
                tracing::warn!(%error, "invalid material voucher previews");
                None
            }
        }
    });
    let info = captured.as_ref().as_ref()?.previews.get(id)?;
    let mut items = HashSet::new();
    if info.voucher_id != id || info.pick_num != 1 || info.pic_id.is_empty() || info.pool.is_empty()
        || info.pool.iter().any(|row| row.item_num <= 0 || row.group_id.is_empty()
            || row.sort_id <= 0 || !items.insert(&row.item_id)
            || real_type(package, &row.item_id).as_deref() != Some(row.item_type.as_str()))
    {
        return None;
    }
    serde_json::to_value(info).ok()
}

pub(super) struct MaterialVoucherPools {
    pools: HashMap<String, Vec<VoucherItem>>,
}

impl MaterialVoucherPools {
    pub(super) fn compile(package: &Package) -> Self {
        let mut candidates: HashMap<String, Vec<(i64, VoucherItem)>> = HashMap::new();
        let mut seen: HashMap<String, HashSet<String>> = HashMap::new();
        for item_id in package.keys(ITEM_TABLE, ITEMS_CONTAINER).unwrap_or_default() {
            let Some(row) = package.record(ITEM_TABLE, ITEMS_CONTAINER, &item_id) else {
                continue;
            };
            let Some(relations) = row.list("VoucherRelateList") else {
                continue;
            };
            let Some(reward_type) = real_type(package, &item_id) else {
                continue;
            };
            for relation in relations.records() {
                let (Some(voucher_id), Some(voucher_type)) = (
                    relation.str("VoucherId"),
                    relation.i64("VoucherItemType"),
                ) else {
                    continue;
                };
                // VoucherItemType describes the source voucher, not the reward.
                let Some(expected_type) = item_type_name(package, voucher_id) else {
                    continue;
                };
                if package.enum_name(ITEM_TYPE_ENUM, voucher_type)
                    != Some(expected_type.as_str())
                    || !seen.entry(voucher_id.to_owned()).or_default().insert(item_id.clone())
                {
                    continue;
                }
                candidates.entry(voucher_id.to_owned()).or_default().push((
                    row.i64("SortId").unwrap_or(i64::MAX),
                    VoucherItem {
                        id: item_id.clone(),
                        count: 1,
                        ty: reward_type.clone(),
                    },
                ));
            }
        }
        let pools = candidates.into_iter().map(|(id, mut items)| {
            items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
            (id, items.into_iter().map(|(_, item)| item).collect())
        }).collect();
        Self { pools }
    }

    pub(super) fn items(&self, voucher_id: &str) -> &[VoucherItem] {
        self.pools.get(voucher_id).map_or(&[], Vec::as_slice)
    }
}