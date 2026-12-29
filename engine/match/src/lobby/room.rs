use super::*;

impl Room {
    pub(super) fn new(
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

    pub(super) fn active(&self) -> bool {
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

    pub(super) fn add(&mut self, uid: &str, profile: Value) {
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

    pub(super) fn ticket_for(&self, uid: &str) -> Value {
        json!({"brief":self.brief(), "teamId":self.id, "serverAddress":self.address,
            "serverToken":self.members[uid].token})
    }

    pub(super) fn friend_item(&self) -> Value {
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

    pub(super) fn remove(&mut self, uid: &str, kicked: bool) {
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

    pub(super) fn expire_members(&mut self, instant: Instant) {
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
