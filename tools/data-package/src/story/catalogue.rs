//! 标题取自同一安装版本，工具目录只提供解码所需的字段定义。
use std::collections::BTreeMap;

use anyhow::{Context, Result};
use dtnext_data::{Record, Schema, fbo};

use crate::tables::{TableSchema, canonical_table};

type Titles = BTreeMap<String, Option<String>>;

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

    pub(super) fn titles(&self) -> Titles {
        let Self::Unique(script) = self else { return Titles::new() };
        titles(script).unwrap_or_else(|error| {
            dtnext_log::diagnostic!("剧情标题表不可用，沿用脚本标题：{error:#}");
            Titles::new()
        })
    }
}

fn titles(script: &[u8]) -> Result<Titles> {
    let bytes = script.get(128..).context("剧情回顾表缺少正文")?;
    let root = fbo::root_table(bytes).context("剧情回顾表根偏移无效")?;
    let path = "data/schemas/story_review_table.json";
    let raw = std::fs::read(path).with_context(|| format!("read {path}"))?;
    let definition: TableSchema = dtnext_json::from_slice(&raw)?;
    let schema = Schema::from_classes(definition.tables)?;
    let class = schema.class(&definition.root).context("缺少剧情回顾表根类型")?;
    let review = Record::new(bytes, root, class, &schema).context("剧情回顾表根记录无效")?;
    let mut titles = Titles::new();
    for entry in review.records("StoryReviews") {
        let group = entry.table("Value").context("缺少剧情回顾分组")?;
        let chapter = group.str("Name");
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
            // 脚本名没有目录，多个章节引用同名文件时无法唯一确定标题。
            titles
                .entry(id.to_ascii_lowercase())
                .and_modify(|label| *label = None)
                .or_insert_with(|| (!parts.is_empty()).then(|| parts.join(" · ")));
        }
    }
    Ok(titles)
}
