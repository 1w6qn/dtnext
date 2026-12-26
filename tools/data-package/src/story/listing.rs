use super::{
    catalogue,
    inventory::Inventory,
    print_json,
    text::{header_title, story_text},
};
use anyhow::Result;
use dtnext_data::resources::sha256;
use serde::Serialize;
use serde_json::json;
use std::{collections::BTreeMap, path::Path};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Story<'a> {
    id: String,
    title: String,
    sha256: String,
    category: Option<&'static str>,
    category_source: Option<&'static str>,
    bundle: &'a str,
    bytes: usize,
}

pub(super) fn list(game_dir: &Path, package: Option<&Path>, search: Option<String>) -> Result<()> {
    let inventory = Inventory::open(game_dir)?;
    let query = search.unwrap_or_default().trim().to_ascii_lowercase();
    let mut stories = BTreeMap::new();
    let mut review = catalogue::Review::default();
    let mut unreadable_bundles = 0;
    for (name, bundle) in inventory.ordered() {
        match inventory.assets(bundle) {
            Ok(assets) => {
                for mut asset in assets {
                    if review.observe(&mut asset) {
                        continue;
                    }
                    let Some((id, text)) = story_text(asset) else {
                        continue;
                    };
                    stories
                        .entry((id, sha256(text.as_bytes())))
                        .or_insert_with(|| {
                            (name, text.len(), header_title(&text).map(str::to_owned))
                        });
                }
            }
            Err(_) => unreadable_bundles += 1,
        }
    }
    inventory.verify_manifest()?;
    let entries = review.entries(package)?;
    let mut counts = BTreeMap::new();
    for (id, _) in stories.keys() {
        *counts.entry(id.to_ascii_lowercase()).or_insert(0) += 1;
    }
    let stories: Vec<_> = stories
        .into_iter()
        .filter_map(|((id, hash), (bundle, bytes, header))| {
            let key = id.to_ascii_lowercase();
            let duplicates = counts[&key] > 1;
            let entry = if duplicates {
                None
            } else {
                entries.get(&key).and_then(Option::as_ref)
            };
            let mut title = entry
                .and_then(|row| row.title.clone())
                .or(header)
                .unwrap_or_else(|| id.clone());
            if duplicates {
                title.push_str(&format!(" · {}", &hash[..8]));
            }
            let category = entry.and_then(|row| row.category);
            (key.contains(&query)
                || title.to_ascii_lowercase().contains(&query)
                || category.is_some_and(|label| label.contains(&query)))
            .then_some(Story {
                id,
                title,
                sha256: hash,
                category,
                category_source: category.map(|_| "storyReview"),
                bundle,
                bytes,
            })
        })
        .collect();

    print_json(&json!({
        "versionId":inventory.version_id,
        "stories":stories,
        "sourceId":inventory.source_id(),
        "missingBundles":inventory.missing_bundles,
        "unreadableBundles":unreadable_bundles
    }))
}
