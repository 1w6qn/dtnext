//! 争锋频道的消息编号来自客户端 EnemyDuelServiceRequestID 和 EnemyDuelProtocolSuit。
//! 服务端 TCP 消息沿用原生 Socket 的大端帧头、String2 与 List2。

use std::io;

use tokio::io::{AsyncRead, AsyncWrite};

pub use crate::autochess::codec::Frame;
use crate::autochess::codec::{self, Reader, Writer};

const MAX_PAYLOAD: usize = 1 << 20;

#[derive(Debug)]
pub enum ClientMessage {
    Heartbeat {
        seq: u32,
        time: u64,
    },
    TeamJoin {
        uid: String,
        team_id: String,
        token: String,
    },
    TeamStart,
    TeamContinue,
    TeamLeave,
    TeamKick {
        uid: String,
    },
    TeamNameCard {
        uid: String,
    },
    TeamAllowNpc {
        allow: bool,
    },
    Join {
        uid: String,
        scene_id: String,
        token: String,
    },
    Ready,
    Quit,
    End,
    Step,
    Action,
    History {
        seq: i32,
    },
    Bet {
        player_id: String,
        side: u8,
        is_player: bool,
        all_in: bool,
    },
    RoundSettle {
        side: u8,
        info: String,
        _info_hash: String,
    },
    FinalSettle,
    Emoji {
        group: String,
        id: String,
    },
    CheckSum {
        _seq: i32,
        _checksum: u32,
    },
    Unknown,
}

impl ClientMessage {
    fn decode(frame: &Frame) -> io::Result<Self> {
        let mut input = Reader::new(&frame.body);
        let message = match frame.message_id {
            1 => Self::Heartbeat {
                seq: input.read_u32()?,
                time: input.read_u64()?,
            },
            201 => Self::Ready,
            203 => Self::Quit,
            205 => Self::End,
            // EnemyDuelServiceAction 只有客户端调试用的 Character/Cheat 指令。
            207 => return Ok(Self::Action),
            209 => Self::Step,
            211 => Self::History {
                seq: input.read_i32()?,
            },
            215 => Self::Bet {
                player_id: input.read_string2()?.to_owned(),
                side: input.read_u8()?,
                is_player: input.read_bool()?,
                all_in: input.read_bool()?,
            },
            217 => Self::RoundSettle {
                side: input.read_u8()?,
                info: input.read_string2()?.to_owned(),
                _info_hash: input.read_string2()?.to_owned(),
            },
            219 => Self::Join {
                uid: input.read_string2()?.to_owned(),
                scene_id: input.read_string2()?.to_owned(),
                token: input.read_string2()?.to_owned(),
            },
            221 => Self::FinalSettle,
            223 => Self::Emoji {
                group: input.read_string2()?.to_owned(),
                id: input.read_string2()?.to_owned(),
            },
            225 => Self::CheckSum {
                _seq: input.read_i32()?,
                _checksum: input.read_u32()?,
            },
            601 => Self::TeamJoin {
                uid: input.read_string2()?.to_owned(),
                team_id: input.read_string2()?.to_owned(),
                token: input.read_string2()?.to_owned(),
            },
            703 => Self::TeamStart,
            705 => Self::TeamContinue,
            709 => Self::TeamLeave,
            713 => Self::TeamKick {
                uid: input.read_string2()?.to_owned(),
            },
            715 => Self::TeamNameCard {
                uid: input.read_string2()?.to_owned(),
            },
            724 => Self::TeamAllowNpc {
                allow: input.read_bool()?,
            },
            _ => return Ok(Self::Unknown),
        };
        input.finish()?;
        Ok(message)
    }
}

/// 调用方应保持单一读取任务。读取中的取消会消耗部分帧，需随连接一起关闭。
pub async fn read_message(
    reader: &mut (impl AsyncRead + Unpin + ?Sized),
) -> io::Result<Option<ClientMessage>> {
    codec::read_frame(reader, MAX_PAYLOAD)
        .await?
        .as_ref()
        .map(ClientMessage::decode)
        .transpose()
}

