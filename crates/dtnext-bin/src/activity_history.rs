use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use dtnext_config::{AssetPlatform, Config};
use dtnext_data::{Kind, Package, Record};
use dtnext_store::{ConfigStore, ConfigWrite};
use std::sync::Arc;

pub(crate) const DEFAULT_LISTEN: &str = "127.0.0.1:18444";
const CLOCK_KEY: &str = "history/frozen_time";
const SEED_KEY: &str = "history/roster_seed";
const TABLE: &str = "activity_table";
const ROWS: &str = "BasicInfo";

pub(crate) struct AssetPin {
    pub(crate) res_version: String,
    client_version: String,
    manifest_sha256: String,
}

impl AssetPin {
    pub(crate) fn from_release(release: &dtnext_data::resources::Release) -> Result<Self> {
        let manifest = &release.manifest;
        Ok(Self {
            res_version: manifest.res_version.clone().context("历史发行缺少资源版本")?,
            client_version: manifest.client_version.clone().context("历史发行缺少客户端版本")?,
            manifest_sha256: manifest.files.get("hot_update_list.json")
                .cloned().context("历史发行缺少资源清单")?,
        })
    }

    pub(crate) fn verify(&self, assets: &serde_json::Value) -> Result<()> {
        ensure!(assets["resVersion"].as_str() == Some(self.res_version.as_str())
            && assets["clientVersion"].as_str() == Some(self.client_version.as_str())
            && assets["manifestSha256"].as_str() == Some(self.manifest_sha256.as_str()),
            "历史客户端资源与所选内容发行不匹配");
        Ok(())
    }
}

pub(crate) struct Activity<'a> {
    id: &'a str,
    name: &'a str,
    kind: &'a str,
    is_replicate: Option<bool>,
    start: i64,
    end: i64,
    reward_end: i64,
}

impl<'a> Activity<'a> {
    fn from_row(package: &'a Package, row: Record<'a>) -> Option<Self> {
        let start = row.i64("StartTime")?;
        let end = row.i64("EndTime")?;
        if start <= 0 || end < start {
            return None;
        }
        Some(Self {
            id: row.str("Id")?,
            name: row.str("Name").unwrap_or_default(),
            // 只有 schema 声明了该布尔字段，FlatBuffers 省略的值才能按默认 false 读取。
            is_replicate: package.class(row.class_name())
                .and_then(|class| class.field("IsReplicate"))
                .filter(|field| field.kind == Kind::Bool)
                .map(|_| row.bool("IsReplicate").unwrap_or(false)),
            kind: row
                .i64("Type")
                .and_then(|kind| package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, kind))
                .unwrap_or_default(),
            start,
            end,
            reward_end: row.i64("RewardEndTime").unwrap_or(end).max(end),
        })
    }

    fn validate_time(&self, time: i64, today: i64) -> Result<i64> {
        let through = self.reward_end.min(today);
        ensure!(
            (self.start..=through).contains(&time),
            "活动 {} 的所选时间 {} 不在原作战／领奖窗口 [{}..={}] 内，或晚于当前时间",
            self.id,
            time,
            self.start,
            through
        );
        Ok(time)
    }
}

/// 只读取选中内容包。列表代表有时间表，不表示每个活动的玩法都已实现。
pub(crate) fn list(package: &Package, today: i64, json: bool) -> Result<()> {
    let keys = package
        .keys(TABLE, ROWS)
        .context("内容包缺少 activity_table.BasicInfo 索引")?;
    let mut rows: Vec<_> = keys
        .iter()
        .filter_map(|id| Activity::from_row(package, package.record(TABLE, ROWS, id)?))
        .filter(|row| row.end < today)
        .collect();
    rows.sort_unstable_by(|a, b| b.start.cmp(&a.start).then_with(|| a.id.cmp(b.id)));
    if json {
        let activities: Vec<_> = rows.iter().map(|row| serde_json::json!({
            "id": row.id, "name": row.name, "kind": row.kind, "isReplicate": row.is_replicate,
            "start": row.start, "end": row.end, "rewardEnd": row.reward_end,
        })).collect();
        println!("{}", serde_json::json!({
            "contentHash": package.content_hash, "release": package.release,
            "activities": activities,
        }));
        return Ok(());
    }
    println!("activity_id\tstart_unix\tend_unix\treward_end_unix\ttype\tname");
    for row in rows {
        let name = row.name.replace(['\t', '\r', '\n'], " ");
        println!(
            "{}\t{}\t{}\t{}\t{}\t{}",
            row.id, row.start, row.end, row.reward_end, row.kind, name
        );
    }
    Ok(())
}

