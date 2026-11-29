use dtnext_data::{Package, Record};
use dtnext_manage::{Catalog, CatalogEntry};

pub(crate) fn from_package(package: &Package) -> Catalog {
    let enum_name = |row: &Record<'_>, field: &str, schema: &str| {
        row.i64(field)
            .map(|value| {
                package
                    .enum_name(schema, value)
                    .map_or_else(|| value.to_string(), str::to_owned)
            })
            .unwrap_or_default()
    };
    let mut activities = collect(package, "activity_table", "BasicInfo", |id, row| {
        let mut entry = entry(
            id,
            &row,
            enum_name(&row, "Type", "enum__Torappu_ActivityType"),
        );
        entry.starts_at = positive_time(&row, "StartTime");
        entry.ends_at = positive_time(&row, "EndTime");
        entry.rewards_until = positive_time(&row, "RewardEndTime");
        entry
    });
    let mut pools = collect(package, "gacha_table", "GachaPoolClient", |id, row| {
        let kind = if row.i64("GachaRuleType").unwrap_or_default() == 0 {
            "NORMAL".to_owned()
        } else {
            enum_name(&row, "GachaRuleType", "enum__Torappu_GachaRuleType")
        };
        let mut entry = entry(id, &row, kind);
        entry.name = pool_name(&row);
        entry.starts_at = positive_time(&row, "OpenTime");
        entry.ends_at = positive_time(&row, "EndTime");
        entry
    });
    pools.extend(collect(
        package,
        "gacha_table",
        "NewbeeGachaPoolClient",
        |id, row| {
            let mut entry = entry(id, &row, "NEWBEE".to_owned());
            entry.name = pool_name(&row);
            entry
        },
    ));
    for rows in [&mut activities, &mut pools] {
        rows.sort_unstable_by(|a, b| b.starts_at.cmp(&a.starts_at).then_with(|| a.id.cmp(&b.id)));
    }
    let mut items = collect(package, "item_table", "Items", |id, row| {
        entry(
            id,
            &row,
            enum_name(&row, "ItemType", "enum__Torappu_ItemType"),
        )
    });
    items.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    Catalog {
        content_hash: Some(package.content_hash.clone()),
        activities,
        pools,
        items,
    }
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

fn entry(id: String, row: &Record<'_>, kind: String) -> CatalogEntry {
    CatalogEntry {
        id,
        name: row.str("Name").unwrap_or_default().to_owned(),
        kind,
        starts_at: None,
        ends_at: None,
        rewards_until: None,
    }
}

fn pool_name(row: &Record<'_>) -> String {
    row.str("GachaPoolName").unwrap_or_default().to_owned()
}

fn positive_time(row: &Record<'_>, field: &str) -> Option<i64> {
    row.i64(field).filter(|&ts| ts > 0)
}
