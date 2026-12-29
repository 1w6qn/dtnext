use crate::management::{self, backend::RouterBackend};
use anyhow::Result;
use dtnext_config::{clock::Clock, Config, ManageConfig};
use dtnext_data::{resources::Release, Package};
use dtnext_manage::{ManageContext, TokenFile};
use std::{net::SocketAddr, thread::JoinHandle};
use tokio::sync::oneshot;

pub(super) struct Admin {
    shutdown: oneshot::Sender<()>,
    thread: JoinHandle<()>,
}

impl Admin {
    pub fn start(
        cfg: &Config,
        backend: RouterBackend,
        clock: Clock,
        game_address: SocketAddr,
        package: Option<&Package>,
        release: Option<&Release>,
    ) -> Result<Option<Self>> {
        let Some(addr) = cfg.manage.listen.clone() else {
            tracing::info!(target: "dtnext", "admin plane disabled (set [manage].listen to enable)");
            return Ok(None);
        };
        let Some(token) = load_token(&cfg.manage) else {
            return Ok(None);
        };
        let mut ctx = ManageContext::new(
            cfg.manage.clone(),
            backend,
            token,
            env!("CARGO_PKG_VERSION").to_string(),
        );
        ctx.clock = clock;
        if cfg.client_lua_console
            && cfg.manage.lua_console_write
            && game_address.ip() == std::net::Ipv4Addr::LOCALHOST
        {
            ctx.lua_console_game_port = Some(game_address.port());
        }
        ctx.runtime_ap_regeneration = dtnext_rules::ap_regeneration_summary(package);
        if let Some(package) = package {
            ctx.catalog = management::catalog::from_package(package, release)?;
            ctx.runtime_resources = Some(management::catalog::runtime_resources(
                package,
                cfg.custom_gameplay_inputs,
            ));
        }

        let (shutdown, rx) = oneshot::channel();
        let spawn = std::thread::Builder::new()
            .name("manage".to_owned())
            .spawn(move || serve(addr, ctx, rx));
        match spawn {
            Ok(thread) => Ok(Some(Self { shutdown, thread })),
            Err(err) => {
                tracing::warn!(target: "dtnext", error=%err, "admin thread spawn failed");
                Ok(None)
            }
        }
    }

    pub fn stop(self) -> JoinHandle<()> {
        let _ = self.shutdown.send(());
        self.thread
    }
}

fn load_token(config: &ManageConfig) -> Option<TokenFile> {
    let path = config.token_file.as_deref().unwrap_or("run/admin-token");
    match TokenFile::load_or_create(path) {
        Ok(token) => {
            tracing::info!(target: "dtnext",
                token_fingerprint = %token.fingerprint(),
                path = %token.path().display(),
                "admin token ready"
            );
            Some(token)
        }
        Err(err) => {
            tracing::warn!(target: "dtnext",
                path = %path,
                error = %err,
                "admin token unavailable; admin plane disabled"
            );
            None
        }
    }
}

fn serve(addr: String, ctx: ManageContext<RouterBackend>, rx: oneshot::Receiver<()>) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(err) => {
            tracing::error!(target: "dtnext", error = %err, "admin runtime build failed");
            return;
        }
    };
    if let Err(err) = rt.block_on(dtnext_manage::serve(addr, ctx, rx)) {
        tracing::error!(target: "dtnext", error = %err, "admin plane stopped");
    }
}
