use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, resources::Release};
use dtnext_manage::CatalogEntry;
use dtnext_rules::{GachaTables, GACHA_TABLE};
use serde_json::{Value, json};

use super::{entry, positive_time};

fn manifest_assets(release: Option<&Release>) -> Result<Option<BTreeSet<String>>> {
    let Some(release) = release else {
        return Ok(None);
    };
    let Some(digest) = release.manifest.files.get("hot_update_list.json") else {
        return Ok(None);
    };
    let bytes = std::fs::read(release.root.join("hot_update_list.json"))?;
    ensure!(
        dtnext_data::resources::sha256(&bytes) == *digest,
        "卡池资源清单校验失败"
    );
    let index: Value = dtnext_json::from_slice(&bytes)?;
    let res = release
        .manifest
        .res_version
        .as_deref()
        .context("发行缺少资源版本")?;
    ensure!(
        index["versionId"].as_str() == Some(res),
        "卡池图片索引与内容包不属于同一版资源"
    );
    let bundles = index["abInfos"]
        .as_array()
        .context("卡池图片清单缺少 abInfos")?;
    let mut names = BTreeSet::new();
    for item in bundles {
        let name = item["name"].as_str().context("资源清单的条目缺少名称")?;
        if name.starts_with("ui/gacha/") {
            names.insert(name.to_owned());
        }
    }
    Ok(Some(names))
}

fn bundle_stem(name: &str) -> Option<&str> {
    let file = name.strip_prefix("ui/gacha/")?.strip_suffix(".ab")?;
    let (stem, hex) = file.rsplit_once('.')?;
    if hex.len() != 6 || !hex.bytes().all(|ch| ch.is_ascii_hexdigit()) {
        return None;
    }
    if !stem.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
        return None;
    }
    Some(stem)
}

fn pool_shaped(stem: &str) -> bool {
    let mut parts = stem.rsplitn(4, '_');
    (0..3).all(|_| {
        parts
            .next()
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|v| v.is_ascii_digit()))
    }) && parts
        .next()
        .is_some_and(|family| !family.is_empty() && family.bytes().any(|c| c.is_ascii_alphabetic()))
}

fn native_images(package: &Package) -> BTreeMap<String, Vec<Value>> {
    let mut images = BTreeMap::<String, Vec<Value>>::new();
    if let Some(root) = package.root(GACHA_TABLE) {
        for row in root.records("Carousel") {
            let (Some(pool), Some(sprite)) =
                (row.nonempty_str("PoolId"), row.nonempty_str("SpriteId"))
            else {
                continue;
            };
            images.entry(pool.to_owned()).or_default().push(json!({
                "spriteId":sprite, "index":row.i64("Index"),
                "startsAt":positive_time(&row,"StartTime"), "endsAt":positive_time(&row,"EndTime"),
            }));
        }
    }
    images
}

pub(super) fn build(
    package: &Package,
    release: Option<&Release>,
    rules: &GachaTables,
) -> Result<(Vec<CatalogEntry>, Value)> {
    // A standalone runtime package can coexist with an unrelated release used for asset distribution.
    let release = release.filter(|r| {
        package
            .release
            .as_ref()
            .is_some_and(|identity| identity.release_id == r.id)
    });
    let assets = manifest_assets(release)?;
    let mut images = native_images(package);
    let mut rows = Vec::new();
    let mut ids = BTreeMap::new();
    let mut resolution_counts = BTreeMap::<String, BTreeMap<String, usize>>::new();
    for container in GachaTables::POOL_TABLES {
        for (id, row) in package.records(GACHA_TABLE, container) {
            let Some(pool_id) = row.nonempty_str("GachaPoolId") else {
                continue;
            };
            ensure!(pool_id == id, "卡池表索引与卡池 ID 不一致：{id}");
            let pool = rules.pool(id).with_context(|| format!("卡池 {id} 的规则类型无效"))?;
            let diagnostics = rules.pool_diagnostics(pool, &row);
            *resolution_counts
                .entry(pool.rule_type.clone())
                .or_default()
                .entry(diagnostics.resolution.to_owned())
                .or_default() += 1;
            let mut item = entry(id.to_owned(), row.str("GachaPoolName"), pool.rule_type.clone());
            item.starts_at = positive_time(&row, "OpenTime");
            item.ends_at = positive_time(&row, "EndTime");
            let carousels = images.remove(id).unwrap_or_default();
            item.pool_data = Some(json!({
                "table":container, "summary":row.nonempty_str("GachaPoolSummary"),
                "nativeIndex":row.i64("GachaIndex"), "guaranteeName":row.nonempty_str("GuaranteeName"),
                "guarantee5Count":row.i64("Guarantee5Count"), "guarantee5Avail":row.i64("Guarantee5Avail"),
                "newbeeDraws":row.i64("GachaTimes"), "newbeePrice":row.i64("GachaPrice"),
                "knownMain6":(!pool.main_6_rarity_char_id.is_empty()).then_some(&pool.main_6_rarity_char_id),
                "knownSecondary6":(!pool.sub_6_rarity_char_id.is_empty()).then_some(&pool.sub_6_rarity_char_id),
                "carousels":carousels, "bundles":[],
                "nativeDetailStatus": if diagnostics.validated {"validated"} else {"incomplete"},
                "resolution":diagnostics.resolution, "missing":diagnostics.missing,
                "nativeFields":diagnostics.native_fields,
            }));
            ensure!(
                ids.insert(id.to_ascii_lowercase(), rows.len()).is_none(),
                "同版卡池 ID 重复：{id}"
            );
            rows.push(item);
        }
    }
    let mut unmatched = Vec::new();
    let mut generic = Vec::new();
    for name in assets.iter().flatten() {
        let stem = bundle_stem(name);
        if let Some(&i) = stem.and_then(|id| ids.get(&id.to_ascii_lowercase())) {
            rows[i].pool_data.as_mut().unwrap()["bundles"]
                .as_array_mut()
                .unwrap()
                .push(json!(name));
        } else if stem.is_some_and(pool_shaped) {
            unmatched.push(name);
        } else {
            generic.push(name);
        }
    }
    rows.sort_unstable_by(|a, b| b.starts_at.cmp(&a.starts_at).then_with(|| a.id.cmp(&b.id)));
    let summary = json!({
        "resourceVersion":release.and_then(|r|r.manifest.res_version.as_deref()),
        "releaseId":release.map(|r|r.id.as_str()),
        "bundleIndexAvailable":assets.is_some(), "unmatchedPoolBundles":unmatched,
        "unmatchedCarousels":images, "otherGachaBundles":generic,
        "detailCountsByRuleAndResolution":resolution_counts,
    });
    Ok((rows, summary))
}