pub(crate) struct History<'a> {
    activity: Activity<'a>,
    today: i64,
    requested: Option<i64>,
}

impl<'a> History<'a> {
    pub(crate) fn open(
        package: &'a Package,
        id: &str,
        today: i64,
        at: Option<i64>,
        day: Option<u32>,
        rewards: bool,
        platform: Option<AssetPlatform>,
    ) -> Result<Self> {
        if let Some(ready) = dtnext_rules::vec_break::original_history_catalog_ready(package, id) {
            ensure!(
                ready,
                "矢量突破首期需要同期移动端内容包的完整原生玩法表；当前包的活动日程不足以开启首期"
            );
            ensure!(
                platform != Some(AssetPlatform::Windows),
                "矢量突破首期没有同版官方 Windows 客户端；请选用同期移动端客户端及资源"
            );
        }
        let row = package
            .record(TABLE, ROWS, id)
            .with_context(|| format!("当前内容包没有活动 {id}；请选择包含该期的内容包"))?;
        let activity = Activity::from_row(package, row).context("活动缺少有效期次")?;
        ensure!(
            activity.id == id && activity.end < today,
            "{id} 不是已结束的历史活动"
        );
        let requested = if rewards {
            ensure!(activity.reward_end > activity.end, "{id} 没有单独的领奖期");
            Some(activity.end + 1)
        } else if let Some(day) = day {
            let advance = i64::from(day.checked_sub(1).context("漫游日必须从 1 开始")?);
            let time = activity
                .start
                .checked_add(advance * 86_400)
                .context("漫游日期溢出")?;
            ensure!(time <= activity.end, "活动 {id} 作战期没有第 {day} 日");
            Some(time)
        } else {
            at
        };
        if let Some(time) = requested {
            activity.validate_time(time, today)?;
        }
        Ok(Self {
            activity,
            today,
            requested,
        })
    }

