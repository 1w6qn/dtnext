use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use dtnext_data::{Package, resources::Release};
use dtnext_manage::CatalogEntry;
use dtnext_rules::GachaTables;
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
    if let Some(root) = package.root_record("gacha_table", "clz_Torappu_GachaData") {
        for row in root.records("Carousel") {
            let (Some(pool), Some(sprite)) =
                (row.nonempty_str("PoolId"), row.nonempty_str("SpriteId"))
            else {
                continue;
            };
            images.entry(pool.to_owned()).or_default().push(json!({
                "spriteId":sprite, "index":row.i64_or_zero("Index"),
                "startsAt":positive_time(&row,"StartTime"), "endsAt":positive_time(&row,"EndTime"),
            }));
        }
    }
    images
}

// Missing evidence is reported independently of native fields we do have. In particular, a
// selectable list, a guaranteed target or a pity name is not a full weighted draw population.
fn unresolved(rule: &str) -> Vec<&'static str> {
    let mut fields = vec!["datedFullRosters", "tierRatesAndPityApplicability"];
    match rule {
        "CLASSIC" | "CLASSIC_DOUBLE" => fields.push("datedFeaturedRatesAndGuarantees"),
        "ATTAIN" | "CLASSIC_ATTAIN" => fields.push("nonGuaranteedDrawWeights"),
        "FESCLASSIC" | "SPECIAL" | "BACKFLOW" => fields.push("nonSelectedRostersAndWeights"),
        "LIMITED" => fields.extend([
            "featuredRateSplit",
            "additionalLimitedWeights",
            "datedGuarantees",
        ]),
        "LINKAGE" => fields.extend(["featuredMembersAndRates", "datedTargetAndGuarantees"]),
        "GACHAWITHSPECIFIED6" => fields.push("remainingTierAndTicketRules"),
        _ => fields.extend(["featuredMembersAndRates", "datedGuarantees"]),
    }
    fields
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
    for (container, newbee) in [("GachaPoolClient", false), ("NewbeeGachaPoolClient", true)] {
        for id in package.keys("gacha_table", container).unwrap_or_default() {
            let Some(row) = package.record("gacha_table", container, &id) else {
                continue;
            };
            let Some(pool_id) = row.nonempty_str("GachaPoolId") else {
                continue;
            };
            ensure!(pool_id == id, "卡池表索引与卡池 ID 不一致：{id}");
            let rule = if newbee {
                "NEWBEE".to_owned()
            } else {
                let code = row.i64_or_zero("GachaRuleType");
                package
                    .enum_name(dtnext_data::enums::GACHA_RULE_TYPE, code)
                    .map(str::to_owned)
                    .unwrap_or_else(|| code.to_string())
            };
            let valid = rules.detail(&id).is_some();
            let published = rules.uses_published_rules(&id);
            let text = row.nonempty_str("GachaPoolDetail").map(str::trim);
            let resolution = match (valid, published, text) {
                (true, true, _) => "edition-and-public-rules",
                (true, false, _) => "native-text",
                (false, _, None | Some("")) => "absent-text",
                (false, _, Some("-")) => "placeholder-text",
                (false, _, _) => "unvalidated-text",
            };
            *resolution_counts
                .entry(rule.clone())
                .or_default()
                .entry(resolution.to_owned())
                .or_default() += 1;
            let evidence = rules.native_evidence(package, &id);
            let checked = rules.partial_published_rules(&id);
            let missing = if valid {
                Vec::new()
            } else if checked
                .as_ref()
                .is_some_and(|v| v.get("perAvailList").is_some())
            {
                vec!["datedFeaturedGroupShares"]
            } else {
                unresolved(&rule)
            };
            let mut item = entry(id.clone(), row.str("GachaPoolName"), rule);
            item.starts_at = positive_time(&row, "OpenTime");
            item.ends_at = positive_time(&row, "EndTime");
            let carousels = images.remove(&id).unwrap_or_default();
            item.pool_data = Some(json!({
                "table":container, "summary":row.nonempty_str("GachaPoolSummary"),
                "nativeIndex":row.i64_or_zero("GachaIndex"), "guaranteeName":row.nonempty_str("GuaranteeName"),
                "guarantee5Count":row.i64("Guarantee5Count"), "guarantee5Avail":row.i64("Guarantee5Avail"),
                "newbeeDraws":row.i64("GachaTimes"), "newbeePrice":row.i64("GachaPrice"),
                "knownMain6":rules.pool(&id).and_then(|p| (!p.main_6_rarity_char_id.is_empty()).then_some(&p.main_6_rarity_char_id)),
                "knownSecondary6":rules.pool(&id).and_then(|p| (!p.sub_6_rarity_char_id.is_empty()).then_some(&p.sub_6_rarity_char_id)),
                "carousels":carousels, "bundles":[],
                "nativeDetailStatus": if valid {"validated"} else {"incomplete"},
                "resolution":resolution, "missing":missing, "nativeFields":evidence, "partialRules":checked,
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
