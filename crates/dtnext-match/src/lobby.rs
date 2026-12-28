//! 由大厅锁串行化成员与匹配变更。连接由网络层持有，不能存入检查点。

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

impl Room {
    fn new(
        id: String,
        uid: &str,
        address: String,
        stage: String,
        position: i32,
        profile: Value,
        public: bool,
        matched: bool,
    ) -> Self {
        let wait = if matched {
            MATCH_ROOM_TIME
        } else {
            PRIVATE_ROOM_TIME
        };
        let member = Member::new(profile, position, &stage);
        Self {
            id,
            stage,
            owner: uid.to_owned(),
            public,
            matched,
            address,
            members: BTreeMap::from([(uid.to_owned(), member)]),
            in_scene: false,
            closed: false,
            deadline: Instant::now() + wait,
            deadline_ts: 0,
            effects: Vec::new(),
        }
    }

    fn battle_open(&self, now: i64) -> bool {
        self.members.values().all(|member| {
            let bounds = &member.profile["activityPlayWindow"];
            bounds[0].as_i64().zip(bounds[1].as_i64())
                .is_some_and(|(start, end)| start > 0 && (start..=end).contains(&now))
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn stage(&self) -> &str {
        &self.stage
    }
    pub fn owner(&self) -> &str {
        &self.owner
    }
    pub fn address(&self) -> &str {
        &self.address
    }
    pub fn matched(&self) -> bool {
        self.matched
    }
    pub fn in_scene(&self) -> bool {
        self.in_scene
    }
    pub fn closed(&self) -> bool {
        self.closed
    }
    pub fn deadline_ts(&self) -> i32 {
        self.deadline_ts
    }
    pub fn members(&self) -> &BTreeMap<String, Member> {
        &self.members
    }

    fn active(&self) -> bool {
        if self.closed || self.in_scene {
            return !self.closed;
        }
        let now = Instant::now();
        now < self.deadline
            && !self.members.iter().any(|(uid, member)| {
                (self.matched || uid == &self.owner) && self.member_expired(member, now)
            })
    }

    pub fn contains(&self, uid: &str) -> bool {
        self.members.contains_key(uid) && self.active()
    }

    fn add(&mut self, uid: &str, profile: Value) {
        let position = 3 - self.members[&self.owner].position;
        self.members
            .insert(uid.to_owned(), Member::new(profile, position, &self.stage));
        self.effects.push(Effect::Status);
    }

    fn brief(&self) -> Value {
        json!({
            "teamId":self.id, "teamName":self.id, "stage":self.stage,
            "state":if self.in_scene {3} else {1},
            "positions":self.members.values().map(Member::position).collect::<Vec<_>>(),
            "ownerInfo":self.members[&self.owner].owner_info(),
        })
    }

    fn ticket_for(&self, uid: &str) -> Value {
        json!({"brief":self.brief(), "teamId":self.id, "serverAddress":self.address,
            "serverToken":self.members[uid].token})
    }

    fn friend_item(&self) -> Value {
        let profile = &self.members[&self.owner].profile;
        json!({"nickName":profile["nickName"],"nickNumber":profile["nickNumber"],
            "uid":self.owner,"level":profile["level"],"multiplayerTeam":self.brief()})
    }

    /// 网络层成功排入接入回执后才能绑定连接。
    pub fn authorize(&mut self, uid: &str, token: &str, now: i64) -> bool {
        if !self.active() {
            return false;
        }
        self.refresh_deadline(now);
        self.members
            .get(uid)
            .is_some_and(|member| member.token == token)
    }

    pub fn attach(&mut self, uid: &str, connection: u64) {
        let member = self.members.get_mut(uid).expect("authorized member exists");
        member.last_seen = (!self.matched || self.in_scene).then(Instant::now);
        member.connection = Some(connection);
        self.effects.push(Effect::Status);
    }

    pub fn disconnect(&mut self, uid: &str, connection: u64) {
        if let Some(member) = self
            .members
            .get_mut(uid)
            .filter(|member| member.connection == Some(connection))
        {
            member.connection = None;
            member.last_seen = Some(Instant::now());
            member.ready = false;
            self.effects.push(Effect::Status);
        }
    }

    fn remove(&mut self, uid: &str, kicked: bool) {
        if uid == self.owner || self.matched {
            self.close();
        } else if self.members.remove(uid).is_some() {
            if kicked {
                self.effects.push(Effect::Kick {
                    uid: Some(uid.to_owned()),
                    operation: 1,
                });
            }
            self.effects.push(Effect::Status);
        }
    }

    pub fn close(&mut self) {
        self.effects.push(Effect::Kick {
            uid: None,
            operation: 0,
        });
        self.closed = true;
    }

    pub fn command(&mut self, uid: &str, connection: u64, command: Command) -> Result<(), ()> {
        if !self.active() {
            return Err(());
        }
        let member = self
            .members
            .get_mut(uid)
            .filter(|member| member.connection == Some(connection))
            .ok_or(())?;
        match command {
            Command::Status => self.effects.push(Effect::StatusFor(uid.to_owned())),
            Command::Leave if !self.in_scene => {
                self.effects.push(Effect::Ack {
                    uid: uid.to_owned(),
                    message: 604,
                });
                self.remove(uid, false);
            }
            Command::SquadChange {
                operation,
                index,
                squad,
            } if !self.in_scene => {
                if operation == 1 {
                    member.confirmed = None;
                    member.ready = false;
                } else if operation == 2 {
                    if let Some(index) = member.squad_index(index, &squad) {
                        member.confirmed = Some(index);
                        member.ready = false;
                    }
                }
                self.effects.push(Effect::Ack {
                    uid: uid.to_owned(),
                    message: 614,
                });
                self.effects.push(Effect::Status);
            }
            Command::Ready(ready) if !self.in_scene => {
                member.ready = ready && member.confirmed.is_some();
                self.effects.push(Effect::Status);
                self.effects.push(Effect::StartScene);
            }
            Command::StartScene if self.in_scene => {
                self.effects.push(Effect::SceneStarted(uid.to_owned()));
            }
            Command::StartScene => self.effects.push(Effect::StartScene),
            Command::Chat { operation, param }
                if !self.in_scene && operation == 1 && (0..=8).contains(&param) =>
            {
                self.effects.push(Effect::Chat {
                    uid: uid.to_owned(),
                    operation,
                    param,
                });
            }
            Command::Kick(target)
                if !self.in_scene && !self.matched && uid == self.owner && target != uid =>
            {
                self.remove(&target, true);
            }
            Command::Setting(stage) if stage == self.stage && uid == self.owner => {
                self.effects.push(Effect::Status);
            }
            _ => {}
        }
        Ok(())
    }

    pub fn drain_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub fn scene_squads(&self, now: i64) -> Result<Option<BTreeMap<String, (i32, Squad)>>, ()> {
        if !self.active()
            || !self.battle_open(now)
            || self.in_scene
            || self.members.len() != 2
            || !self
                .members
                .values()
                .all(|member| member.ready && member.connection.is_some())
        {
            return Ok(None);
        }
        let squads = self
            .members
            .iter()
            .map(|(uid, member)| {
                let squad = member.squads.get(member.confirmed?)?.as_ref()?.clone();
                Some((uid.clone(), (member.position, squad)))
            })
            .collect::<Option<BTreeMap<_, _>>>()
            .ok_or(())?;
        Ok(Some(squads))
    }

    pub fn scene_started(&mut self) {
        self.in_scene = true;
    }

    pub fn scene_retired(&mut self, now: i64) {
        self.in_scene = false;
        if self.matched {
            self.closed = true;
            return;
        }
        for member in self.members.values_mut() {
            member.ready = false;
        }
        self.deadline_ts = 0;
        self.deadline = Instant::now() + PRIVATE_ROOM_TIME;
        self.refresh_deadline(now);
        self.effects.push(Effect::Status);
    }

    pub fn tick(&mut self, now: i64) {
        if self.closed || self.in_scene {
            return;
        }
        let instant = Instant::now();
        self.refresh_deadline(now);
        if instant >= self.deadline || !self.battle_open(now) {
            self.close();
            return;
        }
        self.expire_members(instant);
    }

    fn member_expired(&self, member: &Member, instant: Instant) -> bool {
        let max_retry = if self.matched {
            MATCH_CONNECTION_TIME
        } else {
            PRIVATE_ROOM_TIME
        };
        member.connection.is_none()
            && member.last_seen.is_none_or(|since| instant.duration_since(since) >= max_retry)
    }

    fn expire_members(&mut self, instant: Instant) {
        let expired: Vec<_> = self
            .members
            .iter()
            .filter(|(_, member)| self.member_expired(member, instant))
            .map(|(uid, _)| uid.clone())
            .collect();
        for uid in expired {
            self.remove(&uid, false);
            if self.closed {
                break;
            }
        }
    }

    fn refresh_deadline(&mut self, now: i64) {
        if self.deadline_ts == 0 {
            let remaining = self.deadline.saturating_duration_since(Instant::now());
            let seconds = remaining.as_secs() as i64 + i64::from(remaining.subsec_nanos() != 0);
            self.deadline_ts = now
                .saturating_add(seconds)
                .min(i64::from(i32::MAX)) as i32;
        }
    }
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
    pub fn validate_checkpoint(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.rooms.len() <= MAX_ROOMS && self.queue.len() <= MAX_ROOMS,
            "invalid Multiplay lobby capacity"
        );
        for (id, room) in &self.rooms {
            anyhow::ensure!(
                id == &room.id
                    && !room.members.is_empty()
                    && room.members.len() <= 2
                    && room.members.contains_key(&room.owner),
                "invalid Multiplay room membership"
            );
            anyhow::ensure!(
                room.members.values().all(|member| {
                    member
                        .confirmed
                        .is_none_or(|index| member.squads.get(index).is_some_and(Option::is_some))
                }),
                "invalid Multiplay squad confirmation"
            );
        }
        Ok(())
    }
    pub(crate) fn has_online_match(&self) -> bool {
        self.rooms.values().any(|room| {
            room.matched
                && !room.closed
                && !room.in_scene
                && room
                    .members
                    .values()
                    .any(|member| member.connection.is_some())
        })
    }

    pub(crate) fn restore_connections(
        &mut self,
        last_online: Option<Instant>,
    ) -> anyhow::Result<()> {
        self.expire_queue();
        let now = Instant::now();
        for room in self.rooms.values_mut().filter(|r| !r.in_scene && !r.closed) {
            for member in room.members.values_mut() {
                // 恢复相当于大厅连接断开：保留编队，但双方都要重新准备。
                member.ready = false;
                if room.matched && member.last_seen.is_none() {
                    let anchor = last_online
                        .ok_or_else(|| anyhow::anyhow!("missing Multiplay lobby heartbeat"))?;
                    member.last_seen = Some(anchor.min(now));
                }
            }
            // 首次 tick 之前也不能接回已超时的队伍。
            if now >= room.deadline {
                room.close();
            } else {
                room.expire_members(now);
            }
        }
        Ok(())
    }

    /// 恢复时 TCP 监听端点可能已变，排队中的首席同样会提供成房地址。
    pub fn rebind_addresses(
        &mut self,
        resolve: impl Fn(&str) -> Option<String>,
    ) -> anyhow::Result<()> {
        for address in self
            .rooms
            .values_mut()
            .map(|room| &mut room.address)
            .chain(self.queue.values_mut().map(|entry| &mut entry.address))
        {
            *address = resolve(address)
                .ok_or_else(|| anyhow::anyhow!("invalid restored Multiplay endpoint"))?;
        }
        Ok(())
    }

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

    pub fn queue(
        &mut self,
        uid: &str,
        activity: &str,
        address: String,
        profile: Value,
        mut choices: Vec<(String, i32)>,
    ) -> Value {
        choices.sort_unstable();
        choices.dedup();
        if activity != ID {
            return json!({"result":1});
        }
        if let Some(room) = self.rooms.values().find(|room| room.contains(uid)) {
            return json!({"result":i32::from(!room.matched)});
        }
        if self.rooms.len() >= MAX_ROOMS {
            return json!({"result":2});
        }
        let now = Instant::now();
        if let Some((other, common)) = self.find_opponent(uid, &choices, now) {
            let (stage, pos) = *common.choose(&mut OsRng).expect("compatible match");
            let opponent = self
                .queue
                .remove(&other)
                .expect("matched queue entry exists");
            self.queue.remove(uid);
            let id = self.room_id();
            let mut room = Room::new(
                id.clone(),
                &other,
                opponent.address,
                stage.clone(),
                3 - *pos,
                opponent.profile,
                false,
                true,
            );
            room.add(uid, profile);
            self.rooms.insert(id, room);
        } else {
            if self.queue.len() >= MAX_ROOMS && !self.queue.contains_key(uid) {
                self.expire_queue();
                if self.queue.len() >= MAX_ROOMS {
                    return json!({"result":2});
                }
            }
            self.queue.insert(
                uid.to_owned(),
                Queued {
                    profile,
                    address,
                    choices,
                    expires: now + MATCH_WAIT,
                },
            );
        }
        json!({"result":0})
    }

    fn find_opponent<'a>(
        &self,
        uid: &str,
        choices: &'a [(String, i32)],
        now: Instant,
    ) -> Option<(String, Vec<&'a (String, i32)>)> {
        self.queue
            .iter()
            .filter(|(other, entry)| other.as_str() != uid && now < entry.expires)
            .filter_map(|(other, entry)| {
                let common: Vec<_> = choices
                    .iter()
                    .filter(|(stage, pos)| {
                        entry.choices.iter().any(|(their_stage, their_pos)| {
                            their_stage == stage && their_pos != pos
                        })
                    })
                    .collect();
                (!common.is_empty()).then_some((entry.expires, other, common))
            })
            .min_by_key(|(expires, _, _)| *expires)
            .map(|(_, other, common)| (other.clone(), common))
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

    pub fn expire_queue(&mut self) {
        let now = Instant::now();
        self.queue.retain(|_, entry| now < entry.expires);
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