    fn slot_dir(&self, package: &Package, root: &Path, slot: &str) -> Result<PathBuf> {
        fn identifier(text: &str) -> bool {
            !text.is_empty()
                && text.len() <= 96
                && text
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == b'_' || ch == b'-')
        }
        ensure!(
            identifier(self.activity.id) && identifier(slot),
            "活动或存档槽名无效"
        );
        ensure!(
            package.content_hash.len() == 64
                && package.content_hash.bytes().all(|c| c.is_ascii_hexdigit()),
            "内容包缺少有效的内容哈希，无法隔离漫游存档"
        );
        let scope = match &package.release {
            Some(release) => format!("release-{}", release.release_id),
            None => package.content_hash.clone(),
        };
        Ok(root.join(scope)
            .join(format!("act-{}", self.activity.id))
            .join(format!("slot-{slot}")))
    }

    pub(crate) fn configure(
        &self, cfg: &mut Config, package: &Package, root: &Path, slot: &str, address: SocketAddr,
    ) -> Result<PathBuf> {
        let dir = self.slot_dir(package, root, slot)?;
        std::fs::create_dir_all(&dir).with_context(|| format!("创建漫游目录 {}", dir.display()))?;
        let dir = std::fs::canonicalize(dir)?;
        let under = |name| dir.join(name).to_string_lossy().into_owned();
        cfg.listen = address.to_string();
        cfg.shards = 1;
        cfg.log_dir = Some(under("players"));
        cfg.storage.require_shard_storage_on_start = true;
        cfg.config_path = Some(under("config.redb"));
        cfg.social_path = Some(under("social.redb"));
        // 缺席时视为无旧数据；绝不从常规服务的可变文件导入。
        let ephemeral = SocketAddr::new(address.ip(), 0).to_string();
        for tcp in [
            &mut cfg.arkhub_listen,
            &mut cfg.autochess_listen,
            &mut cfg.enemy_duel_listen,
            &mut cfg.multiplay_listen,
            &mut cfg.multiplay_v3_listen,
        ] {
            *tcp = Some(ephemeral.clone());
        }
        Ok(dir)
    }

    /// In the reward-only phase retain the last playable content, not a new event.
    pub(crate) fn asset_window(&self, time: i64) -> (&str, i64, i64) {
        (self.activity.id, self.activity.start, time.min(self.activity.end))
    }

    pub(crate) fn prepare_slot(
        &self, store: &ConfigStore, path: Option<&Path>, package: &Package,
    ) -> Result<SlotStart> {
        let (time, saved_clock) = self.resolve_clock(store.config_get(CLOCK_KEY)?)?;
        let seed = match path {
            Some(path) => {
                ensure!(saved_clock.is_none(), "不能给已有漫游存档重设初始阵容");
                Some(prepare_roster(path, package, time)?)
            }
            None => store.config_get(SEED_KEY)?,
        };
        Ok(SlotStart { time, seed: seed.map(Arc::new) })
    }

    pub(crate) fn inspect(&self, package: &Package, root: &Path, slot: &str) -> Result<(i64, Option<i64>)> {
        let clock = self.slot_dir(package, root, slot)?.join("config.redb");
        let saved = if clock.try_exists()? {
            ConfigStore::read_config_file(&clock, CLOCK_KEY).context("读取漫游时钟（检查该槽是否已在运行）")?
        } else { None };
        self.resolve_clock(saved)
    }

    fn resolve_clock(&self, saved: Option<Vec<u8>>) -> Result<(i64, Option<i64>)> {
        let saved = saved.map(|bytes| -> Result<i64> { Ok(std::str::from_utf8(&bytes)?.parse()?) })
            .transpose().context("漫游存档的时钟记录无效")?;
        let time = self.requested.or(saved).unwrap_or(self.activity.start);
        self.activity.validate_time(time, self.today)?;
        if let Some(saved) = saved {
            if time < saved {
                bail!(
                    "本槽时间已推进到 {saved}，不能回到 {time}；请用 --history-slot 创建另一份存档"
                );
            }
        }
        Ok((time, saved))
    }
}

pub(crate) struct SlotStart {
    pub(crate) time: i64,
    seed: Option<Arc<Vec<u8>>>,
}

impl SlotStart {
    pub(crate) fn player_seed(&self) -> Result<Option<dtnext_shard::PlayerSeed>> {
        self.seed.as_ref().map(|bytes| dtnext_shard::PlayerSeed::from_save_json(bytes))
            .transpose().context("读取漫游初始阵容")
    }

    pub(crate) fn commit(&self, store: &ConfigStore) -> Result<()> {
        let clock = self.time.to_string();
        let mut rows = vec![(CLOCK_KEY, ConfigWrite::Replace(clock.as_bytes()))];
        if let Some(seed) = &self.seed {
            rows.push((SEED_KEY, ConfigWrite::Replace(seed.as_slice())));
        }
        store.apply(rows)?;
        Ok(())
    }
}

fn prepare_roster(path: &Path, package: &Package, time: i64) -> Result<Vec<u8>> {
    ensure!(std::fs::metadata(path)?.len() <= 256 * 1024, "漫游阵容文件过大");
    let ids: std::collections::BTreeSet<String> = dtnext_json::from_slice(&std::fs::read(path)?)?;
    let mut player = dtnext_state::PlayerState::default_minimal();
    let imported = dtnext_rules::seed_history_roster(&mut player, package, time, ids.iter().map(String::as_str))
        .map_err(|error| anyhow::anyhow!("准备历史阵容：{error:?}"))?;
    tracing::info!(imported, missing = ids.len() - imported, "history roster prepared");
    Ok(player.to_bytes())
}
