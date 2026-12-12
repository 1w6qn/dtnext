//! A checked historical launch belongs to the exact package, activity, slot and clock choice.
//! Pages own draft inputs; this flow owns the validated result used by the launch command.
use std::path::PathBuf;
use anyhow::{Context as _, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use crate::{backend, history_key};

#[derive(PartialEq, Eq)]
pub(crate) struct HistorySelection {
    pub(crate) package: PathBuf,
    pub(crate) root: PathBuf,
    pub(crate) content_hash: String,
    pub(crate) expected_clock: Option<i64>,
    pub(crate) activity: String,
    pub(crate) slot: String,
    pub(crate) day: String,
    pub(crate) rewards: bool,
}

pub(crate) struct Verification {
    pub(crate) time: i64,
    pub(crate) saved_time: Option<i64>,
    pub(crate) version: String,
    pub(crate) content_hash: String,
    pub(crate) manifest_sha256: String,
}

#[derive(Default)]
pub(crate) enum HistoryLaunchFlow {
    #[default]
    Idle,
    Checking(HistorySelection),
    Ready { selection: HistorySelection, verification: Verification },
}

impl HistoryLaunchFlow {
    pub(crate) fn clear(&mut self) { *self = Self::Idle; }

    pub(crate) fn begin(&mut self, selection: HistorySelection) {
        *self = Self::Checking(selection);
    }

    pub(crate) fn verify(&mut self, report: &Value) -> Result<()> {
        let Self::Checking(selection) = std::mem::take(self) else {
            anyhow::bail!("历史活动预览已失效");
        };
        ensure!(report["activity"] == selection.activity && report["slot"] == selection.slot,
            "预览活动或槽位不匹配");
        let time = report["time"].as_i64().context("缺少预览时间")?;
        let version = report["assets"]["resVersion"].as_str().context("缺少资源版本")?;
        ensure!(history_key(version), "预览资源版本无效");
        let content_hash = report["contentHash"].as_str().filter(|hash| backend::hex64(hash))
            .context("缺少有效的历史内容包摘要")?;
        ensure!(content_hash == selection.content_hash, "内容包已变化，请重新读取活动目录");
        let manifest_sha256 = report["assets"]["manifestSha256"].as_str()
            .filter(|hash| backend::hex64(hash)).context("缺少有效的历史资源清单摘要")?;
        let saved_time = Option::<i64>::deserialize(
            report.get("savedTime").context("缺少存档时间状态")?)?;
        if let Some(expected) = selection.expected_clock {
            ensure!(saved_time == Some(expected), "原存档已变化或不可用，请刷新存档列表");
            ensure!(selection.rewards || !selection.day.is_empty() || time == expected,
                "漫游时间与原存档不一致，请刷新存档列表");
        }
        *self = Self::Ready {
            selection,
            verification: Verification {
                time, saved_time, version: version.to_owned(),
                content_hash: content_hash.to_owned(),
                manifest_sha256: manifest_sha256.to_owned(),
            },
        };
        Ok(())
    }

    pub(crate) fn verified(&self, current: &HistorySelection) -> Result<(&HistorySelection, &Verification)> {
        match self {
            Self::Idle => anyhow::bail!("请先检查该历史活动"),
            Self::Checking(selection) | Self::Ready { selection, .. } if selection != current =>
                anyhow::bail!("活动、日期、槽位或选项已变化，请重新检查"),
            Self::Checking(_) => anyhow::bail!("历史活动未通过检查"),
            Self::Ready { selection, verification } => Ok((selection, verification)),
        }
    }

    pub(crate) fn verified_slot(&self, slot: &str, root: &std::path::Path) -> Option<&Verification> {
        match self {
            Self::Ready { selection, verification }
                if selection.slot == slot && selection.root == root => Some(verification),
            _ => None,
        }
    }
}
