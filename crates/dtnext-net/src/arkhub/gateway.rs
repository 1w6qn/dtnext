use super::{exchange, multiplayer, pheromone, scene, Packet, Session, MAX_CONNECTIONS};
use crate::{AuthMode, ServerState};
use rand::{rngs::OsRng, RngCore};
use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const RECONNECT_TTL: Duration = Duration::from_secs(300);

#[derive(Default)]
pub(crate) struct Gateway {
    port: u16,
    host: Option<String>,
    reconnect: Mutex<HashMap<String, Reconnect>>,
    pub(super) exchanges: Mutex<BTreeMap<(String, String), exchange::Offer>>,
    pub(super) duels: Mutex<multiplayer::Duels>,
    pub(super) pheromones: Mutex<BTreeMap<u64, pheromone::Spawn>>,
}

struct Reconnect {
    expires: Instant,
    session: Session,
    sender: Option<mpsc::Sender<Packet>>,
}

impl Reconnect {
    fn connected(&self) -> bool {
        self.sender
            .as_ref()
            .is_some_and(|sender| !sender.is_closed())
    }
}

impl Session {
    fn login(state: &ServerState, uid: &str, token: &str) -> Option<Self> {
        let source_session = if state.auth_mode == AuthMode::Managed {
            Some(state.accounts.as_ref()?.game_session(uid, token)?)
        } else {
            state.authenticate(Some(uid), Some(token))?;
            None
        };
        Some(Self {
            uid: uid.to_owned(),
            source_session,
            ..Self::default()
        })
    }
}

impl Gateway {
    pub(crate) fn new(port: u16, host: Option<String>) -> Self {
        Self {
            port,
            host,
            ..Self::default()
        }
    }

    pub(crate) fn battle_expire(&self, uid: &str, now: i64) -> Option<i64> {
        self.duels.lock().ok()?.battle_expire(uid, now)
    }

    pub(super) fn address<'a>(&'a self, request_host: &'a str) -> Option<(&'a str, u16)> {
        let host = self
            .host
            .as_deref()
            .filter(|host| !host.is_empty())
            .unwrap_or(request_host);
        (self.port != 0 && !host.is_empty()).then_some((host, self.port))
    }

    pub(super) fn authenticate(
        &self,
        state: &ServerState,
        uid: &str,
        token: &str,
        login: bool,
    ) -> Option<Session> {
        let initial = if login {
            Some(Session::login(state, uid, token)?)
        } else {
            None
        };
        let now = Instant::now();
        let mut reconnect = self.reconnect.lock().ok()?;
        reconnect.retain(|_, entry| entry.expires > now);
        let mut session = if let Some(session) = initial {
            session
        } else {
            let entry = reconnect.get(uid)?;
            if entry.session.token != token {
                return None;
            }
            entry.session.clone()
        };
        if !session.source_session_active() {
            return None;
        }
        if !reconnect.contains_key(uid) && reconnect.len() >= MAX_CONNECTIONS * 2 {
            let expired_first = reconnect
                .iter()
                .min_by_key(|(_, entry)| entry.expires)?
                .0
                .clone();
            reconnect.remove(&expired_first);
        }
        let mut rng = OsRng;
        session.token = format!("{:016x}{:016x}", rng.next_u64(), rng.next_u64());

        reconnect.insert(
            uid.to_string(),
            Reconnect {
                session: session.clone(),
                expires: now + RECONNECT_TTL,
                sender: None,
            },
        );
        Some(session)
    }

    pub(super) fn current(&self, session: &Session) -> bool {
        session.source_session_active() && self.refresh(session, None)
    }

    pub(super) fn publish(&self, session: &Session, sender: &mpsc::Sender<Packet>) -> bool {
        self.refresh(session, Some(sender))
    }

    fn refresh(&self, session: &Session, sender: Option<&mpsc::Sender<Packet>>) -> bool {
        let Ok(mut reconnect) = self.reconnect.lock() else {
            return false;
        };
        let Some(entry) = reconnect.get_mut(&session.uid) else {
            return false;
        };
        if entry.session.token != session.token {
            return false;
        }

        if let Some(sender) = sender {
            entry.session.clone_from(session);
            entry.sender = Some(sender.clone());
        }
        entry.expires = Instant::now() + RECONNECT_TTL;
        true
    }

    pub(super) fn peers(&self, session: &Session) -> Vec<Session> {
        let Ok(reconnect) = self.reconnect.lock() else {
            return Vec::new();
        };
        reconnect
            .values()
            .filter(|entry| {
                entry.session.uid != session.uid
                    && entry.session.entered
                    && entry.session.map_id == session.map_id
                    && entry.session.scene.room == session.scene.room
                    && entry.connected()
            })
            .map(|entry| entry.session.clone())
            .collect()
    }

    pub(super) fn private_room(&self, id: Option<u32>, code: &str) -> Option<scene::Room> {
        let reconnect = self.reconnect.lock().ok()?;
        reconnect.values().find_map(|entry| {
            let room = &entry.session.scene.room;
            (entry.session.entered
                && entry.session.map_id == scene::HALL_MAP_ID
                && id.is_none_or(|id| room.id == id)
                && !code.is_empty()
                && room.code.eq_ignore_ascii_case(code)
                && entry.connected())
            .then(|| room.clone())
        })
    }

    pub(super) fn public_room(&self, map: i32, exclude: Option<u32>) -> scene::Room {
        let mut count = BTreeMap::<u32, usize>::new();
        if let Ok(sessions) = self.reconnect.lock() {
            for entry in sessions.values().filter(|entry| {
                entry.session.entered
                    && entry.session.map_id == map
                    && entry.session.scene.room.owner.is_empty()
                    && entry.connected()
            }) {
                *count.entry(entry.session.scene.room.id).or_default() += 1;
            }
        }
        let line = (1..)
            .find(|id| Some(*id) != exclude && count.get(id).copied().unwrap_or_default() < 30)
            .unwrap_or(1);
        scene::Room::public(line)
    }

    pub(super) fn connected_hall_session(&self, uid: &str) -> Option<Session> {
        let reconnect = self.reconnect.lock().ok()?;
        let entry = reconnect.get(uid)?;
        (entry.session.entered && entry.session.map_id == scene::HALL_MAP_ID && entry.connected())
            .then(|| entry.session.clone())
    }

    pub(super) fn hall_room(&self, uid: &str) -> Option<scene::Room> {
        self.connected_hall_session(uid)
            .map(|session| session.scene.room)
    }

    pub(super) fn notify(&self, uid: &str, packet: Packet) {
        if let Ok(sessions) = self.reconnect.lock() {
            if let Some(sender) = sessions.get(uid).and_then(|entry| entry.sender.as_ref()) {
                let _ = sender.try_send(packet);
            }
        }
    }

    pub(super) fn peer(&self, session: &Session, unit_id: u64) -> Option<Session> {
        self.peers(session)
            .into_iter()
            .find(|peer| scene::unit_id(&peer.uid) == unit_id)
    }
}
