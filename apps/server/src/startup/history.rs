use crate::{
    activity_history::{self, AssetPin, History, SlotStart},
    cli::Args,
    resources,
};
use anyhow::{Context, Result};
use dtnext_config::{clock::Clock, Config};
use dtnext_data::{resources::Release, Package};
use dtnext_net::assets::Distribution;
use dtnext_shard::PlayerSeed;
use dtnext_store::ConfigStore;
use std::{path::PathBuf, sync::Arc};

pub(super) struct Archive {
    package: Arc<Package>,
    release: Option<Release>,
    pin: Option<AssetPin>,
}

pub(super) struct Roam<'a> {
    pub package: &'a Arc<Package>,
    pub dir: PathBuf,
    pub release: Option<Release>,
    activity: History<'a>,
    pin: Option<AssetPin>,
}

pub(super) enum Mode<'a> {
    Inspected,
    Serve(Option<Roam<'a>>),
}

impl Archive {
    pub fn open(args: &Args) -> Result<Option<Self>> {
        if !args.history_list && args.history_activity.is_none() {
            return Ok(None);
        }
        let dir = args.package.as_deref().context("历史活动需要 --package")?;
        let (package, release) = resources::open_history_source(dir)?;
        if let Some(expected) = &args.history_content_hash {
            anyhow::ensure!(
                package.content_hash.eq_ignore_ascii_case(expected),
                "漫游内容包已变化，请重新检查"
            );
        }

        let pin = release.as_ref().map(AssetPin::from_release).transpose()?;
        Ok(Some(Self {
            package: Arc::new(package),
            release,
            pin,
        }))
    }

    async fn inspect(&self, args: &Args, history: &History<'_>) -> Result<()> {
        let package = &self.package;
        let history_root = args.history_root.as_path();
        let history_slot = args.history_slot.as_str();
        let (time, saved) = history.inspect(package, history_root, history_slot)?;
        let selection = history_selection(args, history, time, self.pin.as_ref())?
            .context("history asset platform required")?;
        let assets = if args.history_local_availability {
            dtnext_net::assets::history::cached_report(selection).await?
        } else {
            dtnext_net::assets::history::check(selection, args.history_cache_only).await?
        };
        if !args.history_local_availability || assets["availability"]["manifestVerified"] == true {
            if let Some(pin) = &self.pin {
                pin.verify(&assets)?;
            }
        }
        println!(
            "{}",
            serde_json::json!({
                "activity": args.history_activity, "slot": history_slot, "time": time,
                "savedTime": saved, "contentHash": package.content_hash,
                "release": package.release, "assets": assets,
            })
        );

        Ok(())
    }
}

pub(super) async fn select<'a>(
    args: &Args,
    cfg: &mut Config,
    archive: Option<&'a mut Archive>,
) -> Result<Mode<'a>> {
    let today = Clock::new(None).server_time_seconds();

    let Some(archive) = archive else {
        anyhow::ensure!(!args.history_check, "history activity required");
        return Ok(Mode::Serve(None));
    };
    let package = &archive.package;
    if args.history_list {
        activity_history::list(package, today, args.history_list_json)?;
        return Ok(Mode::Inspected);
    }
    let activity = args
        .history_activity
        .as_ref()
        .context("history activity required")?;
    let history = History::open(
        package,
        activity,
        today,
        args.history_at,
        args.history_day,
        args.history_rewards,
        args.history_assets,
    )?;
    if args.history_check {
        archive.inspect(args, &history).await?;
        return Ok(Mode::Inspected);
    }
    let address: std::net::SocketAddr = args
        .listen
        .as_deref()
        .unwrap_or(activity_history::DEFAULT_LISTEN)
        .parse()
        .context("漫游需要数字回环监听地址")?;
    anyhow::ensure!(address.ip().is_loopback(), "历史活动漫游只允许监听本机回环");

    let dir = history.configure(
        cfg,
        package,
        &args.history_root,
        &args.history_slot,
        address,
    )?;
    Ok(Mode::Serve(Some(Roam {
        activity: history,
        package,
        dir,
        release: archive.release.take(),
        pin: archive.pin.take(),
    })))
}

impl Roam<'_> {
    pub async fn prepare(
        &self,
        args: &Args,
        config_store: &ConfigStore,
        seed: &mut PlayerSeed,
        has_seed_save: bool,
        assets: &mut Option<Arc<Distribution>>,
    ) -> Result<SlotStart> {
        let slot = self.activity.prepare_slot(
            config_store,
            args.history_roster.as_deref(),
            self.package,
        )?;
        let time = slot.time;
        if has_seed_save {
            let mut player = seed.instantiate();
            let future = player
                .get_i64(&["status", "lastRefreshTs"])
                .is_some_and(|ts| ts > time);
            anyhow::ensure!(
                !future,
                "种子存档晚于所选历史时间；请用当期存档或省略 --seed-save"
            );
        }
        if let Some(selection) = history_selection(args, &self.activity, time, self.pin.as_ref())? {
            let activity = selection.activity;
            let distribution = dtnext_net::assets::history::load(selection).await?;
            if self.pin.is_some() || args.history_manifest_sha256.is_some() {
                let report = distribution.preparation_report()?;
                if let Some(pin) = &self.pin {
                    pin.verify(&report)?;
                }
                if let Some(expected) = &args.history_manifest_sha256 {
                    anyhow::ensure!(
                        report["manifestSha256"]
                            .as_str()
                            .is_some_and(|hash| hash.eq_ignore_ascii_case(expected)),
                        "历史资源清单已变化，请重新检查"
                    );
                }
            }
            tracing::info!(target: "dtnext", %activity, version = %distribution.active, "historical assets ready");
            *assets = Some(Arc::new(distribution));
        }
        if let Some(roster_seed) = slot.player_seed()? {
            *seed = roster_seed;
        }

        Ok(slot)
    }
}

fn history_selection<'a>(
    args: &'a Args,
    history: &'a activity_history::History<'_>,
    time: i64,
    pin: Option<&'a activity_history::AssetPin>,
) -> anyhow::Result<Option<dtnext_net::assets::history::Selection<'a>>> {
    let Some(platform) = args.history_assets else {
        return Ok(None);
    };
    let (activity, start, through) = history.asset_window(time);
    let selected = args.history_resource_version.as_deref();
    if let Some(pin) = pin {
        anyhow::ensure!(
            selected.is_none_or(|version| version == pin.res_version),
            "显式选择的历史资源版本与所选发行不一致：{}",
            pin.res_version
        );
    }
    Ok(Some(dtnext_net::assets::history::Selection {
        root: &args.history_asset_root,
        platform,
        activity,
        start,
        through,
        exact: pin.map(|pin| pin.res_version.as_str()).or(selected),
    }))
}
