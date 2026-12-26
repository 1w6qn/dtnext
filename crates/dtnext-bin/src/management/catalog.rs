mod pools;

use dtnext_data::{Package, Record};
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

pub(crate) fn export_pools(
    package: &Package,
    release: Option<&dtnext_data::resources::Release>,
) -> anyhow::Result<()> {
    let rules = dtnext_rules::GachaTables::native(package)?;
    let (entries, images) = pools::build(package, release, &rules)?;
    let details: serde_json::Map<_, _> = entries
        .iter()
        .filter_map(|row| {
            rules
                .detail(&row.id)
                .map(|detail| (row.id.clone(), detail.clone()))
        })
        .collect();
    println!(
        "{}",
        json!({"formatVersion":1,"contentHash":package.content_hash,"imageIndex":images,
        "entries":entries, "details":details})
    );
    Ok(())
}

pub(crate) fn from_package(
    package: &Package,
    release: Option<&dtnext_data::resources::Release>,
) -> anyhow::Result<Catalog> {
    let enum_name = |code: i64, schema: &str| {
        package.enum_name(schema, code).map_or_else(|| code.to_string(), str::to_owned)
    };
    let mut activities = collect(package, "activity_table", "BasicInfo", |id, row| {
        let kind = row.i64("Type")
            .map(|code| enum_name(code, dtnext_data::enums::ACTIVITY_TYPE))
            .unwrap_or_default();
        let mut activity = entry(id, row.str("Name"), kind);
        activity.starts_at = positive_time(&row, "StartTime");
        activity.ends_at = positive_time(&row, "EndTime");
        activity.rewards_until = positive_time(&row, "RewardEndTime");
        activity
    });
    let native_rules = dtnext_rules::GachaTables::native(package)?;
    let (pools, image_index) = pools::build(package, release, &native_rules)?;
    activities.sort_unstable_by(|a, b| b.starts_at.cmp(&a.starts_at).then_with(|| a.id.cmp(&b.id)));
    let mut items = collect(package, "item_table", "Items", |id, row| {
        let kind = row.i64("ItemType")
            .map(|code| enum_name(code, dtnext_data::enums::ITEM_TYPE))
            .unwrap_or_default();
        entry(id, row.str("Name"), kind)
    });
    items.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    Ok(Catalog {
        pool_image_index: Some(image_index),
        content_hash: Some(package.content_hash.clone()),
        activities,
        pools,
        items,
    })
}

fn collect(
    package: &Package,
    table: &str,
    field: &str,
    make: impl Fn(String, Record<'_>) -> CatalogEntry,
) -> Vec<CatalogEntry> {
    package
        .keys(table, field)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|id| {
            let row = package.record(table, field, &id)?;
            Some(make(id, row))
        })
        .collect()
}

fn entry(id: String, name: Option<&str>, kind: String) -> CatalogEntry {
    CatalogEntry {
        id,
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
