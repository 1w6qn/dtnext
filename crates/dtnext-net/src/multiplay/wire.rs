//! The 2021 Multiplay protocol from the EN 4.0.02 ARM64 client.
//! TCPConnection.OnTryToSend (0x172942c) writes big-endian payload length
//! and message ID before the payload.

use std::io::{self, Read};

use base64::{Engine, engine::general_purpose::STANDARD};
use dtnext_rules::multiplay::Squad;
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncWrite};

use crate::autochess::codec::{self, Reader, Writer};

pub(super) use crate::autochess::codec::Frame;

const MAX_FRAME: usize = 256 * 1024;
const MAX_ACTIONS: usize = 64;
const MAX_STATS_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug)]
pub(super) enum Message {
    Heartbeat(Vec<u8>),
    TeamJoin {
        uid: String,
        team_id: String,
        token: String,
        squad: String,
    },
    TeamLeave,
    TeamReady(bool),
    TeamSetting(String),
    TeamSceneStart,
    TeamStatus,
    TeamSquadChange {
        operation: i8,
        index: i8,
        squad: String,
    },
    TeamChat {
        operation: i8,
        param: i32,
    },
    TeamKick(String),
    SceneJoin {
        uid: String,
        scene_id: String,
        token: String,
    },
    SceneReady,
    SceneEnd,
    Action(Vec<Vec<u8>>),
    Step,
    Check {
        sequence: i32,
        checksum: u32,
        hp: i32,
    },
    Settle(Settlement),
    History(u32),
    Pause(i8),
    Mark {
        operation: i8,
        row: i32,
        col: i32,
    },
    PlayerStatus,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Settlement {
    pub result: i32,
    pub checksum: u32,
    pub hp: i32,
    pub kills: i32,
    pub battle_stats: Value,
}

impl Message {
    fn decode(frame: Frame) -> io::Result<Self> {
        let mut input = Reader::new(&frame.body);
        let string = |input: &mut Reader<'_>| input.read_string2().map(str::to_owned);
        let message = match frame.message_id {
            1 => {
                codec::Heartbeat::decode(&frame.body)?;
                return Ok(Self::Heartbeat(frame.body));
            }
            101 => Self::SceneJoin {
                uid: string(&mut input)?,
                scene_id: string(&mut input)?,
                token: string(&mut input)?,
            },
            103 => Self::SceneReady,
            105 => Self::SceneEnd,
            201 => {
                let count = usize::from(input.read_u16()?);
                if count > MAX_ACTIONS {
                    return Err(invalid_data("too many Multiplay actions in one frame"));
                }
                let mut actions = Vec::with_capacity(count);
                for _ in 0..count {
                    let before = input.remaining();
                    read_action(&mut input)?;
                    actions.push(before[..before.len() - input.remaining().len()].to_vec());
                }
                Self::Action(actions)
            }
            203 => Self::Step,
            205 => Self::Check {
                sequence: input.read_i32()?,
                checksum: input.read_u32()?,
                hp: input.read_i32()?,
            },
            // GameSettle.OnWrite 0x1a13c10 uses i32 oprt and only one string.
            207 => Self::Settle(Settlement {
                result: input.read_i32()?,
                checksum: input.read_u32()?,
                hp: input.read_i32()?,
                kills: input.read_i32()?,
                battle_stats: decode_stats(input.read_string2()?).unwrap_or(Value::Null),
            }),
            209 => Self::History(input.read_u32()?),
            211 => Self::Pause(input.read_i8()?),
            213 => Self::Mark {
                operation: input.read_i8()?,
                row: input.read_i32()?,
                col: input.read_i32()?,
            },
            215 => Self::PlayerStatus,
            601 => Self::TeamJoin {
                uid: string(&mut input)?,
                team_id: string(&mut input)?,
                token: string(&mut input)?,
                squad: string(&mut input)?,
            },
            603 => Self::TeamLeave,
            605 => Self::TeamReady(input.read_i8()? != 0),
            607 => Self::TeamSetting(string(&mut input)?),
            609 => Self::TeamSceneStart,
            611 => Self::TeamStatus,
            613 => Self::TeamSquadChange {
                operation: input.read_i8()?,
                index: input.read_i8()?,
                squad: string(&mut input)?,
            },
            615 => Self::TeamChat {
                operation: input.read_i8()?,
                param: input.read_i32()?,
            },
            617 => Self::TeamKick(string(&mut input)?),
            _ => return Ok(Self::Unknown),
        };
        input.finish()?;
        Ok(message)
    }
}

/// PlayerOprtData.ReadFrom 0x1a117d8 reads side, operator, direction, grid,
/// and the character signature. The signature string uses its UTF-8 length.
fn read_action(input: &mut Reader<'_>) -> io::Result<()> {
    input.read_u8()?;
    input.read_u8()?;
    input.read_u8()?;
    input.read_i32()?;
    input.read_i32()?;
    input.read_u32()?;
    input.read_string2()?;
    Ok(())
}

pub(super) fn bound_action(mut raw: Vec<u8>, position: i32) -> Option<Vec<u8>> {
    let [side, operation, ..] = raw.as_mut_slice() else {
        return None;
    };
    if !matches!(position, 1 | 2) || !matches!(*operation, 1..=3) {
        return None;
    }
    *side = position as u8;
    Some(raw)
}

fn decode_stats(encoded: &str) -> Option<Value> {
    let compressed = STANDARD.decode(encoded).ok()?;
    let mut decoded = Vec::new();
    ZlibDecoder::new(compressed.as_slice())
        .take(MAX_STATS_BYTES + 1)
        .read_to_end(&mut decoded)
        .ok()?;
    if decoded.len() as u64 > MAX_STATS_BYTES {
        return None;
    }
    dtnext_json::from_slice(&decoded).ok()
}

pub(super) async fn read<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<Option<Message>> {
    codec::read_frame(reader, MAX_FRAME)
        .await?
        .map(Message::decode)
        .transpose()
}

pub(super) async fn write<W: AsyncWrite + Unpin>(writer: &mut W, frame: &Frame) -> io::Result<()> {
    codec::write_frame(writer, frame.message_id, &frame.body).await
}

pub(super) fn empty(message_id: u32) -> Frame {
    Frame {
        message_id,
        body: Vec::new(),
    }
}

pub(super) fn heartbeat(body: Vec<u8>) -> Frame {
    Frame {
        message_id: 2,
        body,
    }
}

fn frame(message_id: u32, output: Writer) -> Frame {
    Frame {
        message_id,
        body: output.into_inner(),
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct SceneInfo<'a> {
    pub scene_id: &'a str,
    pub address: &'a str,
    pub token: &'a str,
}

impl SceneInfo<'_> {
    fn write(&self, output: &mut Writer) -> io::Result<()> {
        output
            .write_string2(self.scene_id)?
            .write_string2(self.address)?
            .write_string2(self.token)?;
        Ok(())
    }
}

pub(super) struct TeamPlayer<'a> {
    pub uid: &'a str,
    pub brief_data: &'a [u8],
    pub position: i32,
    pub current_squad: i8,
    pub state: u8,
}

