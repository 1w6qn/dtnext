use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::time::{Duration, Instant};

use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};

use super::messages::*;
use super::play::{
    code_body, joined_packet, now_millis, number, player_alter, response, reward_items,
};
use super::wire::{Frame, ProtoBuilder};
use super::{command, error_packet, fields, packet, with_sequence, Context, Packet, Session};

const MATCHING: u64 = 0x200;
const DUEL_BATTLE: u64 = 0x800;
const LOADING: u64 = 1;
const PREPARE: u64 = 2;
const BATTLE: u64 = 3;
const SETTLE: u64 = 5;
const OK: u64 = 100;
const UNAVAILABLE: u64 = 204;
const FINISHED: u64 = 205;

#[derive(Default)]
pub(super) struct Duels {
    waiting: Vec<Waiting>,
    games: BTreeMap<u64, Game>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Queue {
    mode: u64,
    table: Option<(u32, u64)>,
}

struct Waiting {
    queue: Queue,
    uid: String,
    token: String,
    player: Value,
    until: Instant,
}

struct Game {
    info: Value,
    id: String,
    battle_id: u64,
    mode: u64,
    seed: u64,
    round: u64,
    stage: u64,
    until: Instant,
    end_time: u64,
    players: BTreeMap<String, Player>,
    winners: Vec<String>,
    winner: Option<String>,
    terminated: bool,
}

struct Player {
    available: BTreeSet<u64>,
    deployed: Vec<(u64, Vec<u8>)>,
    used: BTreeSet<u64>,
    started: bool,
    loaded: bool,
    prepared: bool,
    vote: Option<String>,
    finished: bool,
}

impl Game {
    fn new(context: &Context, mode: u64, mut info: Value, entries: Vec<Waiting>) -> Self {
        let battle_id = ((OsRng.next_u64() & ((1 << 40) - 1)) | (1 << 51)).max(1);
        let players = entries
            .iter()
            .map(|entry| {
                let available = entry.player["creatures"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|creature| creature["uniqueId"].as_u64())
                    .collect();
                (
                    entry.uid.clone(),
                    Player {
                        available,
                        deployed: Vec::new(),
                        used: BTreeSet::new(),
                        started: false,
                        loaded: false,
                        prepared: false,
                        vote: None,
                        finished: false,
                    },
                )
            })
            .collect();
        info["players"] = Value::Array(entries.into_iter().map(|entry| entry.player).collect());
        let mut game = Self {
            info,
            id: format!("arkhub:{battle_id}"),
            battle_id,
            mode,
            seed: u64::from(OsRng.next_u32()),
            round: 1,
            stage: LOADING,
            until: Instant::now(),
            end_time: 0,
            players,
            winners: Vec::new(),
            winner: None,
            terminated: false,
        };
        game.stage(context, LOADING, number(&game.info, "loadingMs"));
        game
    }

    fn stage(&mut self, context: &Context, stage: u64, ms: u64) {
        self.stage = stage;
        self.until = Instant::now() + Duration::from_millis(ms);
        self.end_time = now_millis(context).saturating_add(ms);
    }

    fn body(&self) -> ProtoBuilder {
        let mut body = ProtoBuilder::new();
        body.varint(1, self.stage)
            .varint(2, self.round)
            .varint(3, self.end_time)
            .varint(4, self.seed);
        if self.stage == BATTLE {
            for (uid, player) in &self.players {
                let mut lineup = ProtoBuilder::new();
                for (_, slot) in &player.deployed {
                    lineup.bytes(1, slot);
                }
                lineup.packed_varints(2, player.used.iter().copied());
                let mut entry = ProtoBuilder::new();
                entry.string(1, uid).bytes(2, lineup.as_slice());
                body.bytes(5, entry.as_slice());
            }
        }
        body
    }

