use std::io::{self, Cursor, Read};

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncWrite};

use super::room::{Card, Member, Room, Scene};
use crate::autochess::codec::{self, Frame, Reader, Writer};

const MAX_FRAME: usize = 256 * 1024;
const MAX_MOVES: usize = 64;

pub(super) fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid MultiplayV3 message")
}

#[derive(Debug)]
pub(super) enum Message {
    Heartbeat(Vec<u8>),
    Join {
        uid: String,
        target: String,
        token: String,
        battle: bool,
    },
    Leave,
    ShowReady(bool),
    Chat(String, String),
    Verify2Chat(u8, String),
    Kick(String),
    Pick(i32, bool),
    Confirm(Vec<Choice>, bool),
    SquadReady(bool),
    ChooseStage(i8, String),
    ChoosePos(i8),
    RoomReady(bool),
    NameCard(String),
    Slot(i32, bool),
    Reverse(bool),
    Like(String),
    Continue,
    Ready,
    Quit,
    Settle(Settlement),
    End,
    Action(Vec<Vec<u8>>),
    Step,
    Check(i32, u32, i32),
    History(u32),
    Mark(Vec<u8>),
    Verify2Mark(u8, i32, i32),
    Pause(i8),
    Status,
    Unknown,
}

#[derive(Clone, Debug)]
pub(super) struct Choice {
    pub id: i32,
    pub skill: i32,
    pub equip: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Settlement {
    pub result: u8,
    pub checksum: u32,
    pub hp: i32,
    pub kills: i32,
    pub result_info: Value,
    pub battle_stats: Value,
}

impl Settlement {
    pub fn outcome(&self) -> Value {
        json!({
            "oprt":self.result,
            "win": self.result == 0,
            "checkSum":self.checksum,
            "hp":self.hp,
            "killCnt":self.kills,
            "resultInfo":self.result_info,
            "battleStats":self.battle_stats,
        })
    }
}

fn decode_stats(text: &str) -> Option<Value> {
    if let Ok(value) = dtnext_json::from_str(text) {
        return Some(value);
    }
    let archive = STANDARD.decode(text).ok()?;
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).ok()?;
    if archive.len() != 1 {
        return None;
    }
    const MAX_STATS_BYTES: u64 = 2 * 1024 * 1024;
    let stats = archive.by_index(0).ok()?;
    if stats.size() > MAX_STATS_BYTES {
        return None;
    }
    let mut decoded = Vec::new();
    stats
        .take(MAX_STATS_BYTES + 1)
        .read_to_end(&mut decoded)
        .ok()?;
    if decoded.len() as u64 > MAX_STATS_BYTES {
        return None;
    }
    dtnext_json::from_slice(&decoded).ok()
}

