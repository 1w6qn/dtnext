//! Use the same installed release for the catalogue and its AVG labels.
//! Only the decoding schema comes from the tool's resource directory.
use std::collections::BTreeMap;

use dtnext_data::{Record, Schema, fbo};
use serde_json::json;

pub(super) type Titles = BTreeMap<String, Option<String>>;

#[derive(Default)]
pub(super) struct Review {
    script: Option<Vec<u8>>,
    ambiguous: bool,
}

impl Review {
    pub(super) fn observe(&mut self, asset: &mut dtnext_unityfs::TextAsset) -> bool {
        if !asset.name.is_ascii()
            || crate::tables::canonical_table(&asset.name) != Some("story_review_table")
        {
            return false;
        }
        match &self.script {
            None => self.script = Some(std::mem::take(&mut asset.script)),
            Some(previous) if previous != &asset.script => self.ambiguous = true,
            _ => {}
        }
        true
    }

    pub(super) fn titles(&self) -> Titles {
        if self.ambiguous {
            return Titles::new();
        }
        self.script.as_deref().and_then(titles).unwrap_or_default()
    }
}

fn titles(script: &[u8]) -> Option<Titles> {
    // The signed TextAsset payload is the one consumed by package::build.
    let bytes = script.get(128..)?;
    let root = fbo::root_table(bytes)?;
    let raw = std::fs::read("data/schemas/story_review_table.json").ok()?;
    let mut definition: serde_json::Value = dtnext_json::from_slice(&raw).ok()?;
    let classes = definition.get_mut("tables")?.as_object_mut()?;
    for class in classes.values_mut() {
        for field in class.as_array_mut()? {
            field["ty"] = field.get("type")?.clone();
        }
    }
    let schema =
        Schema::from_bytes(&serde_json::to_vec(&json!({"version":1, "classes":classes})).ok()?)
            .ok()?;
    let class = schema.class(definition.get("root")?.as_str()?)?;
    let review = Record::new(bytes, root, class, &schema)?;
    let mut titles = Titles::new();
    for entry in review.records("StoryReviews") {
        let group = entry.table("Value")?;
        let chapter = group.str("Name").unwrap_or_default().trim();
        for row in group.records("InfoUnlockDatas") {
            let Some(id) = row
                .str("StoryTxt")
                .and_then(|path| path.rsplit('/').next())
                .filter(|id| super::valid_id(id))
            else {
                continue;
            };
            let mut parts = Vec::new();
            for label in [
                Some(chapter),
                row.str("StoryCode"),
                row.str("StoryName"),
                row.str("AvgTag"),
            ]
            .into_iter()
            .flatten()
            .map(str::trim)
            {
                if !label.is_empty() && !parts.contains(&label) {
                    parts.push(label);
                }
            }
            // TextAsset names are basenames. Distinct references to the same basename
            // cannot establish a unique chapter, even if one happens to be listed first.
            titles
                .entry(id.to_ascii_lowercase())
                .and_modify(|label| *label = None)
                .or_insert_with(|| (!parts.is_empty()).then(|| parts.join(" · ")));
        }
    }
    Some(titles)
}
