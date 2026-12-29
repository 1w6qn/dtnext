//! 由大厅锁串行化成员与匹配变更。连接由网络层持有，不能存入检查点。

mod queue;
mod restore;
mod room;

use std::collections::BTreeMap;
use std::time::Duration;

use dtnext_multiplay_types::{Squad, ID};
use rand::{rngs::OsRng, seq::SliceRandom, Rng};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::time::Instant;

const MAX_ROOMS: usize = 1024;
const MATCH_WAIT: Duration = Duration::from_secs(120);
const PRIVATE_ROOM_TIME: Duration = Duration::from_secs(180);
const MATCH_CONNECTION_TIME: Duration = Duration::from_secs(15);
const MATCH_ROOM_TIME: Duration = Duration::from_secs(120);

/// 网络层在处理下一条命令前取走同一把锁下产生的事件。
pub enum Effect {
    Status,
    StatusFor(String),
    Ack {
        uid: String,
        message: u32,
    },
    Kick {
        uid: Option<String>,
        operation: i8,
    },
    Chat {
        uid: String,
        operation: i8,
        param: i32,
    },
    StartScene,
    SceneStarted(String),
}

pub enum Command {
    Status,
    Leave,
    SquadChange {
        operation: i8,
        index: i8,
        squad: String,
    },
    Ready(bool),
    StartScene,
    Chat {
        operation: i8,
        param: i32,
    },
    Kick(String),
    Setting(String),
    Ignore,
}

#[derive(Deserialize, Serialize)]
pub struct Member {
    profile: Value,
    token: String,
    position: i32,
    squads: Vec<Option<Squad>>,
    confirmed: Option<usize>,
    ready: bool,
    #[serde(skip)]
    connection: Option<u64>,
    // 数值是首次接入或断线的计时起点；在线匹配席使用大厅共用的持久心跳。
    #[serde(with = "crate::time_codec::option")]
    last_seen: Option<Instant>,
}

impl Member {
    fn new(profile: Value, position: i32, stage: &str) -> Self {
        let group = stage.rsplit_once('_').map_or(stage, |(group, _)| group);
        let squads = Vec::deserialize(&profile["squads"][group]).unwrap_or_default();
        Self {
            profile,
            token: crate::random_token(),
            position,
            squads,
            confirmed: None,
            ready: false,
            connection: None,
            last_seen: Some(Instant::now()),
        }
    }

    pub fn position(&self) -> i32 {
        self.position
    }
    pub fn squads(&self) -> &[Option<Squad>] {
        &self.squads
    }
    pub fn confirmed(&self) -> Option<usize> {
        self.confirmed
    }
    pub fn ready(&self) -> bool {
        self.ready
    }
    pub fn connection(&self) -> Option<u64> {
        self.connection
    }

    fn squad_index(&self, index: i8, squad: &str) -> Option<usize> {
        if squad.is_empty() {
            let index = usize::try_from(index).ok()?;
            self.squads.get(index)?.as_ref()?;
            return Some(index);
        }
        let requested = serde_json::from_slice::<Squad>(squad.as_bytes()).ok()?;
        self.squads.iter().position(|saved| {
            saved.as_ref().is_some_and(|saved| {
                saved
                    .squad
                    .iter()
                    .map(|item| item.inst_id)
                    .eq(requested.squad.iter().map(|item| item.inst_id))
            })
        })
    }

    pub fn owner_info(&self) -> String {
        json!({
            "nickname":self.profile["nickName"], "level":self.profile["level"],
            "serverName":self.profile["serverName"], "lastOnlineTs":self.profile["lastOnlineTs"],
            "avatar":self.profile["avatar"],
        })
        .to_string()
    }
}

#[derive(Deserialize, Serialize)]
pub struct Room {
    id: String,
    stage: String,
    owner: String,
    public: bool,
    matched: bool,
    members: BTreeMap<String, Member>,
    in_scene: bool,
    closed: bool,
    address: String,
    #[serde(with = "crate::time_codec")]
    deadline: Instant,
    deadline_ts: i32,
    #[serde(skip)]
    effects: Vec<Effect>,
}