impl Message {
    fn decode(frame: Frame, verify2: bool) -> io::Result<Self> {
        let mut input = Reader::new(&frame.body);
        let string = |input: &mut Reader<'_>| input.read_string2().map(str::to_owned);
        let message = match frame.message_id {
            1 if frame.body.len() == 12 => return Ok(Self::Heartbeat(frame.body)),
            101 | 601 => Self::Join {
                uid: string(&mut input)?,
                target: string(&mut input)?,
                token: string(&mut input)?,
                battle: frame.message_id == 101,
            },
            103 => Self::Ready,
            105 => Self::Quit,
            107 => Self::Settle(Settlement {
                result: input.read_u8()?,
                checksum: input.read_u32()?,
                hp: input.read_i32()?,
                kills: input.read_i32()?,
                result_info: dtnext_json::from_str(input.read_string2()?).unwrap_or(Value::Null),
                battle_stats: decode_stats(input.read_string2()?).unwrap_or(Value::Null),
            }),
            109 => Self::End,
            111 => Self::Action(bounded_list(&mut input, MAX_MOVES, |input| {
                let before = input.remaining();
                input.read_u8()?;
                let kind = input.read_u8()?;
                let parameters = input.read_u16()?;
                if (kind == 0 && parameters != 5) || (kind != 0 && parameters != 1) || kind > 5 {
                    return Err(invalid());
                }
                let first_param = input.read_i32()?;
                // Battle-operator debug commands are not accepted by the relay.
                if kind == 0 && !matches!(first_param, 0..=2) {
                    return Err(invalid());
                }
                input.read_bytes(usize::from(parameters - 1) * 4)?;
                let strings = input.read_u16()?;
                match (kind, strings) {
                    (0, 1) if input.read_string2()?.len() <= 1024 => {}
                    (1..=5, 0) => {}
                    _ => return Err(invalid()),
                }
                Ok(before[..before.len() - input.remaining().len()].to_vec())
            })?),
            113 => Self::Step,
            115 => Self::Check(input.read_i32()?, input.read_u32()?, input.read_i32()?),
            117 => Self::History(input.read_u32()?),
            119 if verify2 => Self::Verify2Mark(input.read_u8()?, input.read_i32()?, input.read_i32()?),
            119 => return Ok(Self::Mark(read_mark(frame.body)?)),
            211 => Self::Pause(input.read_i8()?),
            215 => Self::Status,
            603 => Self::Leave,
            605 => Self::ShowReady(input.read_bool()?),
            615 if verify2 => Self::Verify2Chat(input.read_u8()?, string(&mut input)?),
            615 => Self::Chat(string(&mut input)?, string(&mut input)?),
            617 => Self::Kick(string(&mut input)?),
            619 => Self::Pick(input.read_i32()?, input.read_bool()?),
            621 => Self::Confirm(
                bounded_list(&mut input, 24, |input| {
                    Ok(Choice {
                        id: input.read_i32()?,
                        skill: input.read_i32()?,
                        equip: string(input)?,
                    })
                })?,
                input.read_bool()?,
            ),
            623 => Self::SquadReady(input.read_bool()?),
            625 => Self::ChooseStage(input.read_i8()?, string(&mut input)?),
            627 => Self::ChoosePos(input.read_i8()?),
            629 => Self::RoomReady(input.read_bool()?),
            631 => Self::NameCard(string(&mut input)?),
            635 => Self::Slot(input.read_i32()?, input.read_bool()?),
            637 if !verify2 => Self::Reverse(input.read_bool()?),
            639 if !verify2 => Self::Like(string(&mut input)?),
            641 if !verify2 => Self::Continue,
            _ => return Ok(Self::Unknown),
        };
        input.finish()?;
        Ok(message)
    }
}

