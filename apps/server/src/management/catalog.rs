mod pools;

use std::collections::BTreeMap;

use dtnext_data::{enums, resources::Release, Package, Record};
use dtnext_manage::{Catalog, CatalogEntry};
use serde_json::{json, Value};

/// 仅从已加载的包取摘要，不扫描资源目录，也不暴露来源路径或规则正文。
pub(crate) fn runtime_resources(package: &Package, custom_gameplay_inputs: bool) -> Value {
    let custom_content = package.custom_content_summary()
        .map(|(sha256, rows)| json!({ "sha256": sha256, "rows": rows }));
    json!({
        "contentHash": package.content_hash,
        "packageRelease": package.release,
        "customContent": custom_content,
        "gameplay": {
            "source": if custom_gameplay_inputs || custom_content.is_some() { "custom" } else { "originalPackage" },
            "battlePolicy": dtnext_rules::battle::battle_policy_diagnostics(package),
            "newcomerResources": dtnext_rules::open_server::v3::diagnostic_resource_config(package)
                .map(|(stage, days)| json!({ "unlockStage": stage, "days": days })),
            "continuousBattle": dtnext_rules::battle::continuous::batch_policy_diagnostics(package),
            "creditCarryover": dtnext_rules::credit_shop::diagnostic_credit_limit(package)
                .map(|limit| json!({ "tableLimit": limit, "enforced": true })),
        },
    })
}

pub(crate) fn export_pools(package: &Package, release: Option<&Release>) -> anyhow::Result<()> {
    let rules = dtnext_rules::GachaTables::native(package)?;
    let (entries, images) = pools::build(package, release, &rules)?;
    let details: BTreeMap<_, _> = entries
        .iter()
        .filter_map(|row| rules.detail(&row.id).map(|detail| (row.id.as_str(), detail)))
        .collect();
    println!(
        "{}",
        json!({
            "formatVersion": 1,
            "contentHash": package.content_hash,
            "imageIndex": images,
            "entries": entries,
            "details": details,
        })
    );
    Ok(())
}

pub(crate) fn from_package(
    package: &Package,
    release: Option<&Release>,
) -> anyhow::Result<Catalog> {
    let named_entry = |id: &str, row: Record<'_>, field: &str, schema: &str| {
        let kind = row
            .i64(field)
            .map(|code| {
                package
                    .enum_name(schema, code)
                    .map_or_else(|| code.to_string(), str::to_owned)
            })
            .unwrap_or_default();
        entry(id, row.str("Name"), kind)
    };
    let mut activities: Vec<_> = package
        .records("activity_table", "BasicInfo")
        .map(|(id, row)| {
            let mut activity = named_entry(id, row, "Type", enums::ACTIVITY_TYPE);
            activity.starts_at = positive_time(&row, "StartTime");
            activity.ends_at = positive_time(&row, "EndTime");
            activity.rewards_until = positive_time(&row, "RewardEndTime");
            activity
        })
        .collect();
    sort_by_start(&mut activities);

    let mut items: Vec<_> = package
        .records("item_table", "Items")
        .map(|(id, row)| named_entry(id, row, "ItemType", enums::ITEM_TYPE))
        .collect();
    items.sort_unstable_by(|a, b| a.id.cmp(&b.id));

    let native_rules = dtnext_rules::GachaTables::native(package)?;
    let (pools, image_index) = pools::build(package, release, &native_rules)?;
    Ok(Catalog {
        pool_image_index: Some(image_index),
        content_hash: Some(package.content_hash.clone()),
        activities,
        pools,
        items,
    })
}

fn sort_by_start(rows: &mut [CatalogEntry]) {
    rows.sort_unstable_by(|a, b| b.starts_at.cmp(&a.starts_at).then_with(|| a.id.cmp(&b.id)));
}

fn entry(id: &str, name: Option<&str>, kind: String) -> CatalogEntry {
    CatalogEntry {
        id: id.to_owned(),
        name: name.unwrap_or_default().to_owned(),
        kind,
        starts_at: None,
        ends_at: None,
        rewards_until: None,
        pool_data: None,
    }
}

fn positive_time(row: &Record<'_>, field: &str) -> Option<i64> {
    row.i64(field).filter(|&ts| ts > 0)
}
