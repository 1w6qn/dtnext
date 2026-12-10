//! Versioned localhost control plane of the standalone V1 authority. The
//! original player-facing TCP wire is served separately, without RPC frames.
use std::collections::BTreeMap;
use std::io;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dtnext_clock::Clock;
use dtnext_match::{Delivery, Work};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use subtle::ConstantTimeEq;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::Semaphore,
    task::JoinSet,
    time::{self, Instant},
};
use zeroize::Zeroizing;

use super::{connection, Gateway};

const VERSION: u32 = 1;
const MAX_RPC: usize = 8 * 1024 * 1024;
const MAX_LEASE: usize = 32;
const LEASE_TIME: Duration = Duration::from_secs(20);
const TIMEOUT: Duration = Duration::from_secs(4);

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Create {
        uid: String,
        activity: String,
        address: String,
        profile: Value,
        stage: String,
        position: i32,
        public: bool,
    },
    Join {
        uid: String,
        activity: String,
        team: String,
        profile: Value,
        eligible: Value,
    },
    Queue {
        uid: String,
        activity: String,
        address: String,
        profile: Value,
        pairs: Value,
    },
    Query {
        uid: String,
        activity: String,
        leave: bool,
    },
    Friends {
        activity: String,
        friends: Vec<String>,
    },
    Battle {
        uid: String,
        activity: String,
        scene: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Control {
    Call { request: Request },
    Lease { limit: usize },
    Ack { lease: String, applied: bool },
    Health,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u32,
    body: Control,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Offer {
    pub lease: String,
    pub uid: String,
    pub args: Value,
}

pub(super) struct Remote {
    endpoint: SocketAddr,
    secret: Zeroizing<[u8; 32]>,
}

pub fn read_authority_secret(env: &str) -> anyhow::Result<[u8; 32]> {
    let value = Zeroizing::new(
        std::env::var(env).map_err(|_| anyhow::anyhow!("multiplay authority secret is not set"))?,
    );
    anyhow::ensure!(
        value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "multiplay authority secret must be 32 bytes encoded as 64 hex digits"
    );
    let mut bytes = [0; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)?;
    }
    anyhow::ensure!(
        !bool::from(bytes.ct_eq(&[0; 32])),
        "multiplay authority secret cannot be zero"
    );
    Ok(bytes)
}

fn loopback(endpoint: SocketAddr) -> anyhow::Result<()> {
    anyhow::ensure!(
        endpoint.ip().is_loopback() && endpoint.port() != 0,
        "multiplay authority control requires an explicit loopback address and nonzero port"
    );
    Ok(())
}

impl Remote {
    pub fn new(endpoint: SocketAddr, secret: [u8; 32]) -> anyhow::Result<Self> {
        loopback(endpoint)?;
        anyhow::ensure!(
            !bool::from(secret.ct_eq(&[0; 32])),
            "multiplay authority secret cannot be zero"
        );
        Ok(Self {
            endpoint,
            secret: Zeroizing::new(secret),
        })
    }

    pub async fn call(&self, request: Request) -> io::Result<Value> {
        self.send(Control::Call { request }).await
    }

    pub async fn send(&self, body: Control) -> io::Result<Value> {
        time::timeout(TIMEOUT, async {
            let bytes = serde_json::to_vec(&Envelope {
                version: VERSION,
                body,
            })
            .map_err(io::Error::other)?;
            let mut socket = TcpStream::connect(self.endpoint).await?;
            socket.set_nodelay(true)?;
            socket.write_all(&*self.secret).await?;
            write_packet(&mut socket, &bytes).await?;
            let bytes = packet(&mut socket).await?;
            let response: Value = dtnext_json::from_slice(&bytes).map_err(io::Error::other)?;
            if response["version"] != VERSION || response["ok"] != true {
                return Err(io::Error::other(
                    "multiplay authority rejected control request",
                ));
            }
            Ok(response["value"].clone())
        })
        .await?
    }
}

struct ControlState {
    gateway: Arc<Gateway>,
    leases: Mutex<BTreeMap<String, (Instant, Delivery)>>,
    clock: Clock,
    frozen_time: Option<i64>,
    native_port: u16,
}

impl ControlState {
    fn handle(&self, body: Control) -> io::Result<Value> {
        if self.gateway.lobby().fenced {
            return Err(io::Error::other("Multiplay authority is fenced"));
        }
        match body {
            Control::Call { request } => self.gateway.dispatch(request),
            Control::Health => {
                Ok(json!({"native_port": self.native_port, "frozen_time": self.frozen_time}))
            }
            Control::Ack { lease, applied } => {
                let mut leases = self
                    .leases
                    .lock()
                    .map_err(|_| io::Error::other("multiplay lease lock failed"))?;
                if let Some((_, delivery)) = leases.remove(&lease) {
                    self.gateway.delivered(&delivery, applied)?;
                }
                // A missing lease can mean ACK loss or expiry; the shard
                // receipt remains authoritative and replay is safe.
                Ok(Value::Null)
            }
            Control::Lease { limit } => {
                let mut leases = self
                    .leases
                    .lock()
                    .map_err(|_| io::Error::other("multiplay lease lock failed"))?;
                let now = Instant::now();
                leases.retain(|_, (expires, delivery)| {
                    if now < *expires {
                        return true;
                    }
                    let _ = self.gateway.delivered(delivery, false);
                    false
                });
                let available = MAX_LEASE.saturating_sub(leases.len()).min(limit);
                let mut offers = Vec::new();
                for work in self
                    .gateway
                    .tick(self.clock.server_time_seconds(), available)
                {
                    match work {
                        Work::Prepare(preparation) => {
                            let result = preparation.persist();
                            self.gateway.prepared(&preparation, result.is_ok());
                            if let Err(error) = result {
                                tracing::warn!(%error, "multiplay outbox prepare failed");
                            }
                        }
                        Work::Apply(delivery) => {
                            let lease = loop {
                                let id =
                                    format!("{:016x}{:016x}", OsRng.next_u64(), OsRng.next_u64());
                                if !leases.contains_key(&id) {
                                    break id;
                                }
                            };
                            offers.push(Offer {
                                lease: lease.clone(),
                                uid: delivery.uid.clone(),
                                args: delivery.args.clone(),
                            });
                            leases.insert(lease, (now + LEASE_TIME, delivery));
                        }
                    }
                }
                let mut bytes = 0usize;
                offers.retain(|offer| {
                    // A bounded packet can always carry a single native outcome.
                    // Return excess offers to the retry queue instead of losing them.
                    let cost = serde_json::to_vec(offer)
                        .map(|encoded| encoded.len() + 1)
                        .unwrap_or(MAX_RPC);
                    if bytes.saturating_add(cost) + 128 > MAX_RPC {
                        if let Some((_, delivery)) = leases.remove(&offer.lease) {
                            let _ = self.gateway.delivered(&delivery, false);
                        }
                        return false;
                    }
                    bytes += cost;
                    true
                });
                serde_json::to_value(offers).map_err(io::Error::other)
            }
        }
    }
}

async fn packet(socket: &mut TcpStream) -> io::Result<Vec<u8>> {
    let len = socket.read_u32().await? as usize;
    if len == 0 || len > MAX_RPC {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = vec![0; len];
    socket.read_exact(&mut bytes).await?;
    Ok(bytes)
}

async fn write_packet(socket: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
    if bytes.len() > MAX_RPC {
        return Err(io::ErrorKind::InvalidData.into());
    }
    socket.write_u32(bytes.len() as u32).await?;
    socket.write_all(bytes).await
}

async fn control_connection(
    mut socket: TcpStream,
    state: Arc<ControlState>,
    secret: Arc<Zeroizing<[u8; 32]>>,
) -> io::Result<()> {
    socket.set_nodelay(true)?;
    let mut presented = Zeroizing::new([0; 32]);
    socket.read_exact(&mut *presented).await?;
    if !bool::from(presented.ct_eq(&**secret)) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let bytes = packet(&mut socket).await?;
    let packet: Envelope = dtnext_json::from_slice(&bytes).map_err(io::Error::other)?;
    if packet.version != VERSION {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let result = tokio::task::spawn_blocking(move || state.handle(packet.body))
        .await
        .map_err(io::Error::other)?;
    let response = match result {
        Ok(value) => json!({"version": VERSION, "ok": true, "value": value}),
        Err(_) => json!({"version": VERSION, "ok": false}),
    };
    write_packet(
        &mut socket,
        &serde_json::to_vec(&response).map_err(io::Error::other)?,
    )
    .await
}

pub async fn run_authority(
    native: SocketAddr,
    control: SocketAddr,
    path: &Path,
    secret: [u8; 32],
    frozen_time: Option<i64>,
) -> anyhow::Result<()> {
    loopback(control)?;
    anyhow::ensure!(
        native.port() != 0 && native.port() != control.port(),
        "multiplay native listener needs its own nonzero stable port"
    );
    anyhow::ensure!(
        path.is_absolute(),
        "multiplay authority state requires an absolute path"
    );
    anyhow::ensure!(
        !bool::from(secret.ct_eq(&[0; 32])),
        "multiplay authority secret cannot be zero"
    );
    let secret = Arc::new(Zeroizing::new(secret));
    let native_listener = TcpListener::bind(native).await?;
    let control_listener = TcpListener::bind(control).await?;
    let gateway = Arc::new(Gateway::new(Some(native.port()), None).with_outbox(Some(path))?);
    let clock = Clock::new(frozen_time);
    let state = Arc::new(ControlState {
        gateway: gateway.clone(),
        leases: Mutex::default(),
        clock,
        frozen_time,
        native_port: native.port(),
    });
    let clients = Arc::new(Semaphore::new(512));
    let control_clients = Arc::new(Semaphore::new(16));
    let mut tick = time::interval(Duration::from_millis(50));
    tick.set_missed_tick_behavior(time::MissedTickBehavior::Skip);
    let mut tasks = JoinSet::new();
    eprintln!("Multiplay V1 authority ready: native={native}, control={control}");
    loop {
        tokio::select! {
            pair = native_listener.accept() => {
                let (socket, _) = pair?;
                let Ok(permit) = clients.clone().try_acquire_owned() else { continue };
                let gateway = gateway.clone();
                tasks.spawn(async move { let _permit = permit; let _ = connection(socket, &gateway, clock).await; });
            }
            pair = control_listener.accept() => {
                let (socket, peer) = pair?;
                if !peer.ip().is_loopback() { continue }
                let Ok(permit) = control_clients.clone().try_acquire_owned() else { continue };
                let state = state.clone();
                let secret = secret.clone();
                tasks.spawn(async move { let _permit = permit; let _ = time::timeout(TIMEOUT, control_connection(socket, state, secret)).await; });
            }
            _ = tick.tick() => {
                let worker = gateway.clone();
                tokio::task::spawn_blocking(move || worker.tick(clock.server_time_seconds(), 0)).await?;
                anyhow::ensure!(!gateway.lobby().fenced, "Multiplay authority stopped after a failed checkpoint");
            }
            _ = tasks.join_next(), if !tasks.is_empty() => {}
            signal = tokio::signal::ctrl_c() => { signal?; return Ok(()) }
        }
    }
}
