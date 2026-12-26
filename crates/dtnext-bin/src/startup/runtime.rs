use super::{admin::Admin, content::Content, network::Network, players::Players, Launch};
use crate::{desktop_recovery, launcher_host};
use anyhow::{Context, Result};
use dtnext_config::clock::Clock;
use dtnext_net::ServerState;
use std::sync::Arc;
use tokio::task::JoinSet;

impl Launch<'_> {
    pub(super) async fn serve(&mut self) -> Result<()> {
        let Some(Content {
            mut assets,
            package,
            release,
            plugin_delivery,
            inputs,
        }) = self.load_content().await?
        else {
            return Ok(());
        };
        let (listener, game_address) = self.bind_http().await?;
        let Players {
            router,
            config_store,
            history_start,
        } = self
            .start_players(package.clone(), inputs, &mut assets)
            .await?;
        let Network {
            state,
            listeners,
            backend,
        } = self
            .network(game_address, router, package.as_deref())
            .await?;
        let args = self.args;
        let cfg = &self.cfg;
        if let Some((roam, slot)) = self.history.as_ref().zip(history_start) {
            slot.commit(&config_store)?;
            tracing::info!(target: "dtnext", activity = ?args.history_activity, frozen_time = slot.time, work_dir = %roam.dir.display(),
            address = %game_address, "history roam ready");
        }
        let clock = if cfg.log_dir.is_some() {
            server_clock(self.frozen, &config_store)?
        } else {
            Clock::new(self.frozen)
        };

        let mut listener_tasks = listeners.start(clock, &state);
        retry_friend_requests(&mut listener_tasks, clock, &state);
        let admin = Admin::start(
            cfg,
            backend,
            clock,
            game_address,
            package.as_deref(),
            release.as_ref(),
        )?;
        tracing::info!(target: "dtnext", "dtnext ready");

        let runtime_exit = tokio::select! {
            res = dtnext_net::server::serve(listener, clock, state.clone(), assets, plugin_delivery, cfg.client_lua_console) => {
                res.context("http server failed")
            }
            signal = tokio::signal::ctrl_c() => {
                signal.context("listen for Ctrl+C").map(|()| tracing::info!(target: "dtnext", "shutdown signal received"))
            }
            _ = launcher_host::Host::stop_request(self.desktop_host.as_ref()) => {
                tracing::info!(target: "dtnext", "confirmed desktop shutdown");
                Ok(())
            }
            _ = launcher_input_closed(args.history_parent_stdin || args.launcher_stdin || args.launcher_import_parent) => {
                tracing::info!(target: "dtnext", "launcher closed its input pipe");
                Ok(())
            }
        };

        shutdown(admin, listener_tasks, state, &runtime_exit).await?;
        if runtime_exit.is_ok() {
            self.record_stop(package.as_deref())?;
        }
        tracing::info!(target: "dtnext", "dtnext stopped");
        runtime_exit
    }

    fn record_stop(&self, package: Option<&dtnext_data::Package>) -> Result<()> {
        let Some(host) = &self.desktop_host else {
            return Ok(());
        };
        if let Some(package) = package {
            let maxed = self.cfg.version_test_account_dir.is_some();
            if let Err(error) = desktop_recovery::stamp(
                &std::env::current_dir()?.canonicalize()?,
                maxed,
                self.args.resource_release.as_deref().unwrap_or_default(),
                &package.content_hash,
            ) {
                tracing::warn!(target: "dtnext", %error, "snapshot saved; no matching offline package marker");
            }
        }

        host.record("stopped.json")?;
        Ok(())
    }
}

async fn shutdown(
    admin: Option<Admin>,
    mut listener_tasks: JoinSet<()>,
    state: Arc<ServerState>,
    runtime_exit: &Result<()>,
) -> Result<()> {
    let manage_thread = admin.map(Admin::stop);
    listener_tasks.shutdown().await;
    let shutdown = tokio::task::spawn_blocking(move || {
        let admin_panicked = manage_thread.is_some_and(|join| join.join().is_err());
        state.router.shutdown()?;
        anyhow::ensure!(!admin_panicked, "admin thread panicked");
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("shard shutdown task failed")
    .and_then(|result| result);
    if let Err(error) = shutdown {
        return match runtime_exit {
            Ok(()) => Err(error),
            Err(cause) => Err(error.context(format!("server also failed: {cause:#}"))),
        };
    }

    Ok(())
}

fn retry_friend_requests(listener_tasks: &mut JoinSet<()>, clock: Clock, state: &ServerState) {
    let friends = state.social.clone();
    listener_tasks.spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(30));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            friends.retry_pending(clock.server_time_seconds()).await;
        }
    });
}

fn server_clock(frozen: Option<i64>, store: &dtnext_store::ConfigStore) -> anyhow::Result<Clock> {
    let Some(business) = frozen else {
        return Ok(Clock::new(None));
    };
    const KEY: &str = "clock/realtime_phases";
    let wall = Clock::new(None).server_time_seconds();
    // 配置库与漫游槽一起保存。服务运行中只依赖单调时钟，停机时长在启动时补入。
    if let Some(bytes) = store.config_get(KEY)? {
        let (base, saved_wall): (i64, i64) =
            dtnext_json::from_slice(&bytes).context("读取阶段时钟起点")?;
        let phase = base.saturating_add(wall.saturating_sub(saved_wall).max(0));
        if (base..=phase).contains(&business) {
            return Ok(Clock::resume_frozen(business, phase));
        }
    }
    let anchor = serde_json::to_vec(&(business, wall))?;
    store.apply([(KEY, dtnext_store::ConfigWrite::Replace(anchor))])?;
    Ok(Clock::new(frozen))
}

async fn launcher_input_closed(enabled: bool) {
    if !enabled {
        return std::future::pending().await;
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        let _ = tx.send(());
    });
    let _ = rx.await;
}