pub(super) struct TeamStatus<'a> {
    pub state: i8,
    pub stage_id: &'a str,
    pub owner_id: &'a str,
    pub force_end_ts: i32,
    pub players: &'a [TeamPlayer<'a>],
    pub scene: SceneInfo<'a>,
}

pub(super) fn team_join(code: i32, reason: &str) -> io::Result<Frame> {
    let mut output = Writer::new();
    output.write_i32(code).write_string2(reason)?;
    Ok(frame(602, output))
}

pub(super) fn team_start(code: u32, scene: &SceneInfo<'_>) -> io::Result<Frame> {
    let mut output = Writer::new();
    output.write_u32(code);
    scene.write(&mut output)?;
    Ok(frame(610, output))
}

/// TeamStatusRet.OnRead 0x1b8e258 and PlayerStatus.Read 0x1b8c750.
pub(super) fn team_status(status: &TeamStatus<'_>) -> io::Result<Frame> {
    let mut output = Writer::new();
    output
        .write_i8(status.state)
        .write_string2(status.stage_id)?
        .write_string2(status.owner_id)?
        .write_i32(status.force_end_ts)
        .write_list2(status.players, |output, player| {
            output.write_string2(player.uid)?;
            write_byte_array(output, player.brief_data)?;
            output
                .write_i32(player.position)
                .write_i8(player.current_squad)
                .write_u8(player.state);
            Ok(())
        })?;
    status.scene.write(&mut output)?;
    Ok(frame(612, output))
}

pub(super) fn chat(uid: &str, operation: i8, param: i32) -> io::Result<Frame> {
    let mut output = Writer::new();
    output
        .write_string2(uid)?
        .write_i8(operation)
        .write_i32(param);
    Ok(frame(616, output))
}

pub(super) fn kick(operation: i8) -> Frame {
    let mut output = Writer::new();
    output.write_i8(operation);
    frame(618, output)
}

