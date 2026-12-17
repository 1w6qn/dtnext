//! 历史预检只属于这一期次、目录、槽位、日期和资源根路径。
use crate::{backend, history_key};
use anyhow::{Context as _, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(PartialEq, Eq)]
pub(crate) struct HistorySelection {
    pub(crate) package: PathBuf,
    pub(crate) root: PathBuf,
    pub(crate) asset_root: PathBuf,
    pub(crate) content_hash: String,
    pub(crate) expected_clock: Option<i64>,
    pub(crate) activity: String,
    pub(crate) window: [i64; 3],
    pub(crate) slot: String,
    pub(crate) day: String,
    pub(crate) rewards: bool,
}

impl HistorySelection {
    fn valid_time(&self, time: i64, saved: Option<i64>) -> bool {
        let [start, end, reward_end] = self.window;
        if start > time || time > reward_end || saved.is_some_and(|s| s < start || s > time) {
            return false;
        }
        if self.rewards {
            end < reward_end && end.checked_add(1) == Some(time)
        } else if !self.day.is_empty() {
            self.day
                .parse::<u32>()
                .ok()
                .and_then(|day| day.checked_sub(1))
                .and_then(|n| start.checked_add(i64::from(n) * 86_400))
                == Some(time)
                && time <= end
        } else {
            time == saved.unwrap_or(start)
        }
    }
}

pub(crate) struct Verification {
    pub(crate) time: i64,
    pub(crate) saved_time: Option<i64>,
    pub(crate) version: String,
    pub(crate) content_hash: String,
    pub(crate) manifest_sha256: String,
    pub(crate) availability: Availability,
}

pub(crate) struct Availability {
    pub(crate) status: CacheStatus,
    pub(crate) objects: u64,
    pub(crate) present: u64,
    pub(crate) missing: u64,
    pub(crate) invalid: u64,
    pub(crate) detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CacheStatus {
    Missing,
    Invalid,
    Partial,
    InvalidObjects,
    Complete,
}

impl Availability {
    fn parse(value: &Value) -> Result<Self> {
        let status = CacheStatus::deserialize(&value["status"])
            .context("工具没有返回新版离线可用性，请更新服务工具后重试")?;
        if matches!(status, CacheStatus::Missing | CacheStatus::Invalid) {
            ensure!(
                value["manifestVerified"] == false,
                "清单缺失状态与核验不一致"
            );
            return Ok(Self {
                status,
                objects: 0,
                present: 0,
                missing: 0,
                invalid: 0,
                detail: value["detail"].as_str().unwrap_or("").to_owned(),
            });
        }
        ensure!(
            value["manifestVerified"] == true && value["check"] == "sizeOnly",
            "缓存核验范围不明"
        );
        let objects = value["objects"]
            .as_u64()
            .filter(|n| *n > 0)
            .context("缺少资源对象数")?;
        let present = value["sizeMatched"].as_u64().context("缺少已缓存数")?;
        let missing = value["missingObjects"].as_u64().context("缺少未缓存数")?;
        let invalid = value["invalidObjects"].as_u64().context("缺少异常文件数")?;
        ensure!(
            present
                .checked_add(missing)
                .and_then(|n| n.checked_add(invalid))
                == Some(objects),
            "缓存对象计数不一致"
        );
        ensure!(
            status
                == if invalid > 0 {
                    CacheStatus::InvalidObjects
                } else if missing > 0 {
                    CacheStatus::Partial
                } else {
                    CacheStatus::Complete
                },
            "缓存可用性与计数不一致"
        );
        Ok(Self {
            status,
            objects,
            present,
            missing,
            invalid,
            detail: String::new(),
        })
    }
}

#[derive(Default)]
pub(crate) enum HistoryLaunchFlow {
    #[default]
    Idle,
    Checking {
        selection: HistorySelection,
        directory: PathBuf,
    },
    Unavailable {
        selection: HistorySelection,
        availability: Availability,
    },
    Ready {
        selection: HistorySelection,
        verification: Verification,
    },
}

impl HistoryLaunchFlow {
    pub(crate) fn clear(&mut self) {
        *self = Self::Idle;
    }

    pub(crate) fn begin(&mut self, selection: HistorySelection, directory: PathBuf) {
        *self = Self::Checking {
            selection,
            directory,
        };
    }

    pub(crate) fn verify(&mut self, report: &Value, directory: &Path) -> Result<()> {
        let Self::Checking {
            selection,
            directory: expected_dir,
        } = self
        else {
            anyhow::bail!("历史活动预检已失效");
        };
        ensure!(
            expected_dir == directory
                && report["activity"] == selection.activity
                && report["slot"] == selection.slot,
            "预检回执不属于当前期次或槽位"
        );
        let time = report["time"].as_i64().context("缺少预检时间")?;
        let hash = report["contentHash"]
            .as_str()
            .filter(|h| backend::hex64(h))
            .context("缺少历史内容包摘要")?;
        ensure!(
            hash == selection.content_hash,
            "内容包已变化，请重新读取活动目录"
        );
        let saved_time =
            Option::<i64>::deserialize(report.get("savedTime").context("缺少存档时间状态")?)?;
        ensure!(
            selection
                .expected_clock
                .is_none_or(|expected| saved_time == Some(expected)),
            "原存档已变化或不可用，请刷新存档列表"
        );
        ensure!(
            selection.valid_time(time, saved_time),
            "预检时间不是当前期次所选日或领奖时间"
        );
        let availability = Availability::parse(&report["assets"]["availability"])?;
        let result = if matches!(
            availability.status,
            CacheStatus::Missing | CacheStatus::Invalid
        ) {
            None
        } else {
            let version = report["assets"]["resVersion"]
                .as_str()
                .filter(|v| history_key(v))
                .context("预检资源版本无效")?;
            let manifest = report["assets"]["manifestSha256"]
                .as_str()
                .filter(|h| backend::hex64(h))
                .context("缺少历史清单摘要")?;
            Some((version.to_owned(), manifest.to_owned()))
        };
        let Self::Checking { selection, .. } = std::mem::take(self) else {
            unreachable!()
        };
        *self = if let Some((version, manifest_sha256)) = result {
            Self::Ready {
                selection,
                verification: Verification {
                    time,
                    saved_time,
                    version,
                    content_hash: hash.into(),
                    manifest_sha256,
                    availability,
                },
            }
        } else {
            Self::Unavailable {
                selection,
                availability,
            }
        };
        Ok(())
    }

    pub(crate) fn verified(
        &self,
        current: &HistorySelection,
    ) -> Result<(&HistorySelection, &Verification)> {
        match self {
            Self::Ready {
                selection,
                verification,
            } if selection == current => Ok((selection, verification)),
            _ => anyhow::bail!("当前期次、时段和目录没有通过清单预检"),
        }
    }

    pub(crate) fn availability(&self, current: &HistorySelection) -> Option<&Availability> {
        match self {
            Self::Unavailable {
                selection,
                availability,
            } if selection == current => Some(availability),
            Self::Ready {
                selection,
                verification,
            } if selection == current => Some(&verification.availability),
            _ => None,
        }
    }
}
