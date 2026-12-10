use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use dtnext_clock::Clock;
use dtnext_config::Config;
use dtnext_net::{arkhub, autochess, enemy_duel, multiplay, multiplay_v3, ServerState};
use tokio::net::TcpListener;
use tokio::task::JoinSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Service {
    ArkHub,
    AutoChess,
    EnemyDuel,
    Multiplay,
    MultiplayV3,
}

use Service::*;

async fn bind_ports(
    ip: IpAddr,
    configured: Option<&str>,
    ports: impl IntoIterator<Item = u16>,
) -> io::Result<TcpListener> {
    if let Some(address) = configured {
        return TcpListener::bind(address).await;
    }
    for port in ports {
        match TcpListener::bind(SocketAddr::new(ip, port)).await {
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => continue,
            result => return result,
        }
    }
    Err(io::ErrorKind::AddrInUse.into())
}

struct BoundListener {
    service: Service,
    socket: TcpListener,
    port: u16,
}

pub struct GameListeners(Vec<BoundListener>);

impl GameListeners {
    pub async fn bind(ip: IpAddr, cfg: &Config) -> io::Result<Self> {
        let mut sockets = Vec::new();
        for service in [ArkHub, AutoChess, EnemyDuel, Multiplay, MultiplayV3] {
            if service == Multiplay && cfg.multiplay_authority.is_some() {
                continue;
            }
            let bound = match service {
                ArkHub => bind_ports(ip, cfg.arkhub_listen.as_deref(), 30000..30050).await,
                AutoChess => bind_ports(ip, cfg.autochess_listen.as_deref(), 30050..30100).await,
                EnemyDuel => bind_ports(ip, cfg.enemy_duel_listen.as_deref(), [8543, 0]).await,
                Multiplay => bind_ports(ip, cfg.multiplay_listen.as_deref(), [0]).await,
                MultiplayV3 => bind_ports(ip, cfg.multiplay_v3_listen.as_deref(), [8544, 0]).await,
            };
            match bound {
                Ok(socket) => {
                    let port = socket.local_addr()?.port();
                    sockets.push(BoundListener {
                        service,
                        socket,
                        port,
                    });
                }
                Err(error) => tracing::warn!(?service, %error, "TCP listener unavailable"),
            }
        }
        Ok(Self(sockets))
    }

    pub fn advertise(&self, state: ServerState, cfg: &Config) -> ServerState {
        let port = |service| {
            self.0
                .iter()
                .find(|entry| entry.service == service)
                .map(|entry| entry.port)
        };
        state
            .with_arkhub(port(ArkHub).unwrap_or_default(), cfg.arkhub_host.clone())
            .with_autochess(port(AutoChess), cfg.autochess_host.clone())
            .with_enemy_duel(port(EnemyDuel), cfg.enemy_duel_host.clone())
            .with_multiplay(
                cfg.multiplay_authority
                    .as_ref()
                    .map(|authority| authority.native_port)
                    .or_else(|| port(Multiplay)),
                cfg.multiplay_host.clone(),
            )
            .with_multiplay_v3(port(MultiplayV3), cfg.multiplay_v3_host.clone())
    }

    pub fn start(self, clock: Clock, state: &Arc<ServerState>) -> JoinSet<()> {
        let mut tasks = JoinSet::new();
        for BoundListener {
            service, socket, ..
        } in self.0
        {
            let state = Arc::clone(state);
            tasks.spawn(async move {
                let result = match service {
                    ArkHub => arkhub::serve(socket, clock, state).await,
                    AutoChess => autochess::serve(socket, clock, state).await,
                    EnemyDuel => enemy_duel::serve(socket, clock, state).await,
                    Multiplay => multiplay::serve(socket, clock, state).await,
                    MultiplayV3 => multiplay_v3::serve(socket, clock, state).await,
                };
                if let Err(error) = result {
                    tracing::warn!(?service, %error, "TCP listener stopped");
                }
            });
        }
        tasks
    }
}
