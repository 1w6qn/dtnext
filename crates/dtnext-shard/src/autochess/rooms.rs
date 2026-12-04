use std::{collections::BTreeMap, path::Path, sync::Mutex};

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
const SINGLE_SWITCH: &str = "single-switch:";
const SINGLE_SWITCH_RECEIPT: &[&str] = &["dnExt", "autochess", "lastSingleSwitch"];

#[derive(Serialize, Deserialize)]
struct SingleSwitch {
    previous: Room,
    receipt: u64,
    now: i64,
}

#[derive(Default)]
struct RoomChanges {
    upserts: Vec<(String, Vec<u8>)>,
    removals: Vec<String>,
}

pub(in crate::autochess) struct RoomReply {
    pub value: Value,
    pub settled: Option<String>,
}

pub(crate) struct RoomJournal {
    store: dtnext_store::AuxStore,
    // Room state, membership, and the matching index are written in one database transaction.
    writer: Mutex<BTreeMap<String, (u8, i32)>>,
    switches: Mutex<BTreeMap<String, SingleSwitch>>,
}

impl RoomJournal {
    pub fn open(log_dir: &Path) -> anyhow::Result<Self> {
        std::fs::create_dir_all(log_dir)?;
        let store =
            dtnext_store::AuxStore::open(&log_dir.join("autochess-rooms.redb"), 8 * 1024 * 1024)?;
        let mut switches = BTreeMap::new();
        for (key, bytes) in store.aux_scan(SINGLE_SWITCH)? {
            switches.insert(key[SINGLE_SWITCH.len()..].to_owned(), serde_json::from_slice(&bytes)?);
        }
        Ok(Self {
            store,
            writer: Mutex::new(BTreeMap::new()),
            switches: Mutex::new(switches),
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, BTreeMap<String, (u8, i32)>>, ShardError> {
        self.writer
            .lock()
            .map_err(|_| ShardError::unavailable("卫戍协议联合状态不可用"))
    }

    fn read(&self, room_id: &str) -> Result<Option<Room>, ShardError> {
        self.store
            .aux_get(&format!("{ROOM}{room_id}"))
            .map_err(anyhow_to_shard)?
            .map(|bytes| {
                serde_json::from_slice(&bytes)
                    .map_err(|error| ShardError::internal(error.to_string()))
            })
            .transpose()
    }

    pub(crate) fn admin(&self, command: dtnext_core::ops_stronghold::Command, now: i64) -> dtnext_core::ops_stronghold::Result {
        use dtnext_core::ops_stronghold::{valid_key, Command, Error, MAX_ROOMS};
        let mut frames = self.lock().map_err(|_| Error::Unavailable)?;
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
                    let room: Room = serde_json::from_slice(&bytes).map_err(|_| Error::Unavailable)?;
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
        let Some(bytes) = self
            .store
            .aux_get(&format!("{PLAYER}{uid}"))
            .map_err(anyhow_to_shard)?
        else {
            return Ok(None);
        };
        let room_id =
            std::str::from_utf8(&bytes).map_err(|error| ShardError::internal(error.to_string()))?;
        self.read(room_id)
    }

    fn write(&self, room: &Room, previous: &[String], now: i64) -> Result<(), ShardError> {
        let mut changes = RoomChanges::default();
        self.stage_room(&mut changes, room, previous, now)?;
        self.commit(&changes)
    }

    fn commit(&self, changes: &RoomChanges) -> Result<(), ShardError> {
        self.store.aux_apply_durable(&changes.upserts, &changes.removals).map_err(anyhow_to_shard)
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
            let bytes = serde_json::to_vec(room)
                .map_err(|error| ShardError::internal(error.to_string()))?;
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

    fn switches(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, SingleSwitch>> {
        self.switches.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(super) fn switching_players(&self) -> Vec<String> {
        self.switches().keys().cloned().collect()
    }

    pub(super) fn switching(&self, uid: &str) -> bool {
        self.switches().contains_key(uid)
    }

    // 调用方持有房间写锁。旧单人队列和索引暂存为一条可恢复记录，暂存期间不能匹配或复用房号。
    fn reserve_single_switch(
        &self, uid: &str, previous: Room, receipt: u64, now: i64,
    ) -> Result<(), ShardError> {
        let id = previous.id();
        let removals = [
            format!("{ROOM}{id}"), format!("{PLAYER}{uid}"),
            format!("{MATCH}{}:{}:{id}", previous.activity(), previous.mode()),
        ];
        let switch = SingleSwitch { previous, receipt, now };
        let bytes = serde_json::to_vec(&switch).map_err(|error| ShardError::internal(error.to_string()))?;
        self.store.aux_apply_durable(&[(format!("{SINGLE_SWITCH}{uid}"), bytes)], &removals)
            .map_err(anyhow_to_shard)?;
        self.switches().insert(uid.to_owned(), switch);
        Ok(())
    }

    pub(super) fn finish_single_switch(&self, uid: &str, state: &mut PlayerState) -> Result<(), ShardError> {
        let mut frames = self.lock()?;
        let mut switches = self.switches();
        let Some(switch) = switches.get(uid) else { return Ok(()); };
        let room = &switch.previous;
        let mut changes = RoomChanges::default();
        let committed = state.get(SINGLE_SWITCH_RECEIPT)
            .and_then(|value| value.as_u64()) == Some(switch.receipt);
        if !committed {
            self.stage_room(&mut changes, room, &[], switch.now)?;
        }
        changes.removals.push(format!("{SINGLE_SWITCH}{uid}"));
        self.commit(&changes)?;
        if committed { frames.remove(room.id()); }
        switches.remove(uid);
        Ok(())
    }

    fn active(&self, uid: &str, now: i64) -> Result<Option<Room>, ShardError> {
        let Some(room) = self.member_room(uid)? else {
            return Ok(None);
        };
        if room.is_expired(now) || room.is_disbanded() {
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

    pub fn sync_team(
        &self,
        state: &mut PlayerState,
        uid: &str,
        activity: &str,
        now: i64,
    ) -> Result<Option<Value>, ShardError> {
        let _lock = self.lock()?;
        let Some(room) = self
            .active(uid, now)?
            .filter(|room| room.activity() == activity)
        else {
            season::clear_stale_team(state, activity)?;
            return Ok(None);
        };
        season::set_team(state, activity, room.team(uid)?)?;
        Ok(Some(room.summary(uid)?))
    }

    pub(super) fn socket_activity(&self, uid: &str, server_id: &str) -> Result<Option<String>, ShardError> {
        let _lock = self.lock()?;
        Ok(self.member_room(uid)?
            .filter(|room| room.id() == server_id || room.scene_id() == server_id)
            .map(|room| room.activity().to_owned()))
    }

    pub(super) fn invite_room(&self, uid: &str, activity: &str, now: i64) -> Result<Option<String>, ShardError> {
        let _lock = self.lock()?;
        Ok(self.active(uid, now)?.filter(|room| room.activity() == activity && room.can_invite())
            .map(|room| room.id().to_owned()))
    }

    pub fn acknowledge(&self, uid: &str, room_id: &str, now: i64) -> Result<(), ShardError> {
        let mut frames = self.lock()?;
        if let Some(mut room) = self.read(room_id)? {
            let previous = members(&room);
            room.acknowledge_settlement(uid)?;
            self.write(&room, &previous, now)?;
            if room.all_settled() {
                frames.remove(room_id);
            }
        }
        Ok(())
    }

    pub(super) fn command(
        &self,
        state: &mut PlayerState,
        package: &Package,
        data: &AutoChessData,
        uid: &str,
        now: i64,
        action: &str,
        args: &Value,
        player_wal_usable: bool,
    ) -> Result<Option<RoomReply>, ShardError> {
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
        let mut frames = self.lock()?;
        if action == "createTeam" && !player_wal_usable {
            let active = self.member_room(uid)?.is_some_and(|room| !room.is_expired(now) && !room.is_disbanded());
            if active || cooperative::multi_mode(data, package, activity, string(args, "modeId"), now) {
                return Err(ShardError::unavailable("切换卫戍协议联合队伍需要可用的玩家日志"));
            }
            return Ok(None);
        }
        let mut room = self.active(uid, now)?;
        if action == "socket" {
            let server_id = string(args, "serverId");
            room = room.filter(|room| room.id() == server_id || room.scene_id() == server_id);
        }
        let mut settled = None;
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
                    if cooperative::multi_mode(data, package, activity, requested_mode, now) {
                        let replacement = Room::new(
                            state, package, data, uid, now, args,
                            self.new_room_identity(data.is_legacy())?, false,
                        )?;
                        let team = replacement.team(uid)?;
                        old.cancel_queue(uid, now)?;
                        let mut changes = RoomChanges::default();
                        self.stage_room(&mut changes, &old, &old_members, now)?;
                        self.stage_room(&mut changes, &replacement, &[], now)?;
                        self.commit(&changes)?;
                        frames.remove(old.id());
                        return Ok(Some(reply(team_result(0, Some(team)))));
                    }
                    let value = autochess::simulation::create_team(
                        state, package, data, uid, now, args, super::single_identity(),
                    )?;
                    if value["result"] == 0 {
                        let receipt = state.get(SINGLE_SWITCH_RECEIPT).and_then(|value| value.as_u64())
                            .unwrap_or_default().checked_add(1)
                            .ok_or_else(|| ShardError::internal("卫戍协议队伍切换序号已用尽"))?;
                        state.set_value(SINGLE_SWITCH_RECEIPT, json!(receipt))
                            .map_err(anyhow_to_shard)?;
                        self.reserve_single_switch(uid, old, receipt, now)?;
                    }
                    return Ok(Some(reply(value)));
                }
                if let Some(mut room) = room {
                    let before = room.revision();
                    room.set_address(uid, string(args, "serverAddress"))?;
                    if room.revision() != before {
                        self.write(&room, &members(&room), now)?;
                    }
                    let team =
                        if room.activity() == activity && room.mode() == string(args, "modeId") {
                            room.team(uid)?
                        } else {
                            return Ok(Some(reply(team_result(1, None))));
                        };
                    return Ok(Some(reply(team_result(0, Some(team)))));
                }
                if !cooperative::multi_mode(data, package, activity, string(args, "modeId"), now) {
                    return Ok(None);
                }
                let identity = self.new_room_identity(data.is_legacy())?;
                let room = Room::new(state, package, data, uid, now, args, identity, false)?;
                self.write(&room, &[], now)?;
                team_result(0, Some(room.team(uid)?))
            }
            "joinTeam" => {
                let team_id = string(args, "teamId");
                if let Some(room) = room {
                    let same = room.id() == team_id && room.activity() == activity;
                    return Ok(Some(reply(if same {
                        team_result(0, Some(room.team(uid)?))
                    } else {
                        team_result(1, None)
                    })));
                }
                let Some(mut room) = self
                    .read(team_id)?
                    .filter(|room| room.activity() == activity)
                else {
                    return Ok(Some(reply(team_result(4, None))));
                };
                let previous = members(&room);
                let code = room.join(
                    state,
                    package,
                    data,
                    uid,
                    now,
                    identity(String::new()),
                    true,
                )?;
                if code == 0 {
                    room.set_address(uid, string(args, "serverAddress"))?;
                    self.write(&room, &previous, now)?;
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
                if let Some(room) = room {
                    return Ok(Some(reply(
                        json!({"result": i32::from(room.activity() != activity || room.mode() != mode)}),
                    )));
                }
                let trophy = Room::player_trophy(state, activity);
                let prefix = format!("{MATCH}{activity}:{mode}:");
                let queue = self.store.aux_scan(&prefix).map_err(anyhow_to_shard)?;
                for (_, id) in queue {
                    let id = std::str::from_utf8(&id)
                        .map_err(|error| ShardError::internal(error.to_string()))?;
                    let Some(mut candidate) = self.read(id)? else {
                        continue;
                    };
                    if !candidate.matches(activity, mode, trophy, range, now) {
                        continue;
                    }
                    let previous = members(&candidate);
                    if candidate.join(
                        state,
                        package,
                        data,
                        uid,
                        now,
                        identity(String::new()),
                        false,
                    )? == 0
                    {
                        candidate.set_address(uid, string(args, "serverAddress"))?;
                        self.write(&candidate, &previous, now)?;
                        return Ok(Some(reply(json!({"result":0}))));
                    }
                }
                let args = json!({"activityId":activity, "modeId":mode, "matchOpt":range, "matchFlag":true,
                    "serverAddress":string(args, "serverAddress")});
                let room = Room::new(
                    state,
                    package,
                    data,
                    uid,
                    now,
                    &args,
                    self.new_room_identity(data.is_legacy())?,
                    true,
                )?;
                self.write(&room, &[], now)?;
                json!({"result":0})
            }
            "queryMatch" => {
                let Some(mut room) = room.filter(|room| room.activity() == activity) else {
                    return Ok(Some(reply(team_result(2, None))));
                };
                let previous = members(&room);
                let before = room.revision();
                let cancelled = args["needLeave"].as_i64() == Some(1);
                if cancelled {
                    room.cancel_queue(uid, now)?;
                } else {
                    room.sync(package, data, now)?;
                }
                if room.revision() != before {
                    self.write(&room, &previous, now)?;
                }
                if cancelled {
                    team_result(1, None)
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
                let value = match action {
                    "socket" => {
                        let command = string(args, "command");
                        let round = room.active_boss_round();
                        let actual = args["frameRound"]
                            .as_u64()
                            .and_then(|round| u8::try_from(round).ok());
                        let mut captured = args.clone();
                        if command == "bossActions" {
                            if actual != round || round.is_none() {
                                return Err(
                                    RuleError::bad_request("卫戍协议领袖战回合不匹配").into()
                                );
                            }
                            if let Some((_, step)) = frames
                                .get(room.id())
                                .filter(|(frame_round, _)| Some(*frame_round) == round)
                            {
                                let pending = i64::from(step.saturating_add(1));
                                captured["step"] =
                                    json!(captured["step"].as_i64().unwrap_or(0).max(pending));
                            }
                        }
                        if let Some(active) = round.filter(|_| command == "tick" && actual == round)
                        {
                            if let Some(sequence) = args["frameSequence"]
                                .as_i64()
                                .and_then(|step| i32::try_from(step).ok())
                            {
                                let result = room.boss_frame(data, uid, args, sequence)?;
                                let mark = frames
                                    .entry(room.id().to_owned())
                                    .or_insert((active, sequence));
                                if mark.0 == active {
                                    mark.1 = mark.1.max(sequence);
                                } else {
                                    *mark = (active, sequence);
                                }
                                return Ok(Some(reply(result)));
                            }
                        }
                        let result =
                            room.socket(state, package, data, uid, now, command, &captured)?;
                        if room.active_boss_round().is_none() {
                            frames.remove(room.id());
                        }
                        result
                    }
                    "getSceneInfo" => {
                        room.set_address(uid, string(args, "serverAddress"))?;
                        room.scene(data, uid, string(args, "gameId"))?
                    }
                    "quitGame" => {
                        if room.scene_id() != string(args, "gameId") {
                            json!({"result":6, "battleInfo":room.summary(uid)?})
                        } else {
                            room.quit(uid, data, now)?;
                            json!({"result":0, "battleInfo":room.summary(uid)?})
                        }
                    }
                    "multiBattleStart" | "multiBattleFinish" => {
                        room.battle_http(state, uid, action, args)?
                    }
                    "settleGame" => {
                        if args["quitBattle"] == true {
                            room.quit(uid, data, now)?;
                        }
                        let value = room.settle_player(state, package, data, uid)?;
                        if value["result"] == 0 {
                            settled = Some(room.id().to_owned());
                        }
                        value
                    }
                    _ => unreachable!("room endpoints filtered"),
                };
                if room.revision() != before {
                    self.write(room, &previous, now)?;
                }
                value
            }
        };
        Ok(Some(RoomReply { value, settled }))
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
            if !self.switches().values().any(|switch| switch.previous.id() == id)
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

fn reply(value: Value) -> RoomReply {
    RoomReply {
        value,
        settled: None,
    }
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

#[cfg(test)]
mod admin_tests {
    use super::*;
    use dtnext_core::ops_stronghold::{Close, Command, Error};

    fn room(id: &str, uid: &str, phase: &str) -> Room {
        let mut run = json!({
                    "contentHash":"fixture", "activityId":"autochess", "versionId":"v",
                    "modeId":"mode", "teamId":id, "teamToken":"team-secret",
                    "sceneId":format!("ac-room-{id}"), "sceneToken":"scene-secret",
                    "battleId":"battle-secret", "address":"server-secret", "uid":uid, "profile":{},
                    "skinId":"", "stageId":"", "stageSeed":1, "enemyTypes":[], "rounds":{},
                    "bossId":"", "bandId":"", "round":4, "passRound":0, "hp":4, "startTs":100,
                });
        let rest = json!({
                    "endTs":0, "deadline":400, "pauseRemaining":0, "phase":"battle", "gameCode":0,
                    "modeRange":0, "matchFlag":false, "squad":{}, "diy":[],
                    "economy":{"coin":0,"shopLevel":1,"upgradePrice":0,"refreshPrice":0,"refreshSeq":0,"goods":{},"specialGoods":{},"characters":{},"equipment":{},"positions":{},"boardCells":{"battlefield":[],"character_bench":[],"equipment_bench":[]},"rng":42,"nextInstId":1},
                    "finishedLog":false, "bossRecord":[],
                    "settlement":{"factor_percent":0,"cap":0,"shop_id":""}, "purchases":{},
                    "enemyPlan":[]
                });
        run.as_object_mut().unwrap().extend(rest.as_object().unwrap().clone());
        serde_json::from_value(json!({
            "seed":1, "ownerUid":uid, "phase":phase, "deadline":400, "autoMatch":false,
            "matchRange":0, "matchOpen":false, "revision":3, "strategyCursor":0,
            "disbanded":false,
            "seats":[{
                "ready":false, "settled":false, "trophy":0, "passed_strategy":false,
                "earns_rewards":true,
                "run":run
            }],
        })).expect("valid minimal room")
    }

    #[test]
    fn admin_room_queries_are_redacted_and_close_is_guarded() {
        let dir = std::env::temp_dir().join(format!("dtnext-stronghold-admin-{:016x}", OsRng.next_u64()));
        let now = 100;
        let journal = RoomJournal::open(&dir).unwrap();
        let active = room("100001", "1", "battle");
        let matching = room("100002", "2", "matching");
        journal.write(&active, &[], now).unwrap();
        journal.write(&matching, &[], now).unwrap();
        journal.lock().unwrap().insert("100001".into(), (4, 30));

        let first = journal.admin(Command::List { after: None, limit: 1 }, now).unwrap();
        assert_eq!(first["rooms"][0]["id"], "100001");
        assert_eq!(first["nextCursor"], "100001");
        let second = journal.admin(Command::List { after: Some("100001".into()), limit: 1 }, now).unwrap();
        assert_eq!(second["rooms"][0]["id"], "100002");
        assert!(second["nextCursor"].is_null());
        let player = journal.admin(Command::Player("1".into()), now).unwrap();
        assert_eq!(player["members"][0]["round"], 4);
        assert!(!player.to_string().contains("secret"));
        let close = |id: &str, scene: &str, revision, allow_active| Command::Close {
            id: id.into(), request_id: "fixture".into(),
            edit: Close { revision, scene_id: scene.into(), reason: "stuck".into(), allow_active },
        };
        assert!(matches!(journal.admin(close("100001","ac-room-100001",2,true),now), Err(Error::StaleRevision)));
        assert!(matches!(journal.admin(close("100001","ac-room-old",3,true),now), Err(Error::StaleRevision)));
        assert!(matches!(journal.admin(close("100001","ac-room-100001",3,false),now), Err(Error::Active)));
        let result = journal.admin(close("100001","ac-room-100001",3,true),now).unwrap();
        assert_eq!(result["rewardsGranted"], false);
        assert!(journal.lock().unwrap().get("100001").is_none());
        assert!(matches!(journal.admin(Command::Player("1".into()),now), Err(Error::Missing)));
        assert_eq!(journal.store.aux_scan("match:").unwrap().len(), 1);
        journal.admin(close("100002","ac-room-100002",3,false),now).unwrap();
        assert!(journal.store.aux_scan("match:").unwrap().is_empty());
        drop(journal);
        let reopened = RoomJournal::open(&dir).unwrap();
        for prefix in [ROOM, PLAYER, MATCH] {
            assert!(reopened.store.aux_scan(prefix).unwrap().is_empty());
        }
        drop(reopened);
        std::fs::remove_file(dir.join("autochess-rooms.redb")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
