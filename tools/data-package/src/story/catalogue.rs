//! 标题与分类取自同一安装版本；工具目录只提供字段和枚举定义。
use std::{collections::BTreeMap, path::Path};

use anyhow::{Context, Result, bail, ensure};
use dtnext_data::Package;

use crate::tables::canonical_table;

const REVIEW_TABLE: &str = "story_review_table";
const REVIEW_FIELD: &str = "StoryReviews";
const REVIEW_KIND: &str = "enum__Torappu_StoryReviewEntryType";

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
        if canonical_table(&asset.name) != Some(REVIEW_TABLE) {
            return false;
        }
        match self {
            Self::Missing => *self = Self::Unique(std::mem::take(&mut asset.script)),
            Self::Unique(previous) if *previous != asset.script => *self = Self::Ambiguous,
            _ => {}
        }
        true
    }

    pub(super) fn entries(&self, package: Option<&Path>) -> Result<Entries> {
        let Some(dir) = package else {
            return Ok(Entries::new());
        };
        let Self::Unique(installed) = self else {
            bail!("无法确认本机安装的唯一剧情回顾表");
        };
        let installed = installed.get(128..).context("本机剧情回顾表缺少正文")?;
        let package = Package::open_tables(dir, &[REVIEW_TABLE]).context("无法读取指定原包")?;
        let table = package.table(REVIEW_TABLE).context("原包没有剧情回顾表")?;
        ensure!(
            table.fbo() == Some(installed),
            "指定原包的剧情回顾表与本机安装不一致，不能使用该标题或分类"
        );
        ensure!(
            table.indexes.contains_key(REVIEW_FIELD),
            "原包没有剧情回顾索引"
        );
        entries(&package)
    }
}

fn entries(package: &Package) -> Result<Entries> {
    let mut entries = Entries::new();
    for (_, group) in package.indexed_records(REVIEW_TABLE, REVIEW_FIELD) {
        let chapter = group.str("Name");
        let kind = package.enum_name(REVIEW_KIND, group.i64_or_zero("EntryType"));
        for row in group.records("InfoUnlockDatas") {
            let Some(path) = row.str("StoryTxt") else {
                continue;
            };
            let Some(id) = path.rsplit('/').next().filter(|id| super::valid_id(id)) else {
                continue;
            };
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
                .or_insert_with(|| {
                    Some(Entry {
                        title: (!parts.is_empty()).then(|| parts.join(" · ")),
                        category,
                    })
                });
        }
    }
    Ok(entries)
}