#[derive(Serialize)]
struct UserBrief<'a> {
    uid: &'a str,
    info: &'a str,
    squads: &'a [Option<Squad>],
}

pub(super) fn encode_brief(uid: &str, info: &str, squads: &[Option<Squad>]) -> io::Result<Vec<u8>> {
    compress_json(&UserBrief { uid, info, squads })
}

fn compress_json(value: &impl Serialize) -> io::Result<Vec<u8>> {
    // Despite the ZipUtils names, DecompressFromZipBytes (0x1e67e70)
    // constructs a SharpZipLib Inflater with its zlib header enabled.
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    serde_json::to_writer(&mut encoder, value)?;
    encoder.finish()
}

fn write_byte_array(output: &mut Writer, bytes: &[u8]) -> io::Result<()> {
    let length = u16::try_from(bytes.len()).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "Multiplay byte array exceeds u16 length",
        )
    })?;
    output.write_u16(length).write_bytes(bytes);
    Ok(())
}

pub(super) struct SceneUser<'a> {
    pub uid: &'a str,
    pub squad: &'a Squad,
    pub position: i32,
}

pub(super) struct SceneStatus<'a> {
    pub code: i32,
    pub create_ts: i32,
    pub force_end_ts: i32,
    pub new_token: &'a str,
    pub stage_id: &'a str,
    pub stage_seed: i32,
    pub users: &'a [SceneUser<'a>],
}

/// SceneJoinRet.OnRead 0x1a148f8 reads separate UID-keyed lists for squads and floors.
pub(super) fn scene_join(status: &SceneStatus<'_>) -> io::Result<Frame> {
    let mut output = Writer::new();
    output
        .write_i32(status.code)
        .write_i32(status.create_ts)
        .write_i32(status.force_end_ts)
        .write_string2(status.new_token)?
        .write_string2(status.stage_id)?
        .write_i32(status.stage_seed)
        .write_list2(status.users, |output, user| {
            output.write_string2(user.uid)?;
            write_byte_array(output, &compress_json(user.squad)?)
        })?
        .write_list2(status.users, |output, user| {
            output.write_string2(user.uid)?.write_i32(user.position);
            Ok(())
        })?;
    Ok(frame(102, output))
}

pub(super) fn scene_end(reason: u32) -> Frame {
    let mut output = Writer::new();
    output.write_u32(reason);
    frame(106, output)
}

pub(super) fn player_status(uid: &str, status: i8) -> io::Result<Frame> {
    let mut output = Writer::new();
    output.write_string2(uid)?.write_i8(status);
    Ok(frame(216, output))
}

pub(super) fn pause(uid: &str, operation: i8) -> io::Result<Frame> {
    let mut output = Writer::new();
    output.write_string2(uid)?.write_i8(operation);
    Ok(frame(212, output))
}

pub(super) fn mark(uid: &str, operation: i8, row: i32, col: i32) -> io::Result<Frame> {
    let mut output = Writer::new();
    output
        .write_string2(uid)?
        .write_i8(operation)
        .write_i32(row)
        .write_i32(col);
    Ok(frame(214, output))
}

/// StepData.ReadFrom 0x1b90068 places the check sequence and pause after the actions.
pub(super) fn step(
    index: u32,
    duration: u32,
    check_seq: i32,
    pause: u8,
    actions: &[Vec<u8>],
) -> io::Result<Frame> {
    let mut output = Writer::new();
    output
        .write_u32(index)
        .write_u32(duration)
        .write_list2(actions, |output, action| {
            output.write_bytes(action);
            Ok(())
        })?
        .write_i32(check_seq)
        .write_u8(pause);
    Ok(frame(204, output))
}

pub(super) fn history(steps: &[Frame]) -> io::Result<Frame> {
    let mut output = Writer::new();
    output.write_list2(steps, |output, step| {
        output.write_bytes(&step.body);
        Ok(())
    })?;
    Ok(frame(210, output))
}

pub(super) fn check(fail_sequence: i32) -> Frame {
    let mut output = Writer::new();
    output.write_i32(fail_sequence);
    frame(206, output)
}

pub(super) fn settle(result: u8, has_settle: bool, start: i32, end: i32) -> Frame {
    let mut output = Writer::new();
    output
        .write_u8(result)
        .write_bool(has_settle)
        .write_i32(start)
        .write_i32(end);
    frame(208, output)
}

fn invalid_data(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub(super) fn invalid() -> io::Error {
    invalid_data("invalid Multiplay message")
}
