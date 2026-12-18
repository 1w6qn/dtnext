use std::collections::{HashMap, HashSet};

use dtnext_data::Package;

use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
use super::{ITEM_TABLE, ITEMS_CONTAINER, VoucherItem, item_type_name, real_type};

/// Economic interpretation of VoucherRelateList, built once per immutable package.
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
            for index in 0..relations.len() {
                let Some(relation) = relations.table(index) else {
                    continue;
                };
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