    fn advance(&mut self, context: &Context) {
        let expired = Instant::now() >= self.until;
        match self.stage {
            LOADING if self.players.values().all(|player| player.loaded) => {
                self.stage(context, PREPARE, number(&self.info, "prepareMs"));
            }
            PREPARE if expired || self.players.values().all(|player| player.prepared) => {
                for player in self.players.values_mut() {
                    player
                        .used
                        .extend(player.deployed.iter().map(|(id, _)| *id));
                }
                self.stage(context, BATTLE, number(&self.info, "battleMs"));
            }
            BATTLE => {
                let winner = self
                    .players
                    .values()
                    .next()
                    .and_then(|player| player.vote.clone());
                if let Some(winner) = winner.filter(|winner| {
                    self.players
                        .values()
                        .all(|player| player.vote.as_ref() == Some(winner))
                }) {
                    self.winners.push(winner.clone());
                    let rounds = number(&self.info, "maxRounds").max(1);
                    if self.winners.iter().filter(|uid| **uid == winner).count() as u64 > rounds / 2
                        || self.round >= rounds
                    {
                        self.winner = Some(winner);
                        self.stage(context, SETTLE, 300_000);
                    } else {
                        self.round += 1;
                        for player in self.players.values_mut() {
                            player.prepared = false;
                            player.deployed.clear();
                            player.vote = None;
                        }
                        self.stage(context, PREPARE, number(&self.info, "prepareMs"));
                    }
                } else if expired {
                    self.terminate(context);
                }
            }
            LOADING if expired => self.terminate(context),
            _ => {}
        }
    }

    fn terminate(&mut self, context: &Context) {
        self.terminated = true;
        self.stage(context, SETTLE, 300_000);
    }