pub async fn write_frame(
    writer: &mut (impl AsyncWrite + Unpin + ?Sized),
    frame: &Frame,
) -> io::Result<()> {
    codec::write_frame(writer, frame.message_id, &frame.body).await
}

#[derive(Debug, Default, Clone)]
pub struct SceneInfo {
    pub scene_id: String,
    pub address: String,
    pub token: String,
}

impl SceneInfo {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_string2(&self.scene_id)?
            .write_string2(&self.address)?
            .write_string2(&self.token)?;
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct TeamPlayer {
    pub uid: String,
    pub nickname: String,
    pub avatar_type: String,
    pub avatar_id: String,
    pub secretary: String,
    pub secretary_skin: String,
    pub secretary_skin_sp: bool,
    pub state: u8,
    pub conn_leave: bool,
    pub join_ts: u64,
}

impl TeamPlayer {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_string2(&self.uid)?
            .write_string2(&self.nickname)?
            .write_string2(&self.avatar_type)?
            .write_string2(&self.avatar_id)?
            .write_string2(&self.secretary)?
            .write_string2(&self.secretary_skin)?
            .write_bool(self.secretary_skin_sp)
            .write_u8(self.state)
            .write_bool(self.conn_leave)
            .write_u64(self.join_ts);
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct TeamStatus {
    pub state: u8,
    pub owner: String,
    pub end_ts: u64,
    pub stage_id: String,
    pub mode_id: String,
    pub players: Vec<TeamPlayer>,
    pub npc_ids: Vec<String>,
    pub scene: SceneInfo,
    pub allow_npc: bool,
}

impl TeamStatus {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_u8(self.state)
            .write_string2(&self.owner)?
            .write_u64(self.end_ts)
            .write_string2(&self.stage_id)?
            .write_string2(&self.mode_id)?
            .write_list2(&self.players, |out, player| player.write(out))?
            .write_list2(&self.npc_ids, |out, id| out.write_string2(id).map(|_| ()))?;
        self.scene.write(out)?;
        out.write_bool(self.allow_npc);
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct ScenePlayer {
    pub uid: String,
    pub avatar_id: String,
    pub nickname: String,
    pub avatar_type: String,
    pub secretary: String,
    pub secretary_skin: String,
    pub secretary_skin_sp: bool,
    pub have_shield: bool,
}

impl ScenePlayer {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_string2(&self.uid)?
            .write_string2(&self.avatar_id)?
            .write_string2(&self.nickname)?
            .write_string2(&self.avatar_type)?
            .write_string2(&self.secretary)?
            .write_string2(&self.secretary_skin)?
            .write_bool(self.secretary_skin_sp)
            .write_bool(self.have_shield);
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct Join {
    pub code: u32,
    pub now_ts: u64,
    pub scene_create_ts: u64,
    pub new_token: String,
    pub stage_id: String,
    pub stage_seed: u32,
    pub players: Vec<ScenePlayer>,
    pub npc_ids: Vec<String>,
}

impl Join {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_u32(self.code)
            .write_u64(self.now_ts)
            .write_u64(self.scene_create_ts)
            .write_string2(&self.new_token)?
            .write_string2(&self.stage_id)?
            .write_u32(self.stage_seed)
            .write_list2(&self.players, |out, player| player.write(out))?
            .write_list2(&self.npc_ids, |out, id| out.write_string2(id).map(|_| ()))?;
        Ok(())
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Step {
    pub index: u32,
    pub duration: u32,
    pub check_seq: i32,
    pub round: u8,
}

impl Step {
    fn write(&self, out: &mut Writer) {
        // 观战步进的动作列表为空。
        out.write_u32(self.index)
            .write_u32(self.duration)
            .write_u16(0)
            .write_i32(self.check_seq)
            .write_u8(self.round);
    }
}

#[derive(Debug, Default, Clone)]
pub struct Entry {
    pub seed: u32,
    pub seed_history: Vec<u32>,
    pub side_history: Vec<u8>,
}

impl Entry {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_u32(self.seed)
            .write_list2(&self.seed_history, |out, seed| {
                out.write_u32(*seed);
                Ok(())
            })?
            .write_list2(&self.side_history, |out, side| {
                out.write_u8(*side);
                Ok(())
            })?;
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct Bet {
    pub uid: String,
    pub side: u8,
    pub all_in: bool,
    pub streak: u8,
    pub update_ts: u64,
}

impl Bet {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_string2(&self.uid)?
            .write_u8(self.side)
            .write_bool(self.all_in)
            .write_u8(self.streak)
            .write_u64(self.update_ts);
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct Leader {
    pub uid: String,
    pub old_money: u32,
    pub new_money: u32,
    pub max_round: u8,
    pub streak: u8,
    pub result: u8,
    pub bet: u8,
    pub shield_state: u8,
}

impl Leader {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_string2(&self.uid)?
            .write_u32(self.old_money)
            .write_u32(self.new_money)
            .write_u8(self.max_round)
            .write_u8(self.streak)
            .write_u8(self.result)
            .write_u8(self.bet)
            .write_u8(self.shield_state);
        Ok(())
    }
}

#[derive(Debug, Default, Clone)]
pub struct ClientState {
    pub state: u8,
    pub round: u8,
    pub end_ts: u64,
    pub entry: Option<Entry>,
    pub bets: Vec<Bet>,
    pub leaderboard: Vec<Leader>,
}

impl ClientState {
    fn write(&self, out: &mut Writer) -> io::Result<()> {
        out.write_u8(self.state)
            .write_u8(self.round)
            .write_u64(self.end_ts)
            .write_nullable(self.entry.as_ref(), |out, entry| entry.write(out))?
            .write_list2(&self.bets, |out, bet| bet.write(out))?
            .write_list2(&self.leaderboard, |out, item| item.write(out))?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub enum ServerMessage {
    Heartbeat {
        seq: u32,
        time: u64,
    },
    TeamJoin {
        code: u32,
        reason: String,
        time: u64,
    },
    TeamStatus(TeamStatus),
    TeamStart {
        code: u32,
        scene: SceneInfo,
    },
    TeamLeave,
    Kick(u8),
    NameCard(String),
    Join(Join),
    Ready,
    Quit,
    End(u8),
    ActionAck,
    Step(Step),
    History(Vec<Step>),
    ClientState(ClientState),
    BetAck,
    RoundSettleAck,
    FinalSettle,
    Emoji {
        uid: String,
        group: String,
        id: String,
    },
}

impl ServerMessage {
    pub fn encode(&self) -> io::Result<Frame> {
        let mut out = Writer::new();
        let message_id = match self {
            Self::Heartbeat { seq, time } => {
                out.write_u32(*seq).write_u64(*time);
                2
            }
            Self::Ready => 202,
            Self::Quit => 204,
            Self::End(reason) => {
                out.write_u8(*reason);
                206
            }
            Self::ActionAck => 208,
            Self::Step(step) => {
                step.write(&mut out);
                210
            }
            Self::History(steps) => {
                out.write_list2(steps, |out, step| {
                    step.write(out);
                    Ok(())
                })?;
                212
            }
            Self::ClientState(state) => {
                state.write(&mut out)?;
                214
            }
            Self::BetAck => 216,
            Self::RoundSettleAck => 218,
            Self::Join(join) => {
                join.write(&mut out)?;
                220
            }
            Self::FinalSettle => 222,
            Self::Emoji { uid, group, id } => {
                out.write_string2(uid)?
                    .write_string2(group)?
                    .write_string2(id)?;
                224
            }
            Self::TeamJoin { code, reason, time } => {
                out.write_u32(*code).write_string2(reason)?.write_u64(*time);
                602
            }
            Self::TeamStatus(status) => {
                status.write(&mut out)?;
                702
            }
            Self::TeamLeave => 710,
            Self::TeamStart { code, scene } => {
                out.write_u32(*code);
                scene.write(&mut out)?;
                712
            }
            Self::Kick(reason) => {
                out.write_u8(*reason);
                714
            }
            Self::NameCard(card) => {
                out.write_string2(card)?;
                716
            }
        };
        let body = out.into_inner();
        if body.len() > MAX_PAYLOAD {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "争锋频道帧超过载荷限制",
            ));
        }
        Ok(Frame { message_id, body })
    }
}