#[derive(Deserialize, Serialize)]
struct Queued {
    profile: Value,
    address: String,
    choices: Vec<(String, i32)>,
    #[serde(with = "crate::time_codec")]
    expires: Instant,
}

#[derive(Default, Deserialize, Serialize)]
pub struct Lobby {
    rooms: BTreeMap<String, Room>,
    queue: BTreeMap<String, Queued>,
}

impl Lobby {
    pub fn rooms_mut(&mut self) -> &mut BTreeMap<String, Room> {
        &mut self.rooms
    }

    pub fn rooms(&self) -> &BTreeMap<String, Room> {
        &self.rooms
    }

    pub fn prune(&mut self) {
        self.rooms.retain(|_, room| !room.closed);
    }

    pub fn create(
        &mut self,
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        stage: &str,
        position: i32,
        public: bool,
    ) -> Value {
        if activity != ID || !matches!(position, 1 | 2) {
            return team_reply(3, Value::Null);
        }
        if let Some(room) = self.rooms.values().find(|room| room.contains(uid)) {
            return if room.owner == uid && !room.matched && room.stage == stage && !room.in_scene {
                team_reply(0, room.ticket_for(uid))
            } else {
                team_reply(3, Value::Null)
            };
        }
        if self.rooms.len() >= MAX_ROOMS {
            return team_reply(2, Value::Null);
        }
        self.queue.remove(uid);
        let id = self.room_id();
        let room = Room::new(
            id.clone(),
            uid,
            address,
            stage.to_owned(),
            position,
            profile,
            public,
            false,
        );
        let reply = team_reply(0, room.ticket_for(uid));
        self.rooms.insert(id, room);
        reply
    }

    pub fn join(
        &mut self,
        uid: &str,
        activity: &str,
        team: &str,
        profile: Value,
        eligible: &Value,
    ) -> Value {
        if activity != ID
            || self
                .rooms
                .iter()
                .any(|(id, room)| id != team && room.contains(uid))
        {
            return team_reply(1, Value::Null);
        }
        let Some(room) = self
            .rooms
            .get_mut(team)
            .filter(|room| !room.matched && room.active())
        else {
            return team_reply(3, Value::Null);
        };
        if room.members.contains_key(uid) {
            return team_reply(0, room.ticket_for(uid));
        }
        if room.in_scene || room.members.len() != 1 {
            return team_reply(6, Value::Null);
        }
        if eligible[&room.stage]["unlocked"] != true {
            return team_reply(5, Value::Null);
        }
        if eligible[&room.stage]["hasSquad"] != true {
            return team_reply(4, Value::Null);
        }
        room.add(uid, profile);
        let reply = team_reply(0, room.ticket_for(uid));
        self.queue.remove(uid);
        reply
    }

    pub fn query(&mut self, uid: &str, activity: &str, leave: bool) -> Value {
        if activity != ID {
            return team_reply(1, Value::Null);
        }
        if leave {
            self.queue.remove(uid);
            for room in self.rooms.values_mut() {
                if room.matched && room.contains(uid) && !room.in_scene {
                    room.close();
                }
            }
            return team_reply(0, Value::Null);
        }
        if let Some(room) = self
            .rooms
            .values()
            .find(|room| room.matched && room.contains(uid))
        {
            return team_reply(0, room.ticket_for(uid));
        }
        let waiting = self.queue.get(uid).is_some_and(|entry| Instant::now() < entry.expires);
        team_reply(if waiting { 0 } else { 2 }, Value::Null)
    }

    pub fn friend_teams(&self, activity: &str, friends: &[String]) -> Value {
        if activity != ID {
            return Value::Array(Vec::new());
        }
        Value::Array(self
            .rooms
            .values()
            .filter(|room| room.active()
                && room.public
                && !room.in_scene
                && room.members.len() == 1
                && friends.contains(&room.owner))
            .map(Room::friend_item)
            .collect())
    }

    fn room_id(&self) -> String {
        loop {
            let id = OsRng.gen_range(10_000_000..100_000_000).to_string();
            if !self.rooms.contains_key(&id) {
                return id;
            }
        }
    }
}

pub fn team_reply(result: i32, team: Value) -> Value {
    json!({"result":result,"team":team})
}
