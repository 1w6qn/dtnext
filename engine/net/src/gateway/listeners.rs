use crate::ServerState;
use dtnext_config::{clock::Clock, Config};
use std::future::Future;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

#[derive(Default)]
pub(crate) struct Endpoint(Option<(u16, Option<String>)>);

impl Endpoint {
    pub(crate) fn enabled(&self) -> bool {
        self.0.is_some()
    }

    fn host_port<'a>(&'a self, request_host: &'a str) -> Option<(&'a str, u16)> {
        let (port, host) = self.0.as_ref()?;
        let host = host.as_deref().unwrap_or(request_host);
        Some((host, *port))
    }

    pub(crate) fn parts<'a>(&'a self, request_host: &'a str) -> Option<(&'a str, u16)> {
        let (host, port) = self.host_port(request_host)?;
        let host = if host.is_empty() { request_host } else { host };
        (!host.is_empty()).then_some((host, port))
    }

    pub(crate) fn address(&self, request_host: &str) -> Option<String> {
        let (host, port) = self.host_port(request_host)?;
        let ip = host.trim_start_matches('[').trim_end_matches(']');
        if let Ok(ip) = ip.parse::<IpAddr>() {
            return Some(SocketAddr::new(ip, port).to_string());
        }
        hostname(host, port)
    }

    // 自走棋沿用不带方括号的主机名格式。
    pub(crate) fn hostname(&self, request_host: &str) -> Option<String> {
        let (host, port) = self.host_port(request_host)?;
        hostname(host, port)
    }
}

fn hostname(host: &str, port: u16) -> Option<String> {
    (!host.is_empty() && host.len() <= 253
        && host.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-')))
        .then(|| format!("{host}:{port}"))
}

async fn bind_ports(ip: IpAddr, configured: Option<&str>, ports: impl IntoIterator<Item = u16>) -> io::Result<TcpListener> {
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

pub(super) const MAX_CLIENTS: usize = 512;

pub(crate) async fn accept(listener: &TcpListener) -> io::Result<(TcpStream, SocketAddr)> {
    use io::ErrorKind::{ConnectionAborted, ConnectionReset, Interrupted};

    loop {
        match listener.accept().await {
            // 对端在 accept 完成前断开，不应终止监听及同一任务下的所有会话。
            Err(err) if matches!(err.kind(), ConnectionAborted | ConnectionReset | Interrupted) => {
                tokio::task::yield_now().await;
            }
            result => return result,
        }
    }
}

pub(super) struct GameListener {
    service: Service,
    socket: TcpListener,
    pub(super) address: SocketAddr,
}

impl GameListener {
    pub(super) async fn run<F>(
        self,
        mut connection: impl FnMut(TcpStream, SocketAddr) -> F,
        background: impl Future<Output = io::Result<()>>,
    ) -> io::Result<()>
    where
        F: Future<Output = io::Result<()>> + Send + 'static,
    {
        let service = self.service;
        tracing::info!(?service, address = %self.address, "TCP listener ready");
        let clients = Arc::new(Semaphore::new(MAX_CLIENTS));
        let mut tasks = JoinSet::new();
        tokio::pin!(background);
        loop {
            tokio::select! {
                accepted = accept(&self.socket) => {
                    let (socket, peer) = accepted?;
                    let Ok(permit) = Arc::clone(&clients).try_acquire_owned() else { continue };
                    let session = connection(socket, peer);
                    tasks.spawn(async move {
                        let _permit = permit;
                        if let Err(error) = session.await {
                            tracing::debug!(?service, %peer, %error, "TCP connection closed");
                        }
                    });
                }
                result = &mut background => return result,
                _ = tasks.join_next(), if !tasks.is_empty() => {}
            }
        }
    }
}

pub struct GameListeners(Vec<GameListener>);

impl GameListeners {
    pub fn start(self, clock: Clock, state: &Arc<ServerState>) -> JoinSet<()> {
        let mut tasks = JoinSet::new();
        for listener in self.0 {
            let state = Arc::clone(state);
            tasks.spawn(async move {
                let service = listener.service;
                if let Err(error) = listener.serve(clock, state).await {
                    tracing::warn!(?service, %error, "TCP listener stopped");
                }
            });
        }
        tasks
    }
}

macro_rules! game_services {
    ($($service:ident => $module:ident $(.$endpoint:ident)? ($listen:ident, $host:ident, $ports:expr);)+) => {
        #[derive(Debug, Clone, Copy)]
        enum Service {
            $($service,)+
        }

        impl GameListener {
            async fn serve(self, clock: Clock, state: Arc<ServerState>) -> io::Result<()> {
                match self.service {
                    $(Service::$service => super::$module::serve(self, clock, state).await,)+
                }
            }
        }

        impl GameListeners {
            pub async fn bind(ip: IpAddr, cfg: &Config, state: &mut ServerState) -> io::Result<Self> {
                let mut listeners = Vec::new();
                $(
                    let service = Service::$service;
                    state.$module$(.$endpoint)? = match bind_ports(ip, cfg.$listen.as_deref(), $ports).await {
                        Ok(socket) => {
                            let address = socket.local_addr()?;
                            listeners.push(GameListener { service, socket, address });
                            Endpoint(Some((address.port(), cfg.$host.clone())))
                        }
                        Err(error) => {
                            tracing::warn!(?service, %error, "TCP listener unavailable");
                            Endpoint::default()
                        }
                    };
                )+
                Ok(Self(listeners))
            }
        }
    };
}

game_services! {
    ArkHub => arkhub.endpoint(arkhub_listen, arkhub_host, 30000..30050);
    AutoChess => autochess(autochess_listen, autochess_host, 30050..30100);
    EnemyDuel => enemy_duel.endpoint(enemy_duel_listen, enemy_duel_host, [8543, 0]);
    Multiplay => multiplay.endpoint(multiplay_listen, multiplay_host, [0]);
    MultiplayV3 => multiplay_v3.endpoint(multiplay_v3_listen, multiplay_v3_host, [8544, 0]);
}
