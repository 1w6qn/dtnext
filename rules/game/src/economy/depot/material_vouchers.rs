use std::collections::{HashMap, HashSet};

use dtnext_data::Package;

use super::{item_type_name, RewardBundle, ITEMS_CONTAINER, ITEM_TABLE};
use dtnext_rules_core::reward::ITEM_TYPE_ENUM;

pub(super) struct MaterialVoucherPools {
    pools: HashMap<String, Vec<RewardBundle>>,
}

impl MaterialVoucherPools {
    pub(super) fn compile(package: &Package) -> Option<Self> {
        let mut candidates: HashMap<String, Vec<(i64, RewardBundle)>> = HashMap::new();
        let mut seen: HashMap<String, HashSet<String>> = HashMap::new();
        for (item_id, row) in package.records(ITEM_TABLE, ITEMS_CONTAINER) {
            let Some(relations) = row.list("VoucherRelateList") else {
                continue;
            };
            let reward_type = row.enum_name("ItemType", ITEM_TYPE_ENUM)?;
            let sort_id = row.i64("SortId")?;
            for relation in relations.records() {
                let voucher_id = relation.nonempty_str("VoucherId")?;
                // VoucherItemType describes the source voucher, not the reward.
                let expected_type = item_type_name(package, voucher_id)?;
                if relation.enum_name("VoucherItemType", ITEM_TYPE_ENUM)? != expected_type {
                    return None;
                }
                if !seen
                    .entry(voucher_id.to_owned())
                    .or_default()
                    .insert(item_id.to_owned())
                {
                    continue;
                }
                candidates.entry(voucher_id.to_owned()).or_default().push((
                    sort_id,
                    RewardBundle::new(item_id, 1, reward_type),
                ));
            }
        }
        let pools = candidates
            .into_iter()
            .map(|(id, mut items)| {
                items.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
                (id, items.into_iter().map(|(_, item)| item).collect())
            })
            .collect();
        Some(Self { pools })
    }

    pub(super) fn items(&self, voucher_id: &str) -> &[RewardBundle] {
        self.pools.get(voucher_id).map_or(&[], Vec::as_slice)
    }
}