fn bounded_list<T>(
    input: &mut Reader<'_>,
    limit: usize,
    mut read: impl FnMut(&mut Reader<'_>) -> io::Result<T>,
) -> io::Result<Vec<T>> {
    let count = usize::from(input.read_u16()?);
    if count > limit {
        return Err(invalid());
    }
    (0..count).map(|_| read(input)).collect()
}

fn read_mark(body: Vec<u8>) -> io::Result<Vec<u8>> {
    let mut bytes = Reader::new(&body);
    bytes.read_u8()?;
    let (ints, strings) = match bytes.read_u8()? {
        0 => (3, 0),
        1 => (4, 1),
        2 => (0, 2),
        _ => return Err(invalid()),
    };
    if bytes.read_u16()? != ints {
        return Err(invalid());
    }
    bytes.read_bytes(usize::from(ints) * 4)?;
    if bytes.read_u16()? != strings {
        return Err(invalid());
    }
    for _ in 0..strings {
        bytes.read_string2()?;
    }
    bytes.finish()?;
    Ok(body)
}

pub(super) async fn read(reader: &mut (impl AsyncRead + Unpin), verify2: bool) -> io::Result<Option<Message>> {
    codec::read_frame(reader, MAX_FRAME)
        .await?
        .map(|frame| Message::decode(frame, verify2))
        .transpose()
}

pub(super) async fn write(writer: &mut (impl AsyncWrite + Unpin), frame: Frame) -> io::Result<()> {
    codec::write_frame(writer, frame.message_id, &frame.body).await
}

pub(super) fn frame(message_id: u32, out: Writer) -> Frame {
    Frame {
        message_id,
        body: out.into_inner(),
    }
}

pub(super) fn empty(message_id: u32) -> Frame {
    Frame {
        message_id,
        body: Vec::new(),
    }
}

pub(super) fn number(message_id: u32, value: u8) -> Frame {
    Frame {
        message_id,
        body: vec![value],
    }
}

pub(super) fn strings(message_id: u32, values: &[&str]) -> io::Result<Frame> {
    let mut output = Writer::new();
    for value in values {
        output.write_string2(value)?;
    }
    Ok(frame(message_id, output))
}

pub(super) fn team_join(code: i32, now: i64) -> io::Result<Frame> {
    let mut out = Writer::new();
    out.write_i32(code).write_string2("")?.write_i64(now);
    Ok(frame(602, out))
}

pub(super) fn team_status(room: &Room, viewer: &str) -> io::Result<Frame> {
    let mut out = Writer::new();
    let verify2 = room.verify2();
    out.write_i8(room.phase)
        .write_string2(&room.owner)?
        .write_i8(room.position)
        .write_i8(room.random_stage);
    if !verify2 {
        let stages = room.selectable_stages();
        out.write_list2(&stages, |out, stage| out.write_string(stage).map(|_| ()))?;
    }
    out.write_i64(room.deadline)
        .write_string2(&room.stage)?;
    if !verify2 {
        out.write_bool(room.reverse);
    }
    let members = room.members.iter().collect::<Vec<_>>();
    out.write_list2(&members, |out, (uid, member)| {
        if verify2 { write_verify2_member(out, uid, member, room) }
        else { write_member(out, uid, member, room, room.member_state_for(viewer, uid, member)) }
    })?;
    write_scene_ticket(&mut out, room, viewer)?;
    let turn = room.turn.as_deref().unwrap_or_default();
    let disputed: Vec<_> = room.disputed.iter().collect();
    out.write_string2(turn)?
        .write_i8(room.picks)
        .write_i8(room.pick_max)
        .write_bool(room.must_pick)
        .write_list2(&disputed, |out, char_id| {
            out.write_string2(char_id).map(|_| ())
        })?
        .write_i64(room.pick_end)
        .write_i16(20)
        .write_i8(if room.turn.is_some() { 1 } else { 2 });
    Ok(frame(612, out))
}

fn write_member(
    out: &mut Writer, uid: &str, member: &Member, room: &Room, state: u8,
) -> io::Result<()> {
    let profile = &member.profile;
    out.write_string2(uid)?
        .write_i8(member.position)
        .write_string2(
            profile["nickName"]
                .as_str()
                .or(profile["nickname"].as_str())
                .unwrap_or(uid),
        )?
        .write_string2(string(&profile["avatar"], "type"))?
        .write_string2(string(&profile["avatar"], "id"))?
        .write_string2(string(profile, "secretary"))?
        .write_string2(string(profile, "secretarySkinId"))?
        .write_bool(boolean(profile, "secretarySkinSp"))
        .write_string2(string(profile, "nameCardSkinId"))?
        .write_u8(u8::try_from(number_field(profile, "nameCardSkinTmpl")).unwrap_or(0));
    let titles: Vec<_> = profile["title"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .take(2)
        .collect();
    out.write_list2(&titles, |out, title| out.write_string2(title).map(|_| ()))?;
    out.write_bool(room.mentor_uid == uid)
        .write_i32(number_field(profile, "level"))
        .write_bool(member.likes)
        .write_u8(state)
        .write_bool(member.seat.is_none())
        .write_bool(true);
    out.write_list2(&member.prefer, write_basic_card)?
        .write_list2(&member.backup, write_basic_card)?
        .write_string2(&member.buff)?
        .write_list2(&member.prefer, |out, card| {
            out.write_i32(card.id);
            Ok(())
        })?
        .write_list2(&member.backup, |out, card| {
            out.write_i32(card.id);
            Ok(())
        })?
        .write_u16(0)
        .write_list2(&member.temporary, |out, card| {
            out.write_string2(&card.char_id)?.write_i32(card.id);
            Ok(())
        })?;
    out.write_list2(&member.selected, write_slot)?;
    Ok(())
}

fn write_verify2_member(out: &mut Writer, uid: &str, member: &Member, room: &Room) -> io::Result<()> {
    let profile = &member.profile;
    out.write_string2(uid)?
        .write_i8(member.position)
        .write_string2(profile["nickName"].as_str().or(profile["nickname"].as_str()).unwrap_or(uid))?
        .write_string2(string(&profile["avatar"], "type"))?
        .write_string2(string(&profile["avatar"], "id"))?
        .write_string2(string(profile, "secretary"))?
        .write_string2(string(profile, "secretarySkinId"))?
        .write_bool(room.mentor_uid == uid)
        .write_i32(number_field(profile, "level"))
        .write_u8(member.state.min(7))
        .write_bool(member.seat.is_none());
    let card_ids = |out: &mut Writer, card: &Card| {
        out.write_i32(card.id);
        Ok(())
    };
    out.write_list2(&member.prefer, card_ids)?
        .write_list2(&member.backup, card_ids)?
        .write_list2(&member.backup_overlap, |out, id| { out.write_i32(*id); Ok(()) })?
        .write_list2(&member.temporary, |out, card| {
            out.write_string2(&card.char_id)?.write_i32(card.id);
            Ok(())
        })?
        .write_list2(&member.selected, write_verify2_slot)?;
    Ok(())
}

fn write_verify2_slot(out: &mut Writer, card: &Card) -> io::Result<()> {
    out.write_i32(card.id)
        .write_string2(&card.char_id)?
        .write_i32(card.level).write_i32(card.phase)
        .write_i32(card.favor).write_i32(card.potential)
        .write_i32(card.skill).write_i32(card.main_skill_level).write_i32(card.specialize())
        .write_string2(&card.skin)?.write_string2(&card.equip)?
        .write_i32(card.equip_level()).write_string2(&card.template)?;
    Ok(())
}

fn write_basic_card(out: &mut Writer, card: &Card) -> io::Result<()> {
    card.identity(out)?;
    out.write_string2(&card.template)?
        .write_i32(card.main_skill_level);
    out.write_list2(&card.skills, |out, (unlock, spec)| {
        out.write_i32(*unlock).write_i32(*spec);
        Ok(())
    })?
    .write_i32(card.skill)
    .write_string2(&card.equip)?;
    let equips = card.equips.iter().collect::<Vec<_>>();
    out.write_list2(&equips, |out, (id, (hide, lock, level))| {
        out.write_string2(id)?
            .write_i32(*hide)
            .write_i32(*lock)
            .write_i32(*level);
        Ok(())
    })?
    .write_string2(&card.skin)?;
    Ok(())
}

fn write_slot(out: &mut Writer, card: &Card) -> io::Result<()> {
    card.identity(out)?;
    out.write_i32(card.skill)
        .write_i32(card.main_skill_level)
        .write_i32(card.specialize())
        .write_string2(&card.skin)?
        .write_string2(&card.equip)?
        .write_i32(card.equip_level())
        .write_string2(&card.template)?;
    Ok(())
}

fn write_scene_card(out: &mut Writer, card: &Card) -> io::Result<()> {
    write_slot(out, card)
}

fn write_scene_ticket(out: &mut Writer, room: &Room, viewer: &str) -> io::Result<()> {
    let ticket = room
        .active_scene()
        .and_then(|scene| scene.players.get(viewer).map(|player| (scene, player)));
    if let Some((scene, player)) = ticket {
        out.write_string2(&scene.id)?
            .write_string2(&room.address)?
            .write_string2(&player.token)?;
    } else {
        out.write_string2("")?
            .write_string2("")?
            .write_string2("")?;
    }
    Ok(())
}

pub(super) fn scene_ticket(room: &Room, viewer: &str) -> io::Result<Frame> {
    let mut out = Writer::new();
    out.write_u32(0);
    write_scene_ticket(&mut out, room, viewer)?;
    Ok(frame(610, out))
}

fn scene_header(
    code: i32,
    now: i64,
    created: i64,
    end: i64,
    token: &str,
    stage: &str,
    seed: i32,
    reverse: bool,
    verify2: bool,
) -> io::Result<Writer> {
    let mut out = Writer::new();
    out.write_i32(code)
        .write_i64(now)
        .write_i64(created)
        .write_i64(end)
        .write_string2(token)?
        .write_string2(stage)?
        .write_i32(seed);
    if !verify2 { out.write_bool(reverse); }
    Ok(out)
}

pub(super) fn scene_join(scene: &Scene, viewer: &str, now: i64) -> io::Result<Frame> {
    let mut out = scene_header(
        0,
        now,
        scene.when,
        scene.deadline,
        &scene.players[viewer].token,
        &scene.stage,
        scene.seed,
        scene.reverse,
        scene.verify2,
    )?;
    let players = scene.players.iter().collect::<Vec<_>>();
    out.write_list2(&players, |out, (uid, player)| {
        out.write_string2(uid)?;
        if scene.verify2 {
            out.write_i8(player.position)
                .write_string2(string(&player.profile, "nickName"))?
                .write_i32(number_field(&player.profile, "level"))
                .write_list2(&player.cards, write_verify2_slot)?
                .write_i32(0);
        } else {
            out.write_i8(player.position)
                .write_list2(&player.cards, write_scene_card)?
                .write_string2(&player.buff)?
                .write_i32(0);
        }
        Ok(())
    })?;
    Ok(frame(102, out))
}

pub(super) fn scene_reject(now: i64, verify2: bool) -> io::Result<Frame> {
    let mut out = scene_header(101, now, 0, 0, "", "", 0, false, verify2)?;
    out.write_u16(0);
    Ok(frame(102, out))
}

pub(super) fn uid_number(message_id: u32, uid: &str, value: u8) -> io::Result<Frame> {
    let mut out = Writer::new();
    out.write_string2(uid)?.write_u8(value);
    Ok(frame(message_id, out))
}

pub(super) fn settled(result: u8, start: i64, end: i64) -> Frame {
    let mut out = Writer::new();
    out.write_u8(result)
        .write_bool(true)
        .write_i64(start)
        .write_i64(end);
    frame(108, out)
}

pub(super) fn step(sequence: u32, ms: u32, movements: &[Vec<u8>]) -> io::Result<Frame> {
    let mut out = Writer::new();
    out.write_u32(sequence)
        .write_u32(ms)
        .write_list2(movements, |out, movement| {
            out.write_bytes(movement);
            Ok(())
        })?
        .write_i32(-1);
    Ok(frame(114, out))
}

pub(super) fn history(steps: &[&Frame]) -> io::Result<Frame> {
    let mut out = Writer::new();
    out.write_list2(steps, |out, step| {
        out.write_bytes(&step.body);
        Ok(())
    })?;
    Ok(frame(118, out))
}

pub(super) fn string<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

pub(super) fn number_field(value: &Value, key: &str) -> i32 {
    value[key]
        .as_i64()
        .and_then(|value| value.try_into().ok())
        .unwrap_or_default()
}

fn boolean(value: &Value, key: &str) -> bool {
    value[key]
        .as_bool()
        .unwrap_or_else(|| number_field(value, key) != 0)
}
