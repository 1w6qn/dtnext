//! 争锋频道的消息编号来自客户端 EnemyDuelServiceRequestID 和 EnemyDuelProtocolSuit。
//! 服务端 TCP 消息沿用原生 Socket 的大端帧头、String2 与 List2。

use std::io;

use tokio::io::AsyncRead;

pub use crate::autochess::codec::Frame;
use crate::autochess::codec::{self, wire_records, wire_requests, Reader, WriteField, Writer};

const MAX_PAYLOAD: usize = 1 << 20;

wire_requests! {
    #[derive(Debug)]
    pub enum ClientMessage {
        1 => Heartbeat { seq: u32, time: u64 },
        601 => TeamJoin {
            uid: String,
            team_id: String,
            token: String,
        },
        703 => TeamStart,
        705 => TeamContinue,
        709 => TeamLeave,
        713 => TeamKick { uid: String },
        715 => TeamNameCard { uid: String },
        724 => TeamAllowNpc { allow: bool },
        219 => Join {
            uid: String,
            scene_id: String,
            token: String,
        },
        201 => Ready,
        203 => Quit,
        205 => End,
        209 => Step,
        207 => Action,
        211 => History { seq: i32 },
        215 => Bet {
            player_id: String,
            side: u8,
            is_player: bool,
            all_in: bool,
        },
        217 => RoundSettle {
            side: u8,
            info: String,
            _info_hash: String,
        },
        221 => FinalSettle,
        223 => Emoji { group: String, id: String },
        225 => CheckSum { _seq: i32, _checksum: u32 },
        ; Unknown
    }
}

impl ClientMessage {
    fn decode(frame: &Frame) -> io::Result<Self> {
        // EnemyDuelServiceAction 只有客户端调试用的 Character/Cheat 指令，不解析其正文。
        let body = if frame.message_id == 207 { &[][..] } else { frame.body.as_slice() };
        Ok(Self::parse(frame.message_id, body, false)?.unwrap_or(Self::Unknown))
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

wire_records! {
    #[derive(Debug, Default, Clone)]
    struct SceneInfo {
        scene_id: String,
        address: String,
        token: String,
    }

    #[derive(Debug, Default, Clone)]
    struct TeamPlayer {
        uid: String,
        nickname: String,
        avatar_type: String,
        avatar_id: String,
        secretary: String,
        secretary_skin: String,
        secretary_skin_sp: bool,
        state: u8,
        conn_leave: bool,
        join_ts: u64,
    }

    #[derive(Debug, Default, Clone)]
    struct TeamStatus {
        state: u8,
        owner: String,
        end_ts: u64,
        stage_id: String,
        mode_id: String,
        players: Vec<TeamPlayer>,
        npc_ids: Vec<String>,
        scene: SceneInfo,
        allow_npc: bool,
    }

    #[derive(Debug, Default, Clone)]
    struct ScenePlayer {
        uid: String,
        avatar_id: String,
        nickname: String,
        avatar_type: String,
        secretary: String,
        secretary_skin: String,
        secretary_skin_sp: bool,
        have_shield: bool,
    }

    #[derive(Debug, Default, Clone)]
    struct Join {
        code: u32,
        now_ts: u64,
        scene_create_ts: u64,
        new_token: String,
        stage_id: String,
        stage_seed: u32,
        players: Vec<ScenePlayer>,
        npc_ids: Vec<String>,
    }

    #[derive(Debug, Default, Clone)]
    struct Entry {
        seed: u32,
        seed_history: Vec<u32>,
        side_history: Vec<u8>,
    }

    #[derive(Debug, Default, Clone)]
    struct Bet {
        uid: String,
        side: u8,
        all_in: bool,
        streak: u8,
        update_ts: u64,
    }

    #[derive(Debug, Default, Clone)]
    struct Leader {
        uid: String,
        old_money: u32,
        new_money: u32,
        max_round: u8,
        streak: u8,
        result: u8,
        bet: u8,
        shield_state: u8,
    }

    #[derive(Debug, Default, Clone)]
    struct ClientState {
        state: u8,
        round: u8,
        end_ts: u64,
        entry: Option<Entry>,
        bets: Vec<Bet>,
        leaderboard: Vec<Leader>,
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Step {
    pub index: u32,
    pub duration: u32,
    pub check_seq: i32,
    pub round: u8,
}

impl WriteField for Step {
    fn put(&self, out: &mut Writer, _: bool) -> io::Result<()> {
        // 观战步进的动作列表为空。
        out.write_u32(self.index)
            .write_u32(self.duration)
            .write_u16(0)
            .write_i32(self.check_seq)
            .write_u8(self.round);
        Ok(())
    }
}

macro_rules! server_messages {
    ($($id:literal => $variant:ident $(($item:ident: $ty:ty))? $({ $($field:ident: $kind:ty),+ })?,)+) => {
        #[derive(Debug, Clone)]
        pub enum ServerMessage {
            $($variant $(($ty))? $({ $($field: $kind),+ })?,)+
        }

        impl ServerMessage {
            pub fn encode(&self) -> io::Result<Frame> {
                let mut out = Writer::new();
                let message_id = match self {
                    $(Self::$variant $(($item))? $({ $($field),+ })? => {
                        $($item.put(&mut out, false)?;)?
                        $($($field.put(&mut out, false)?;)+)?
                        $id
                    })+
                };
                let frame = out.into_frame(message_id);
                if frame.body.len() > MAX_PAYLOAD {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "争锋频道帧超过载荷限制"));
                }
                Ok(frame)
            }
        }
    };
}

server_messages! {
    2 => Heartbeat { seq: u32, time: u64 },
    602 => TeamJoin { code: u32, reason: String, time: u64 },
    702 => TeamStatus(status: TeamStatus),
    712 => TeamStart { code: u32, scene: SceneInfo },
    710 => TeamLeave,
    714 => Kick(reason: u8),
    716 => NameCard(card: String),
    220 => Join(join: Join),
    202 => Ready,
    204 => Quit,
    206 => End(reason: u8),
    208 => ActionAck,
    210 => Step(step: Step),
    212 => History(steps: Vec<Step>),
    214 => ClientState(state: ClientState),
    216 => BetAck,
    218 => RoundSettleAck,
    222 => FinalSettle,
    224 => Emoji { uid: String, group: String, id: String },
}
