//! 标题与分类取自同一安装版本；工具目录只提供字段和枚举定义。
use std::collections::BTreeMap;

use anyhow::{Context, Result};
use dtnext_data::{Record, Schema, fbo};

use crate::tables::{TableSchema, canonical_table};

pub(super) struct Entry {
    pub(super) title: Option<String>,
    pub(super) category: Option<&'static str>,
}

type Entries = BTreeMap<String, Option<Entry>>;

#[derive(Default)]
pub(super) enum Review {
    #[default]
    Missing,
    Unique(Vec<u8>),
    Ambiguous,
}

impl Review {
    pub(super) fn observe(&mut self, asset: &mut dtnext_unityfs::TextAsset) -> bool {
        if canonical_table(&asset.name) != Some("story_review_table") {
            return false;
        }
        match self {
            Self::Missing => *self = Self::Unique(std::mem::take(&mut asset.script)),
            Self::Unique(previous) if *previous != asset.script => *self = Self::Ambiguous,
            _ => {}
        }
        true
    }

    pub(super) fn entries(&self) -> Entries {
        let Self::Unique(script) = self else { return Entries::new() };
        entries(script).unwrap_or_else(|error| {
            dtnext_log::diagnostic!("剧情回顾表不可用，沿用脚本标题和文件名分类：{error:#}");
            Entries::new()
        })
    }
}

fn entries(script: &[u8]) -> Result<Entries> {
    let bytes = script.get(128..).context("剧情回顾表缺少正文")?;
    let root = fbo::root_table(bytes).context("剧情回顾表根偏移无效")?;
    let path = "data/schemas/story_review_table.json";
    let raw = std::fs::read(path).with_context(|| format!("read {path}"))?;
    let definition: TableSchema = dtnext_json::from_slice(&raw)?;
    let schema = Schema::from_classes(definition.tables)?;
    let class = schema.class(&definition.root).context("缺少剧情回顾表根类型")?;
    let review = Record::new(bytes, root, class, &schema).context("剧情回顾表根记录无效")?;
    let entry_types = definition.enums.get("enum__Torappu_StoryReviewEntryType");
    let mut entries = Entries::new();
    for entry in review.records("StoryReviews") {
        let group = entry.table("Value").context("缺少剧情回顾分组")?;
        let chapter = group.str("Name");
        let code = group.i64_or_zero("EntryType");
        let kind = entry_types.and_then(|types| {
            types.iter().find_map(|(name, &value)| (value == code).then_some(name.as_str()))
        });
        for row in group.records("InfoUnlockDatas") {
            let Some(path) = row.str("StoryTxt") else { continue };
            let Some(id) = path.rsplit('/').next().filter(|id| super::valid_id(id)) else { continue };
            let category = match kind {
                Some("MAINLINE") => Some("主线"),
                Some("ACTIVITY" | "MINI_ACTIVITY") => Some("活动"),
                Some("NONE") if path.strip_prefix("obt/memory/") == Some(id) => Some("回顾与密录"),
                _ => None,
            };
            let mut parts = Vec::new();
            for label in [
                chapter,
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
            // 脚本名没有目录，多个回顾行引用同名文件时不能认领其标题或分类。
            entries
                .entry(id.to_ascii_lowercase())
                .and_modify(|entry| *entry = None)
                .or_insert_with(|| Some(Entry {
                    title: (!parts.is_empty()).then(|| parts.join(" · ")),
                    category,
                }));
        }
    }
    Ok(entries)
}
