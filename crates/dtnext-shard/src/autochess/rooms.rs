use std::{
    collections::BTreeMap, path::Path,
    sync::{atomic::{AtomicU64, Ordering}, Mutex},
};

use dtnext_rules::autochess::{
    season,
    simulation::{
        cooperative::{self, Room},
        RunIdentity,
    },
    AutoChessData,
};
use rand::{rngs::OsRng, Rng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::*;

const ROOM: &str = "room:";
const PLAYER: &str = "player:";
const MATCH: &str = "match:";
const PENDING: &str = "pending-room:";
const ROOM_RECEIPT: &[&str] = &["dnExt", "autochess", "lastRoomCommit"];

type RoomLock<'a> = std::sync::MutexGuard<'a, BTreeMap<String, (u8, i32)>>;

#[derive(Serialize, Deserialize)]
struct PendingRoom {
    receipt: u64,
    changes: RoomChanges,
}

#[derive(Default, Serialize, Deserialize)]
struct RoomChanges {
    upserts: Vec<(String, Vec<u8>)>,
    removals: Vec<String>,
}

impl RoomChanges {
    fn contains_room(&self, id: &str) -> bool {
        let key = format!("{ROOM}{id}");
        self.upserts.iter().any(|(k, _)| k == &key) || self.removals.contains(&key)
    }
}

/// Server-lifetime observations, separate from the durable room. A cold start
/// deliberately loses these marks rather than claiming an old socket is live.
#[derive(Default)]
struct ChannelMarks {
    scene: String,
    http: Option<std::time::Instant>,
    team: Option<std::time::Instant>,
    battle: Option<std::time::Instant>,
    loads: Option<std::time::Instant>,
    joins: u32,
}

pub(crate) struct RoomJournal {
    store: dtnext_store::AuxStore,
    // Room state, membership, and the matching index are written in one database transaction.
    writer: Mutex<BTreeMap<String, (u8, i32)>>,
    room_generation: AtomicU64,
    pending_rooms: Mutex<BTreeMap<String, PendingRoom>>,
    channels: Mutex<BTreeMap<String, ChannelMarks>>,
}

impl RoomJournal {
    pub fn open(log_dir: &Path, create: bool) -> anyhow::Result<Option<Self>> {
        let path = log_dir.join("autochess-rooms.redb");
        if !create && !path.try_exists()? {
            return Ok(None);
        }
        std::fs::create_dir_all(log_dir)?;
        let store = dtnext_store::AuxStore::open(&path, 8 * 1024 * 1024)?;
        let mut pending_rooms = BTreeMap::new();
        for (key, bytes) in store.aux_scan(PENDING)? {
            pending_rooms.insert(key[PENDING.len()..].to_owned(), dtnext_json::from_slice(&bytes)?);
        }
        Ok(Some(Self {
            store,
            writer: Mutex::new(BTreeMap::new()),
            room_generation: AtomicU64::new(0),
            pending_rooms: Mutex::new(pending_rooms),
            channels: Mutex::default(),
        }))
    }

    fn lock(&self) -> Result<RoomLock<'_>, ShardError> {
        self.writer
            .lock()
            .map_err(|_| ShardError::unavailable("卫戍协议联合状态不可用"))
    }

    fn ensure_available(&self, id: &str) -> Result<(), ShardError> {
        if self.pending_rooms().values().any(|entry| entry.changes.contains_room(id)) {
            return Err(ShardError::unavailable("卫戍协议房间等待玩家日志恢复"));
        }
        Ok(())
    }

    fn read(&self, room_id: &str) -> Result<Option<Room>, ShardError> {
        self.ensure_available(room_id)?;
        self.store
            .aux_get(&format!("{ROOM}{room_id}"))
            .map_err(anyhow_to_shard)?
            .map(|bytes| {
                dtnext_json::from_slice(&bytes)
                    .map_err(|error| ShardError::internal(error.to_string()))
            })
            .transpose()
    }

    pub(crate) fn admin(&self, command: dtnext_ops::stronghold::Command, now: i64) -> dtnext_ops::stronghold::Result {
        use dtnext_ops::stronghold::{valid_key, Command, Error, MAX_ROOMS};
        let result = match command {
            Command::List { after, limit } => {
                if !(1..=MAX_ROOMS).contains(&limit) || after.as_deref().is_some_and(|id| !valid_key(id)) {
                    return Err(Error::Invalid);
                }
                let after = after.map(|id| format!("{ROOM}{id}"));
                let rows = self.store.aux_scan_page(ROOM, after.as_deref(), limit + 1)
                    .map_err(|_| Error::Unavailable)?;
                let next = (rows.len() > limit)
                    .then(|| rows[limit - 1].0.trim_start_matches(ROOM).to_owned());
                let rooms = rows.into_iter().take(limit).map(|(_, bytes)| {
                    let room: Room = dtnext_json::from_slice(&bytes).map_err(|_| Error::Unavailable)?;
                    Ok(room.admin_summary(now))
                }).collect::<Result<Vec<_>, Error>>()?;
                json!({"rooms": rooms, "nextCursor": next})
            }
            Command::Room(id) => {
                if !valid_key(&id) { return Err(Error::Invalid); }
                self.read(&id).map_err(|_| Error::Unavailable)?.ok_or(Error::Missing)?.admin_summary(now)
            }
            Command::Player(uid) => {
                if !valid_key(&uid) { return Err(Error::Invalid); }
                self.member_room(&uid).map_err(|_| Error::Unavailable)?.ok_or(Error::Missing)?.admin_summary(now)
            }
            Command::Close { id, edit, request_id } => {
                if !valid_key(&id) || !edit.valid() { return Err(Error::Invalid); }
                let mut frames = self.lock().map_err(|_| Error::Unavailable)?;
                let mut room = self.read(&id).map_err(|_| Error::Unavailable)?.ok_or(Error::Missing)?;
                if room.revision() != edit.revision || room.scene_id() != edit.scene_id { return Err(Error::StaleRevision); }
                let before = room.admin_summary(now);
                let previous = members(&room);
                if !room.admin_close(edit.allow_active, now) { return Err(Error::Active); }
                self.write(&room, &previous, now).map_err(|_| Error::Unavailable)?;
                frames.remove(&id);
                tracing::info!(%request_id, room = %id, revision = edit.revision,
                    scene = %edit.scene_id, allow_active = edit.allow_active, reason = edit.reason.trim(),
                    "admin closed Stronghold room without settlement");
                json!({"closed": true, "before": before, "rewardsGranted": false})
            }
        };
        Ok(result)
    }

    fn member_room(&self, uid: &str) -> Result<Option<Room>, ShardError> {
        let room: Option<Room> = self.store.aux_follow(&format!("{PLAYER}{uid}"), ROOM)
            .map_err(anyhow_to_shard)?
            .map(|bytes| dtnext_json::from_slice(&bytes)
                .map_err(|error| ShardError::internal(error.to_string())))
            .transpose()?;
        if let Some(room) = &room {
            self.ensure_available(room.id())?;
        }
        Ok(room)
    }

    fn write(&self, room: &Room, previous: &[String], now: i64) -> Result<(), ShardError> {
        let mut changes = RoomChanges::default();
        self.stage_room(&mut changes, room, previous, now)?;
        self.commit(&changes)
    }

    fn commit(&self, changes: &RoomChanges) -> Result<(), ShardError> {
        self.store.aux_apply_durable(&changes.upserts, &changes.removals).map_err(anyhow_to_shard)?;
        self.room_generation.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn stage_room(
        &self, changes: &mut RoomChanges, room: &Room, previous: &[String], now: i64,
    ) -> Result<(), ShardError> {
        let id = room.id();
        let room_key = format!("{ROOM}{id}");
        let match_key = format!("{MATCH}{}:{}:{id}", room.activity(), room.mode());
        let RoomChanges { upserts, removals } = changes;
        let removed = room.is_disbanded() || room.is_expired(now) || room.all_settled();
        if removed {
            removals.push(room_key);
        } else {
            let bytes = serde_json::to_vec(room)?;
            upserts.push((room_key, bytes));
            upserts.extend(
                room.active_member_ids()
                    .map(|uid| (format!("{PLAYER}{uid}"), id.as_bytes().to_vec())),
            );
        }
        if room.is_matchmaking(now) {
            upserts.push((match_key.clone(), id.as_bytes().to_vec()));
        } else {
            removals.push(match_key.clone());
        }
        // changeMode can only happen in a building room, which has no matching index entry.
        for uid in previous {
            if removed || !room.active_member_ids().any(|member| member == uid) {
                let key = format!("{PLAYER}{uid}");
                if self
                    .store
                    .aux_get(&key)
                    .map_err(anyhow_to_shard)?
                    .as_deref()
                    == Some(id.as_bytes())
                {
                    removals.push(key);
                }
            }
        }
        Ok(())
    }

    fn pending_rooms(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, PendingRoom>> {
        self.pending_rooms.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) fn pending_players(&self) -> Vec<String> {
        self.pending_rooms().keys().cloned().collect()
    }

    pub(super) fn has_pending_commit(&self, uid: &str) -> bool {
        self.pending_rooms().contains_key(uid)
    }

    // 玩家 WAL 和房间库独立提交。先保存不可见的实际变更，直到玩家回执持久化。
    fn prepare<'a>(
        &'a self, uid: &str, state: &mut PlayerState, changes: RoomChanges,
        frames: RoomLock<'a>, held: &mut Option<RoomLock<'a>>,
    ) -> Result<(), ShardError> {
        let receipt = state.get(ROOM_RECEIPT).and_then(|value| value.as_u64())
            .unwrap_or_default().checked_add(1)
            .ok_or_else(|| ShardError::internal("卫戍协议房间提交序号已用尽"))?;
        state.set_value(ROOM_RECEIPT, json!(receipt)).map_err(anyhow_to_shard)?;
        let pending = PendingRoom { receipt, changes };
        self.store.aux_set_durable(&format!("{PENDING}{uid}"), &serde_json::to_vec(&pending)?)
            .map_err(anyhow_to_shard)?;
        self.pending_rooms().insert(uid.to_owned(), pending);
        self.room_generation.fetch_add(1, Ordering::Relaxed);
        *held = Some(frames);
        Ok(())
    }

    fn prepare_room<'a>(
        &'a self, uid: &str, state: &mut PlayerState, room: &Room, previous: &[String],
        now: i64, frames: RoomLock<'a>, held: &mut Option<RoomLock<'a>>,
    ) -> Result<(), ShardError> {
        let mut changes = RoomChanges::default();
        self.stage_room(&mut changes, room, previous, now)?;
        self.prepare(uid, state, changes, frames, held)
    }

    pub(super) fn finish_room_commit<'a>(
        &'a self, uid: &str, state: &mut PlayerState, held: Option<RoomLock<'a>>,
    ) -> Result<(), ShardError> {
        let mut frames = match held { Some(guard) => guard, None => self.lock()? };
        let mut pending_rooms = self.pending_rooms();
        let Some(pending) = pending_rooms.get(uid) else { return Ok(()); };
        let committed = state.get(ROOM_RECEIPT).and_then(|value| value.as_u64()) == Some(pending.receipt);
        let mut removals = vec![format!("{PENDING}{uid}")];
        let upserts = if committed {
            removals.extend_from_slice(&pending.changes.removals);
            pending.changes.upserts.as_slice()
        } else {
            &[]
        };
        self.store.aux_apply_durable(upserts, &removals).map_err(anyhow_to_shard)?;
        self.room_generation.fetch_add(1, Ordering::Relaxed);
        for key in &removals {
            if let Some(id) = key.strip_prefix(ROOM) { frames.remove(id); }
        }
        pending_rooms.remove(uid);
        Ok(())
    }

    pub(super) fn observe_http(&self, uid: &str) {
        let Ok(_guard) = self.lock() else { return; };
        if let Ok(Some(room)) = self.member_room(uid) {
            self.observe_join(&room, uid, "http", "");
        }
    }

    fn observe_join(&self, room: &Room, uid: &str, command: &str, server: &str) {
        let Ok(mut channels) = self.channels.lock() else { return; };
        if channels.len() >= 4096 && !channels.contains_key(uid) {
            let oldest = channels.iter().min_by_key(|(_, m)| m.battle.max(m.team).max(m.loads).max(m.http))
                .map(|(id, _)| id.clone());
            if let Some(id) = oldest { channels.remove(&id); }
        }
        let marks = channels.entry(uid.to_owned()).or_default();
        if marks.scene != room.scene_id() {
            *marks = ChannelMarks { scene: room.scene_id().to_owned(), ..Default::default() };
        }
        let time = std::time::Instant::now();
        if command == "http" {
            marks.http = Some(time);
        } else if server == room.id() && command == "connect" {
            marks.team = Some(time);
        } else if server == room.scene_id() {
            if command == "connect" {
                marks.battle = Some(time);
                marks.joins = marks.joins.saturating_add(1);
            } else if command == "loadingReady" { marks.loads = Some(time); }
        }
    }

    pub(super) fn player_diagnostics(
        &self, uid: &str, now: i64, package: Option<&Package>, current: Option<&AutoChessData>,
        legacy: Option<&AutoChessData>,
    ) -> Result<Option<Value>, ShardError> {
        let _lock = self.lock()?;
        let Some(room) = self.member_room(uid)? else { return Ok(None); };
        let catalogue = if is_legacy_activity(room.activity()) { legacy } else { current };
        let Some(mut report) = room.player_diagnostics(uid, package, catalogue, now) else {
            return Ok(None);
        };
        if let (Ok(channels), Some(seats)) = (self.channels.lock(), report["seats"].as_array_mut()) {
            for (member, seat) in room.member_ids().zip(seats) {
                if let Some(marks) = channels.get(member).filter(|m| m.scene == room.scene_id()) {
                    let age = |time: std::time::Instant| time.elapsed().as_secs();
                    seat["httpAge"] = json!(marks.http.map(age));
                    seat["teamAge"] = json!(marks.team.map(age));
                    seat["battleAge"] = json!(marks.battle.map(age));
                    seat["loadAge"] = json!(marks.loads.map(age));
                    seat["battleJoins"] = json!(marks.joins);
                }
            }
        }
        Ok(Some(report))
    }

    pub(super) fn while_solo_editor_idle<T>(
        &self, uid: &str, now: i64, run: impl FnOnce() -> Result<T, dtnext_ops::stronghold::SaveError>,
    ) -> Result<T, dtnext_ops::stronghold::SaveError> {
        use dtnext_ops::stronghold::SaveError;
        let _guard = self.lock().map_err(|_| SaveError::Unavailable)?;
        if self.has_pending_commit(uid) || self.member_room(uid).map_err(|_| SaveError::Unavailable)?
            .is_some_and(|room| !room.is_expired(now) && !room.is_disbanded())
        {
            return Err(SaveError::Busy);
        }
        run()
    }

    pub(super) fn has_active_member(&self, uid: &str, now: i64) -> Result<bool, ShardError> {
        let _lock = self.lock()?;
        Ok(self.member_room(uid)?.is_some_and(|room| !room.is_expired(now) && !room.is_disbanded()))
    }

    fn active<'a>(
        &self, uid: &str, state: Option<&mut PlayerState>,
        catalogues: impl IntoIterator<Item = &'a AutoChessData>, now: i64, business_now: i64,
    ) -> Result<Option<Room>, ShardError> {
        let Some(mut room) = self.member_room(uid)? else {
            return Ok(None);
        };
        // 已入账的席位不应因房间确认中断而再次出现在玩家的活动队伍里。
        if state.is_some_and(|player| {
            player.get(&["dnExt", "autochess", "settlements", room.activity(), "gameId"]).as_ref()
                .is_some_and(|game| game == room.scene_id())
        }) {
            room.acknowledge_settlement(uid)?;
            self.write(&room, &members(&room), now)?;
            return Ok(None);
        }
        if room.is_expired(now) || room.is_disbanded()
            || catalogues.into_iter().any(|data| room.release_stale_lobby(data, business_now))
        {
            self.write(&room, &members(&room), now)?;
            return Ok(None);
        }
        Ok(Some(room))
    }

    pub(crate) fn public_battle_expire(
        &self,
        uid: &str,
        activity: &str,
        now: i64,
    ) -> Result<Option<i64>, ShardError> {
        let _lock = self.lock()?;
        Ok(self.member_room(uid)?
            .filter(|room| room.activity() == activity)
            .and_then(|room| room.public_battle_expire(uid, now)))
    }

    pub fn sync_team<'a>(
        &'a self,
        state: &mut PlayerState,
        uid: &str,
        activity: &str,
        data: &AutoChessData,
        now: i64,
        phase_now: i64,
        endpoint: Option<(&Value, &mut Option<RoomLock<'a>>)>,
    ) -> Result<Option<Value>, ShardError> {
        let frames = self.lock()?;
        let Some(mut room) = self
            .active(uid, Some(state), [data], phase_now, now)?
            .filter(|room| room.activity() == activity)
        else {
            season::clear_stale_team(state, activity)?;
            return Ok(None);
        };
        if room.pending_match(uid)? {
            season::clear_stale_team(state, activity)?;
            return Ok(None);
        }
        let mut team = room.team(uid)?;
        // 后台刷新没有请求主机；只有客户端发起的同步才知道本次可达地址。
        if let Some((endpoint, held)) = endpoint {
            if let Some(address) = endpoint.as_str().filter(|s| !s.is_empty()) {
                if team["serverAddress"] != address {
                    room.set_address(uid, address)?;
                    self.prepare_room(uid, state, &room, &members(&room), phase_now, frames, held)?;
                    team = room.team(uid)?;
                }
            } else {
                team = json!({"teamId":"", "serverAddress":"", "serverToken":""});
            }
        }
        season::set_team(state, activity, team)?;
        Ok(Some(room.summary(uid)?))
    }

    pub(super) fn socket_activity(&self, uid: &str, server_id: &str) -> Result<Option<String>, ShardError> {
        let _lock = self.lock()?;
        Ok(self.member_room(uid)?
            .filter(|room| room.id() == server_id || room.scene_id() == server_id)
            .map(|room| room.activity().to_owned()))
    }

    pub(super) fn team_departure(&self, uid: &str, id: &str, now: i64) -> Result<Option<Value>, ShardError> {
        let _lock = self.lock()?;
        let reason = match self.read(id)? {
            None => 0,
            Some(room) if room.is_expired(now) => {
                self.write(&room, &members(&room), now)?;
                2
            }
            Some(room) if room.active_member_ids().any(|member| member == uid) => return Ok(None),
            Some(room) if room.member_ids().any(|member| member == uid) => {
                return Ok(Some(json!({"left":true})));
            }
            Some(_) => 1,
        };
        Ok(Some(json!({"left":true, "kickReason":reason})))
    }

    pub(super) fn invite_room(
        &self, uid: &str, recipient: &str, activity: &str, data: &AutoChessData,
        other: Option<&AutoChessData>, now: i64, phase_now: i64,
    ) -> Result<(Option<String>, bool), ShardError> {
        let _lock = self.lock()?;
        let room = self.active(uid, None, [data], phase_now, now)?
            .filter(|room| room.activity() == activity && room.can_invite())
            .map(|room| room.id().to_owned());
        let in_room = self.active(recipient, None, [Some(data), other].into_iter().flatten(), phase_now, now)?.is_some();
        Ok((room, in_room))
    }

    pub(super) fn command<'a>(
        &'a self,
        held: &mut Option<RoomLock<'a>>,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        other_catalogue: Option<&AutoChessData>,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
        player_wal_usable: bool,
    ) -> Result<Option<Value>, ShardError> {
        if !matches!(
            action,
            "createTeam"
                | "joinTeam"
                | "startMatch"
                | "queryMatch"
                | "socket"
                | "getSceneInfo"
                | "quitGame"
                | "multiBattleStart"
                | "multiBattleFinish"
                | "settleGame"
                | "settleLike"
        ) {
            return Ok(None);
        }
        let activity = args
            .get("activityId")
            .or_else(|| args.get("actId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        // 阶段计时随网关推进，赛季、解锁与内容有效性仍按业务时间判断。
        let business_now = args["businessNow"].as_i64().unwrap_or(now);
        let now = args["phaseNow"].as_i64().unwrap_or(now);
        let mut frames = self.lock()?;
        if action == "createTeam" && !player_wal_usable {
            let active = self.member_room(uid)?.is_some_and(|room| !room.is_expired(now) && !room.is_disbanded());
            if active || cooperative::multi_mode(data, package, activity, string(args, "modeId"), business_now) {
                return Err(ShardError::unavailable("切换卫戍协议联合队伍需要可用的玩家日志"));
            }
            return Ok(None);
        }
        if !player_wal_usable && (matches!(action, "joinTeam" | "startMatch" | "queryMatch")
            || args["command"] == "changeMode"
            || matches!(action, "settleGame" | "getSceneInfo") && self.member_room(uid)?.is_some())
        {
            return Err(ShardError::unavailable("卫戍协议联合房间提交需要可用的玩家日志"));
        }
        // Socket 先核对服务实例，再清理对应大厅并返回离队原因。
        let catalogues = [Some(data), other_catalogue];
        let mut room = if action == "socket" {
            self.active(uid, None, [], now, business_now)?
        } else {
            self.active(uid, Some(state), catalogues.into_iter().flatten(), now, business_now)?
        };
        if action == "socket" {
            let server_id = string(args, "serverId");
            room = room.filter(|room| room.id() == server_id || room.scene_id() == server_id);
            if let Some(stale) = room.take_if(|room| room.release_stale_lobby(data, business_now)) {
                self.write(&stale, &members(&stale), now)?;
                if args["command"] == "connect" {
                    return Err(RuleError::bad_request("卫戍协议队伍所需内容版本不可用").into());
                }
                return Ok(Some(json!({"left":true, "kickReason":0})));
            }
        }
        let value = match action {
            "settleLike" => {
                let target = string(args, "uid");
                let recent = state
                    .get(&["dnExt", "autochess", "settlements", activity])
                    .unwrap_or_default();
                let scene_id = string(&recent, "gameId");
                let is_teammate = recent
                    .pointer("/response/gameSettleData/teamInfo")
                    .and_then(Value::as_array)
                    .is_some_and(|members| members.iter().any(|member| member["uid"] == target));
                if recent["roomId"].as_str().is_none() || target == uid || !is_teammate {
                    return Err(RuleError::bad_request("只能为本局的其他同盟成员点赞").into());
                }
                let key = format!("like:{scene_id}:{uid}:{target}");
                if self.store.aux_get(&key).map_err(anyhow_to_shard)?.is_none() {
                    self.store
                        .aux_set_durable(&key, &now.to_le_bytes())
                        .map_err(anyhow_to_shard)?;
                }
                json!({})
            }
            "createTeam" => {
                let requested_mode = string(args, "modeId");
                if let Some(mut old) = room.take_if(|room| {
                    room.activity() == activity && room.mode() != requested_mode
                        && room.can_replace_unmatched_queue(uid)
                }) {
                    // Build and validate the requested mode before abandoning the old
                    // queue. Locked or malformed selections must leave it intact.
                    let old_members = members(&old);
                    if cooperative::multi_mode(data, package, activity, requested_mode, business_now) {
                        let replacement = Room::new(
                            state, package, data, uid, business_now, args,
                            self.new_room_identity(data.is_legacy())?, false,
                        )?;
                        let team = replacement.team(uid)?;
                        old.cancel_queue(uid, now)?;
                        let mut changes = RoomChanges::default();
                        self.stage_room(&mut changes, &old, &old_members, now)?;
                        self.stage_room(&mut changes, &replacement, &[], now)?;
                        self.prepare(uid, state, changes, frames, held)?;
                        return Ok(Some(team_result(0, Some(team))));
                    }
                    let value = autochess::simulation::create_team(
                        state, package, data, uid, business_now, args, super::single_identity(),
                    )?;
                    if value["result"] == 0 {
                        old.cancel_queue(uid, now)?;
                        self.prepare_room(uid, state, &old, &old_members, now, frames, held)?;
                    }
                    return Ok(Some(value));
                }
                if let Some(mut room) = room {
                    if room.activity() != activity || room.mode() != requested_mode || room.pending_match(uid)? {
                        return Ok(Some(team_result(1, None)));
                    }
                    let before = room.revision();
                    room.set_address(uid, string(args, "serverAddress"))?;
                    if room.revision() != before {
                        self.prepare_room(uid, state, &room, &members(&room), now, frames, held)?;
                    }
                    return Ok(Some(team_result(0, Some(room.team(uid)?))));
                }
                if !cooperative::multi_mode(data, package, activity, string(args, "modeId"), business_now) {
                    return Ok(None);
                }
                let identity = self.new_room_identity(data.is_legacy())?;
                let room = Room::new(state, package, data, uid, business_now, args, identity, false)?;
                self.prepare_room(uid, state, &room, &[], now, frames, held)?;
                team_result(0, Some(room.team(uid)?))
            }
            "joinTeam" => {
                let team_id = string(args, "teamId");
                if let Some(mut room) = room {
                    if room.id() != team_id || room.activity() != activity || room.pending_match(uid)? {
                        return Ok(Some(team_result(1, None)));
                    }
                    let before = room.revision();
                    room.set_address(uid, string(args, "serverAddress"))?;
                    if room.revision() != before {
                        self.prepare_room(uid, state, &room, &members(&room), now, frames, held)?;
                    }
                    return Ok(Some(team_result(0, Some(room.team(uid)?))));
                }
                let Some(mut room) = self
                    .read(team_id)?
                    .filter(|room| room.activity() == activity)
                else {
                    return Ok(Some(team_result(4, None)));
                };
                let previous = members(&room);
                if room.release_stale_lobby(data, business_now) {
                    self.write(&room, &previous, now)?;
                    return Ok(Some(team_result(4, None)));
                }
                let code = room.join(
                    state,
                    package,
                    data,
                    uid,
                    business_now,
                    identity(String::new()),
                    &args["releaseHint"],
                    None,
                    now,
                )?;
                if code == 0 {
                    room.set_address(uid, string(args, "serverAddress"))?;
                    self.prepare_room(uid, state, &room, &previous, now, frames, held)?;
                    team_result(0, Some(room.team(uid)?))
                } else {
                    team_result(code, None)
                }
            }
            "startMatch" => {
                let option = &args["option"];
                let mode = string(option, "mode");
                let range = option["matchType"]
                    .as_i64()
                    .filter(|range| (0..=1).contains(range))
                    .ok_or_else(|| RuleError::bad_request("无效的卫戍协议匹配选项"))?;
                let existing_match = |room: &Room| -> Result<Value, RuleError> {
                    if room.activity() != activity || room.mode() != mode {
                        return Ok(json!({"result":1}));
                    }
                    room.match_result(uid)
                };
                if let Some(room) = room {
                    return Ok(Some(existing_match(&room)?));
                }
                let trophy = Room::player_trophy(state, activity);
                let prefix = format!("{MATCH}{activity}:{mode}:");
                let mut after = None;
                let qualifies = |candidate: &Room| candidate.matches(activity, mode, trophy, range, now);
                let generation = self.room_generation.load(Ordering::Relaxed);
                drop(frames);
                let optimistic = self.next_matching_room(&prefix, &mut after, &qualifies);
                // A room or membership mutation during the scan invalidates its priority.
                let frames = self.lock()?;
                let mut next = if generation == self.room_generation.load(Ordering::Relaxed) {
                    optimistic?
                } else {
                    if let Some(room) = self.active(uid, Some(state), catalogues.into_iter().flatten(), now, business_now)? {
                        return Ok(Some(existing_match(&room)?));
                    }
                    after = None;
                    self.next_matching_room(&prefix, &mut after, &qualifies)?
                };
                while let Some(mut candidate) = next {
                    let previous = members(&candidate);
                    if candidate.release_stale_lobby(data, business_now) {
                        self.write(&candidate, &previous, now)?;
                    } else if candidate.join(state, package, data, uid, business_now, identity(String::new()), &args["releaseHint"], Some(range), now)? == 0 {
                        candidate.set_address(uid, string(args, "serverAddress"))?;
                        let result = candidate.match_result(uid)?;
                        self.prepare_room(uid, state, &candidate, &previous, now, frames, held)?;
                        return Ok(Some(result));
                    }
                    next = self.next_matching_room(&prefix, &mut after, &qualifies)?;
                }
                let args = json!({"activityId":activity, "modeId":mode, "matchOpt":range, "matchFlag":true,
                    "serverAddress":string(args, "serverAddress"),"phaseNow":now,"releaseHint":args["releaseHint"]});
                let room = Room::new(
                    state,
                    package,
                    data,
                    uid,
                    business_now,
                    &args,
                    self.new_room_identity(data.is_legacy())?,
                    true,
                )?;
                self.prepare_room(uid, state, &room, &[], now, frames, held)?;
                json!({"result":0})
            }
            "queryMatch" => {
                let Some(mut room) = room.filter(|room| room.activity() == activity) else {
                    return Ok(Some(json!({"result":2, "team":null})));
                };
                let previous = members(&room);
                let before = room.revision();
                // 截止时已经成队的匹配优先，迟到的取消请求仍须拿到队伍票据。
                room.sync(package, data, now, business_now)?;
                let cancelled = args["needLeave"].as_i64() == Some(1)
                    && room.cancel_queue(uid, now)?;
                if !cancelled {
                    room.set_address(uid, string(args, "serverAddress"))?;
                }
                if room.revision() != before {
                    self.prepare_room(uid, state, &room, &previous, now, frames, held)?;
                }
                if cancelled {
                    json!({"result":1, "team":null})
                } else {
                    room.match_result(uid)?
                }
            }
            _ => {
                let Some(room) = room.as_mut() else {
                    return Ok(None);
                };
                if action != "socket" && room.activity() != activity {
                    return Ok(None);
                }
                let previous = members(room);
                let before = room.revision();
                let mut published_frame = None;
                let value = match action {
                    "socket" => {
                        let command = string(args, "command");
                        let round = room.active_boss_round();
                        let actual = args["frameRound"]
                            .as_u64()
                            .and_then(|round| u8::try_from(round).ok());
                        let mut captured = args.clone();
                        if command == "bossActions" {
                            // 终局只交由房间核对已受理的原帧，不能恢复活动帧游标。
                            let expected = round.or_else(|| room.finished_boss_round());
                            if actual != expected || expected.is_none() {
                                return Err(
                                    RuleError::bad_request("卫戍协议领袖战回合不匹配").into()
                                );
                            }
                            // 重连超时扣血可先于下一次发布推进规则帧，未发布的同帧仍可接收动作。
                            let pending = frames
                                .get(room.id())
                                .filter(|(frame_round, _)| Some(*frame_round) == round)
                                .map_or(0, |(_, step)| step.saturating_add(1))
                                .max(room.saved_boss_step().unwrap_or_default());
                            captured["step"] = json!(captured["step"].as_i64().unwrap_or(0).max(i64::from(pending)));
                        }
                        let frame = round.filter(|_| command == "tick" && actual == round)
                            .zip(args["frameSequence"].as_u64().and_then(|step| i32::try_from(step).ok()));
                        let mut result = if let Some((active, sequence)) = frame {
                            published_frame = Some((active, sequence));
                            room.boss_frame(data, uid, args, sequence, now)?
                        } else {
                            room.socket(state, package, data, uid, now, command, &captured)?
                        };
                        if let Some(chats) = args["chatSince"].as_u64().and_then(|rev| room.chats_after(rev)) {
                            result["chats"] = chats;
                        }
                        result
                    }
                    "getSceneInfo" => {
                        let scene = room.scene(data, uid, string(args, "gameId"), string(args, "serverAddress"))?;
                        if scene["result"] == 0 {
                            season::set_team(state, activity, room.team(uid)?)?;
                        }
                        scene
                    }
                    "quitGame" => {
                        if room.scene_id() != string(args, "gameId") {
                            json!({"result":6, "battleInfo":room.summary(uid)?})
                        } else {
                            room.quit(uid, data, now, business_now)?;
                            json!({"result":0, "battleInfo":room.summary(uid)?})
                        }
                    }
                    "multiBattleStart" | "multiBattleFinish" => {
                        room.battle_http(state, uid, action, args)?
                    }
                    "settleGame" => {
                        if args["quitBattle"] == true {
                            room.quit(uid, data, now, business_now)?;
                        }
                        let value = room.settle_player(state, package, data, uid, business_now)?;
                        if value["result"] == 0 {
                            room.acknowledge_settlement(uid)?;
                        }
                        value
                    }
                    _ => unreachable!("room endpoints filtered"),
                };
                if room.revision() != before {
                    let leaving = !data.is_legacy() && args["command"] == "leave" && value["left"] == true;
                    if leaving && !player_wal_usable {
                        return Err(ShardError::unavailable("离开卫戍协议联合队伍需要可用的玩家日志"));
                    }
                    if matches!(action, "settleGame" | "getSceneInfo") || args["command"] == "changeMode" || leaving {
                        self.prepare_room(uid, state, room, &previous, now, frames, held)?;
                        return Ok(Some(value));
                    }
                    self.write(room, &previous, now)?;
                }
                if action == "socket" && matches!(string(args, "command"), "connect" | "loadingReady")
                    && value["left"] != true && value["phaseExpired"] != true
                {
                    self.observe_join(room, uid, string(args, "command"), string(args, "serverId"));
                }
                // 扣血和终局可能需要落盘，提交失败时不能提前推进已发布帧号。
                if room.active_boss_round().is_none() {
                    frames.remove(room.id());
                } else if let Some((active, sequence)) = published_frame {
                    let mark = frames.entry(room.id().to_owned()).or_insert((active, sequence));
                    if mark.0 == active {
                        mark.1 = mark.1.max(sequence);
                    } else {
                        *mark = (active, sequence);
                    }
                }
                value
            }
        };
        Ok(Some(value))
    }

    fn next_matching_room(
        &self,
        prefix: &str,
        after: &mut Option<String>,
        qualifies: impl Fn(&Room) -> bool,
    ) -> Result<Option<Room>, ShardError> {
        const PAGE: usize = 32;
        loop {
            let queue = self.store.aux_scan_page(prefix, after.as_deref(), PAGE).map_err(anyhow_to_shard)?;
            let exhausted = queue.len() < PAGE;
            for (key, id) in queue {
                *after = Some(key);
                let id = std::str::from_utf8(&id).map_err(|error| ShardError::internal(error.to_string()))?;
                if self.ensure_available(id).is_err() { continue; }
                if let Some(room) = self.read(id)?.filter(&qualifies) {
                    return Ok(Some(room));
                }
            }
            if exhausted { return Ok(None); }
        }
    }

    fn new_room_identity(&self, legacy: bool) -> Result<RunIdentity, ShardError> {
        let mut rng = OsRng;
        for _ in 0..32 {
            let id = if legacy {
                let alphabet = b"0123456789abcdefghijklmn";
                (0..14).map(|_| char::from(alphabet[rng.gen_range(0..alphabet.len())])).collect()
            } else {
                rng.gen_range(100_000..1_000_000).to_string()
            };
            if self.ensure_available(&id).is_ok()
                && self.read(&id)?.is_none() {
                return Ok(identity(id));
            }
        }
        Err(ShardError::unavailable("卫戍协议暂时无法分配队伍密钥"))
    }
}

fn members(room: &Room) -> Vec<String> {
    room.member_ids().map(str::to_owned).collect()
}

fn string<'a>(value: &'a Value, field: &str) -> &'a str {
    value[field].as_str().unwrap_or("")
}

fn team_result(result: i64, team: Option<Value>) -> Value {
    json!({"result":result, "team":team.unwrap_or_else(|| json!({"teamId":"", "serverAddress":"", "serverToken":""}))})
}

fn identity(team_id: String) -> RunIdentity {
    let mut rng = OsRng;
    RunIdentity {
        seed: rng.next_u64(),
        team_id,
        team_token: format!("{:016x}{:016x}", rng.next_u64(), rng.next_u64()),
        scene_id: format!("ac-room-{:016x}", rng.next_u64()),
        scene_token: format!("{:016x}{:016x}", rng.next_u64(), rng.next_u64()),
        battle_id: format!("ac-battle-{:016x}", rng.next_u64()),
    }
}
