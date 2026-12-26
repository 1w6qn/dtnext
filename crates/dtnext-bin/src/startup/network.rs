use super::Launch;
use crate::{listeners::GameListeners, management::backend::RouterBackend};
use anyhow::{Context, Result};
use dtnext_data::Package;
use dtnext_net::{AuthMode, ServerState};
use dtnext_shard::ShardRouter;
use std::{net::SocketAddr, sync::Arc};
use tokio::net::TcpListener;

pub(super) struct Network {
    pub state: Arc<ServerState>,
    pub backend: RouterBackend,
    pub listeners: GameListeners,
}

impl Launch<'_> {
    pub(super) async fn bind_http(&self) -> Result<(TcpListener, SocketAddr)> {
        let listen = &self.listen;
        let cfg = &self.cfg;
        tracing::info!(target: "dtnext",
            listen = %listen,
            shards = cfg.shards,
            auth_mode = %cfg.auth_mode,
            max_players_per_shard = cfg.max_players_per_shard,
            max_hot_players_per_shard = cfg.max_hot_players_per_shard,
            snapshot_interval_ms = cfg.snapshot_interval_ms,
            frozen_time = ?self.frozen,
            "dtnext starting"
        );

        let listener = TcpListener::bind(listen)
            .await
            .with_context(|| format!("bind {listen}"))?;
        let game_address = listener.local_addr()?;
        if self.auth_mode == AuthMode::Managed {
            anyhow::ensure!(
                game_address.ip().is_loopback(),
                "managed accounts require a loopback HTTP listener behind a TLS reverse proxy"
            );
        }

        Ok((listener, game_address))
    }

    pub(super) async fn network(
        &mut self,
        game_address: SocketAddr,
        router: Arc<ShardRouter>,
        package: Option<&Package>,
    ) -> Result<Network> {
        let cfg = &mut self.cfg;
        let auth_mode = self.auth_mode;
        let social_path = cfg
            .social_path
            .clone()
            .unwrap_or_else(|| "data/social.redb".to_string());
        let friend_rules = dtnext_rules::social::friend_rules(package);
        let social = dtnext_social::SocialStore::open(&social_path, router.clone(), friend_rules)
            .with_context(|| format!("open social state: {social_path}"))?;
        tracing::info!(target: "dtnext", path = %social_path, "social state ready");
        let capture =
            dtnext_net::capture::Capture::new(cfg.capture.capacity, cfg.capture.max_body_bytes);
        let local_desktop = self.desktop_host.is_some() && game_address.ip().is_loopback();
        let earned_progress_enabled =
            local_desktop && auth_mode == AuthMode::Single && cfg.server_uid == "1";
        let backend = RouterBackend::new(
            &router,
            capture.clone(),
            social.clone(),
            local_desktop,
            earned_progress_enabled,
        );
        let listeners = GameListeners::bind(game_address.ip(), cfg).await?;
        let state = ServerState::new(
            cfg.server_uid.clone(),
            cfg.dev_secret.clone(),
            cfg.major_version.clone(),
            auth_mode,
            router,
            social,
            capture,
        )
        .with_user_accounts(cfg.user_accounts.as_ref())?;

        let state = local_services(
            state,
            cfg,
            game_address,
            package,
            auth_mode,
            self.history.is_some(),
        );
        let state = Arc::new(
            listeners
                .advertise(state, cfg)
                .with_arkhub_pixel_review(
                    cfg.arkhub_pixel_review_token_env.as_deref(),
                    cfg.arkhub_pixel_public_origin.as_deref(),
                )?
                .with_multiplay_policy(std::mem::take(&mut cfg.multiplay_policy))
                .context("open configured multiplayer diagnostic directory")?
                .with_multiplay_outbox(
                    cfg.log_dir
                        .as_deref()
                        .map(|root| std::path::Path::new(root).join("multiplay-outbox.redb"))
                        .as_deref(),
                )
                .context("open multiplayer result outbox")?
                .with_survey_urls(&cfg.survey_urls)?
                .with_building_emoji_catalog(&cfg.building_emoji_catalog)?
                .with_external_pay(
                    cfg.external_pay.as_ref(),
                    cfg.log_dir.is_some(),
                    cfg.shop_free_cash_purchase,
                )?,
        );

        Ok(Network {
            state,
            listeners,
            backend,
        })
    }
}

fn local_services(
    state: ServerState,
    cfg: &dtnext_config::Config,
    game_address: SocketAddr,
    package: Option<&Package>,
    auth_mode: AuthMode,
    roaming: bool,
) -> ServerState {
    let state = if game_address.ip().is_loopback() && auth_mode == AuthMode::Single && !roaming {
        state.with_local_quest_assists(dtnext_rules::social::local_quest_assist_catalog(package))
    } else {
        state
    };
    let constants = package.and_then(|p| p.root("gamedata_const"));
    let channel_supported = constants
        .as_ref()
        .and_then(|r| r.str("CommunicationChannelBusType"))
        == Some("communication_channel");
    let gacha_supported =
        constants.as_ref().and_then(|r| r.str("GachaLogBusType")) == Some("ak_gacha_log");
    let bulletins = package.and_then(dtnext_rules::web_portal::bulletins);
    if game_address.ip().is_loopback() {
        state.with_web_portal(
            cfg.communication_channel_dir.as_deref(),
            channel_supported,
            gacha_supported,
            bulletins,
        )
    } else {
        state
    }
}