    fn stage_packet(&self, uid: &str, reward: &Value) -> Packet {
        let mut body = self.body();
        if self.stage == SETTLE {
            let mut result = code_body(if self.terminated {
                2
            } else {
                u64::from(self.winner.as_deref() == Some(uid))
            });
            if let Some(winner) = &self.winner {
                result.string(2, winner);
            }
            reward_items(&mut result, 3, reward);
            for winner in &self.winners {
                let mut round = ProtoBuilder::new();
                round.string(1, winner);
                result.bytes(4, round.as_slice());
            }
            body.bytes(6, result.as_slice());
        }
        packet(DUEL_STAGE_CHANGE_NOTIFY, body)
    }
}

pub(super) fn join(
    session: &mut Session,
    context: &Context,
    info: Value,
    target: u64,
) -> Option<Packet> {
    let mode = number(&info, "modeType");
    let count = number(&info, "playersRequired") as usize;
    if session.map_id != super::scene::HALL_MAP_ID || !matches!(count, 2 | 4) {
        return None;
    }
    let gateway = context.state.arkhub();
    let mut duels = gateway.duels.lock().expect("ArkHub duels");
    duels.clean();
    if duels
        .games
        .values()
        .any(|game| game.stage != SETTLE && game.players.contains_key(&session.uid))
    {
        return None;
    }
    let queue = Queue {
        mode,
        table: (info["matching"] != true).then_some((session.scene.room.id, target)),
    };
    duels.waiting.retain(|entry| entry.uid != session.uid);
    let available = duels
        .waiting
        .iter()
        .filter(|entry| {
            entry.queue == queue
                && gateway.connected_hall_session(&entry.uid).is_some_and(|peer| {
                    // 入队先于连接发布状态，匹配状态以队列为准。
                    peer.token == entry.token
                        && queue.table.is_none_or(|(id, _)| peer.scene.room.id == id)
                })
        })
        .take(count - 1)
        .map(|entry| entry.uid.clone())
        .collect::<BTreeSet<_>>();
    let entry = Waiting {
        queue,
        uid: session.uid.clone(),
        token: session.token.clone(),
        player: info["players"][0].clone(),
        until: Instant::now() + Duration::from_secs(90),
    };
    if available.len() == count - 1 {
        let mut entries = duels
            .waiting
            .extract_if(.., |waiting| available.contains(&waiting.uid))
            .collect::<Vec<_>>();
        entries.push(entry);
        let game = Game::new(context, mode, info, entries);
        duels.games.insert(game.battle_id, game);
    } else {
        duels.waiting.push(entry);
    }
    session.play.multiplayer_mode = Some(mode);
    session.state_mask |= MATCHING;
    Some(player_alter(Some(session.state_mask), None, None))
}

impl Duels {
    fn clean(&mut self) {
        let now = Instant::now();
        self.waiting.retain(|entry| entry.until > now);
        self.games.retain(|_, game| {
            !(game.stage == SETTLE
                && (game.until <= now || game.players.values().all(|player| player.finished)))
                && (game.stage == SETTLE || game.until + Duration::from_secs(300) > now)
        });
    }
}

fn clear(session: &mut Session) -> Packet {
    session.play.multiplayer_mode = None;
    session.play.multiplayer_id = None;
    session.play.multiplayer_revision = None;
    session.state_mask &= !(MATCHING | DUEL_BATTLE);
    player_alter(Some(session.state_mask), None, None)
}

pub(super) async fn poll(session: &mut Session, context: &Context) -> Vec<Packet> {
    let Some(mode) = session.play.multiplayer_mode else {
        return Vec::new();
    };
    let uid = &session.uid;
    let settlement = {
        let mut duels = context.state.arkhub().duels.lock().expect("ArkHub duels");
        duels.clean();
        let candidate = duels.games.values_mut().find(|game| {
            game.mode == mode
                && game.players.get(uid).is_some_and(|player| !player.finished)
                && session
                    .play
                    .multiplayer_id
                    .is_none_or(|id| game.battle_id == id)
        });
        let Some(game) = candidate else {
            let waiting = duels
                .waiting
                .iter_mut()
                .find(|entry| entry.uid == *uid && entry.queue.mode == mode);
            if let Some(entry) = waiting {
                entry.token.clone_from(&session.token);
                return Vec::new();
            }
            return vec![clear(session)];
        };
        game.advance(context);
        let revision = (game.stage, game.round);
        if session.play.multiplayer_id.is_none() && game.stage == LOADING {
            session.play.multiplayer_id = Some(game.battle_id);
            session.play.multiplayer_revision = Some(revision);
            session.state_mask &= !MATCHING;
            return vec![
                joined_packet(&game.info, &game.id, game.battle_id, mode, game.body()),
                player_alter(Some(session.state_mask), None, None),
            ];
        }
        if game.stage != SETTLE {
            if session.play.multiplayer_revision.replace(revision) == Some(revision) {
                return Vec::new();
            }
            return vec![game.stage_packet(uid, &Value::Null)];
        }
        (
            game.battle_id,
            game.winner.as_deref() == Some(uid),
            game.terminated,
        )
    };
    let (battle_id, win, terminated) = settlement;
    let result = if terminated {
        Value::Null
    } else {
        if command(
            context,
            uid,
            "registerMultiplayerDuel",
            json!({"battleId": battle_id, "modeType": mode}),
        )
        .await
        .is_none()
        {
            return Vec::new();
        }
        let Some(result) = command(
            context,
            uid,
            "settleDuel",
            json!({"battleId": battle_id, "modeType": mode, "win": win}),
        )
        .await
        .filter(|result| result["code"] == OK) else {
            return Vec::new();
        };
        result
    };
    let mut output = Vec::new();
    if let Some(game) = context
        .state
        .arkhub()
        .duels
        .lock()
        .expect("ArkHub duels")
        .games
        .get_mut(&battle_id)
    {
        output.push(game.stage_packet(uid, &result));
        game.players
            .get_mut(uid)
            .expect("registered duelist")
            .finished = true;
    }
    clear(session);
    output.push(player_alter(
        Some(session.state_mask),
        result["coin"].as_u64(),
        None,
    ));
    output
}

pub(super) async fn dispatch(
    session: &mut Session,
    context: &Context,
    frame: &Frame,
) -> io::Result<Vec<Packet>> {
    let uid = &session.uid;
    let (sequence, req) = if frame.sub_id == START_DUEL_REQ {
        with_sequence(&frame.body)?
    } else {
        (&[][..], fields(&frame.body)?)
    };
    let mut output = Vec::new();
    {
        let mut duels = context.state.arkhub().duels.lock().expect("ArkHub duels");
        if frame.sub_id == CANCEL_DUEL_REQ
            && session.play.multiplayer_id.is_none()
            && req.num(1) == session.play.multiplayer_mode
        {
            duels.waiting.retain(|entry| entry.uid != *uid);
            if let Some(game) = duels
                .games
                .values_mut()
                .find(|game| game.stage == LOADING && game.players.contains_key(uid))
            {
                game.terminate(context);
            }
            return Ok(vec![clear(session)]);
        }
        let game = session
            .play
            .multiplayer_id
            .and_then(|id| duels.games.get_mut(&id));
        let Some(game) = game.filter(|game| game.players.contains_key(uid)) else {
            return Ok(vec![error_packet(FINISHED)]);
        };
        let battle = req.string(1) == Some(game.id.as_str()) && req.num(2) == Some(game.battle_id);
        let expected = req.num(1) == Some(game.battle_id);
        let player = game.players.get_mut(uid).expect("registered duelist");
        match frame.sub_id {
            START_DUEL_REQ if battle && game.stage == LOADING => {
                player.started = true;
                session.state_mask |= DUEL_BATTLE;
                output.push(response(START_DUEL_RESP, sequence, code_body(OK)));
                output.push(player_alter(Some(session.state_mask), None, None));
            }
            START_DUEL_REQ => {
                return Ok(vec![response(
                    START_DUEL_RESP,
                    sequence,
                    code_body(FINISHED),
                )])
            }
            LOADING_FINISH_REQ if battle && player.started => player.loaded = true,
            LEAVE_DUEL_REQ if battle && game.stage != SETTLE => game.terminate(context),
            ROUND_PREPARE_REQ if expected && game.stage == PREPARE => {
                let mut slots = BTreeSet::new();
                let mut deployed = Vec::new();
                for bytes in req.messages(3) {
                    let id = fields(bytes)?.num(1).unwrap_or_default();
                    if !player.available.contains(&id)
                        || player.used.contains(&id)
                        || !slots.insert(id)
                        || deployed.len() as u64 >= number(&game.info, "characterLimit")
                    {
                        return Ok(vec![error_packet(UNAVAILABLE)]);
                    }
                    deployed.push((id, bytes.to_vec()));
                }
                player.deployed = deployed;
                player.prepared = req.num(2) == Some(1);
                let mut state = ProtoBuilder::new();
                state.string(1, uid).varint(2, u64::from(player.prepared));
                let mut body = ProtoBuilder::new();
                body.bytes(1, state.as_slice());
                for peer in game.players.keys().filter(|peer| *peer != uid) {
                    context
                        .state
                        .arkhub()
                        .notify(peer, packet(ON_OTHER_PREPARE_CHANGE_NOTIFY, body.clone()));
                }
            }
            DUEL_ROUND_RESULT_REPORT_REQ
                if expected && game.stage == BATTLE && req.num(2) == Some(game.round) =>
            {
                if let Some(winner) = req.string(3).filter(|winner| !winner.is_empty()) {
                    if !game.players.contains_key(winner) {
                        return Ok(vec![error_packet(UNAVAILABLE)]);
                    }
                    game.players.get_mut(uid).expect("registered duelist").vote =
                        Some(winner.to_owned());
                }
            }
            UPLOAD_BATTLE_DATA_REQ if expected => {}
            _ => return Ok(vec![error_packet(FINISHED)]),
        }
    }
    output.extend(poll(session, context).await);
    Ok(output)
}
