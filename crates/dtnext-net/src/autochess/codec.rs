//! AutoChess native Socket framing and DataStream encoding.
//!
//! Verified against the installed GameAssembly.dll (SHA256
//! CF7956BF88A61986859EF55C026D231713E2D12CF69FFD9A19779AB491CF76FF).
//! ServerNetMsgSerializer.Serialize (RVA 0x2bcc0e0) writes payload length,
//! message ID, then payload. ByteArray defaults to big endian (0x3e4d770),
//! String2 uses a UTF-8 byte length (0x3e4c130), and List2 uses a u16 count.
//! IRRP adds an i32 request ID before the protocol body (0x2bc6be0).

use std::future::poll_fn;
use std::io;
use std::pin::Pin;
use std::task::Poll;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

pub const HEADER_LEN: usize = 8;

pub mod message_id {
    pub const HEARTBEAT_UP: u32 = 1;
    pub const HEARTBEAT_DN: u32 = 2;
    pub const JOIN_UP: u32 = 5;
    pub const JOIN_DN: u32 = 6;
    pub const BATTLE_QUIT_UP: u32 = 105;
    pub const BATTLE_PLAYER_KICK_DN: u32 = 110;
    pub const BATTLE_ALL_STATE_SYNC_DN: u32 = 300;
    pub const BATTLE_CHANGE_STATUS_DN: u32 = 302;
    pub const BATTLE_LOADING_READY_UP: u32 = 303;
    pub const BATTLE_PREPARATION_STATUS_DN: u32 = 306;
    pub const BATTLE_PREPARATION_READY_UP: u32 = 307;
    pub const BATTLE_PLAYER_STATUS_DN: u32 = 310;
    pub const BATTLE_SELF_FINISH_UP: u32 = 311;
    pub const BATTLE_HELP_FINISH_UP: u32 = 313;
    pub const BATTLE_SHOP_REFRESH_UP: u32 = 315;
    pub const BATTLE_SHOP_BUY_UP: u32 = 317;
    pub const BATTLE_SHOP_FROZEN_UP: u32 = 319;
    pub const BATTLE_SHOP_FROZEN_DN: u32 = 320;
    pub const BATTLE_SHOP_UPGRADE_UP: u32 = 321;
    pub const BATTLE_USE_EQUIP_UP: u32 = 323;
    pub const BATTLE_DESTROY_CHESS_UP: u32 = 325;
    pub const BATTLE_CHANGE_POSITION_UP: u32 = 327;
    pub const BATTLE_CHANGE_POSITION_DN: u32 = 328;
    pub const BATTLE_SPECIAL_PREPARATION_PICK_UP: u32 = 331;
    pub const BATTLE_SPECIAL_PREPARATION_PICK_DN: u32 = 332;
    pub const BATTLE_SELF_CHOICE_PICK_UP: u32 = 333;
    pub const BATTLE_ADD_BOND_LAYERS_UP: u32 = 339;
    pub const BATTLE_BOSS_ACTION_UP: u32 = 341;
    pub const BATTLE_BOSS_HISTORY_UP: u32 = 343;
    pub const BATTLE_BOSS_HISTORY_DN: u32 = 344;
    pub const BATTLE_BOSS_STEP_DN: u32 = 348;
    pub const BATTLE_USE_MAGIC_UP: u32 = 351;
    pub const BATTLE_SHOP_BUY_DN: u32 = 354;
    pub const BATTLE_OBSERVE_UP: u32 = 355;
    pub const BATTLE_CANCEL_OBSERVE_UP: u32 = 357;
    pub const BATTLE_CHAT_UP: u32 = 363;
    pub const BATTLE_CHAT_DN: u32 = 364;
    pub const BATTLE_SCENE_BROADCAST_DN: u32 = 366;
    pub const BATTLE_PAUSE_UP: u32 = 372;
    pub const BATTLE_RESUME_UP: u32 = 374;
    pub const BATTLE_USE_PLAYER_SKILL_UP: u32 = 376;
    pub const TEAM_STATUS_DN: u32 = 802;
    pub const TEAM_START_MATCH_UP: u32 = 813;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub message_id: u32,
    pub body: Vec<u8>,
}

/// The length field excludes the eight-byte header. The limit is caller policy.
/// EOF between frames returns None, and a partial frame returns UnexpectedEof.
/// Cancellation can consume a partial frame, so the caller must end the stream.
pub async fn read_frame<R: AsyncRead + Unpin + ?Sized>(
    reader: &mut R,
    max_payload_len: usize,
) -> io::Result<Option<Frame>> {
    let mut length = [0; 4];
    if !read_exact(reader, &mut length, true).await? {
        return Ok(None);
    }
    let length = u32::from_be_bytes(length) as usize;
    if length > max_payload_len {
        return Err(invalid_data("AutoChess frame payload exceeds limit"));
    }

    let mut message_id = [0; 4];
    read_exact(reader, &mut message_id, false).await?;
    let mut body = Vec::new();
    body.try_reserve_exact(length)
        .map_err(|error| io::Error::other(error.to_string()))?;
    body.resize(length, 0);
    read_exact(reader, &mut body, false).await?;
    Ok(Some(Frame {
        message_id: u32::from_be_bytes(message_id),
        body,
    }))
}

/// Flush remains the caller's responsibility. Cancellation requires closing the stream.
pub async fn write_frame<W: AsyncWrite + Unpin + ?Sized>(
    writer: &mut W,
    message_id: u32,
    body: &[u8],
) -> io::Result<()> {
    let length = u32::try_from(body.len())
        .map_err(|_| invalid_input("AutoChess frame payload exceeds u32"))?;
    let mut header = [0; HEADER_LEN];
    header[..4].copy_from_slice(&length.to_be_bytes());
    header[4..].copy_from_slice(&message_id.to_be_bytes());
    write_all(writer, &header).await?;
    write_all(writer, body).await
}

async fn read_exact<R: AsyncRead + Unpin + ?Sized>(
    reader: &mut R,
    mut remaining: &mut [u8],
    mut allow_eof: bool,
) -> io::Result<bool> {
    while !remaining.is_empty() {
        let read = poll_fn(|cx| {
            let mut buffer = ReadBuf::new(remaining);
            std::task::ready!(Pin::new(&mut *reader).poll_read(cx, &mut buffer))?;
            Poll::Ready(Ok::<_, io::Error>(buffer.filled().len()))
        })
        .await?;
        if read == 0 {
            return if allow_eof {
                Ok(false)
            } else {
                Err(truncated())
            };
        }
        remaining = &mut remaining[read..];
        allow_eof = false;
    }
    Ok(true)
}

async fn write_all<W: AsyncWrite + Unpin + ?Sized>(
    writer: &mut W,
    mut remaining: &[u8],
) -> io::Result<()> {
    while !remaining.is_empty() {
        let written = poll_fn(|cx| Pin::new(&mut *writer).poll_write(cx, remaining)).await?;
        if written == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "failed to write AutoChess frame",
            ));
        }
        remaining = &remaining[written..];
    }
    Ok(())
}

pub struct Reader<'a> {
    remaining: &'a [u8],
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { remaining: bytes }
    }

    pub fn remaining(&self) -> &'a [u8] {
        self.remaining
    }

    pub fn finish(self) -> io::Result<()> {
        if self.remaining.is_empty() {
            Ok(())
        } else {
            Err(invalid_data("trailing AutoChess payload bytes"))
        }
    }

    pub fn read_bytes(&mut self, length: usize) -> io::Result<&'a [u8]> {
        let (bytes, rest) = self
            .remaining
            .split_at_checked(length)
            .ok_or_else(truncated)?;
        self.remaining = rest;
        Ok(bytes)
    }

    fn read_array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let (bytes, rest) = self.remaining.split_first_chunk().ok_or_else(truncated)?;
        self.remaining = rest;
        Ok(*bytes)
    }

    pub fn read_u8(&mut self) -> io::Result<u8> {
        Ok(self.read_array::<1>()?[0])
    }

    pub fn read_i8(&mut self) -> io::Result<i8> {
        Ok(i8::from_be_bytes(self.read_array()?))
    }

    pub fn read_u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_be_bytes(self.read_array()?))
    }

    pub fn read_i16(&mut self) -> io::Result<i16> {
        Ok(i16::from_be_bytes(self.read_array()?))
    }

    pub fn read_u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_be_bytes(self.read_array()?))
    }

    pub fn read_i32(&mut self) -> io::Result<i32> {
        Ok(i32::from_be_bytes(self.read_array()?))
    }

    pub fn read_u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_be_bytes(self.read_array()?))
    }

    pub fn read_i64(&mut self) -> io::Result<i64> {
        Ok(i64::from_be_bytes(self.read_array()?))
    }

    pub fn read_bool(&mut self) -> io::Result<bool> {
        Ok(self.read_u8()? != 0)
    }

    pub fn read_string(&mut self) -> io::Result<&'a str> {
        let length = usize::from(self.read_u8()?);
        self.read_utf8(length)
    }

    pub fn read_string2(&mut self) -> io::Result<&'a str> {
        let length = usize::from(self.read_u16()?);
        self.read_utf8(length)
    }

    fn read_utf8(&mut self, length: usize) -> io::Result<&'a str> {
        std::str::from_utf8(self.read_bytes(length)?)
            .map_err(|_| invalid_data("invalid UTF-8 in AutoChess string"))
    }

    pub fn read_list2<T>(
        &mut self,
        mut read_item: impl FnMut(&mut Self) -> io::Result<T>,
    ) -> io::Result<Vec<T>> {
        let count = usize::from(self.read_u16()?);
        let mut items = Vec::with_capacity(count);
        for _ in 0..count {
            items.push(read_item(self)?);
        }
        Ok(items)
    }

    /// DataStreamUtil.ReadNullable (RVA 0x46ab090) consumes a List2 and keeps
    /// its first element, including when a sender supplies a count above one.
    pub fn read_nullable<T>(
        &mut self,
        mut read_item: impl FnMut(&mut Self) -> io::Result<T>,
    ) -> io::Result<Option<T>> {
        let count = self.read_u16()?;
        let mut first = None;
        for index in 0..count {
            let item = read_item(self)?;
            if index == 0 {
                first = Some(item);
            }
        }
        Ok(first)
    }
}

#[derive(Default)]
pub struct Writer {
    bytes: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn into_inner(self) -> Vec<u8> {
        self.bytes
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(bytes);
        self
    }

    pub fn write_u8(&mut self, value: u8) -> &mut Self {
        self.bytes.push(value);
        self
    }

    pub fn write_i8(&mut self, value: i8) -> &mut Self {
        self.write_bytes(&value.to_be_bytes())
    }

    pub fn write_u16(&mut self, value: u16) -> &mut Self {
        self.write_bytes(&value.to_be_bytes())
    }

    pub fn write_i16(&mut self, value: i16) -> &mut Self {
        self.write_bytes(&value.to_be_bytes())
    }

    pub fn write_u32(&mut self, value: u32) -> &mut Self {
        self.write_bytes(&value.to_be_bytes())
    }

    pub fn write_i32(&mut self, value: i32) -> &mut Self {
        self.write_bytes(&value.to_be_bytes())
    }

    pub fn write_u64(&mut self, value: u64) -> &mut Self {
        self.write_bytes(&value.to_be_bytes())
    }

    pub fn write_i64(&mut self, value: i64) -> &mut Self {
        self.write_bytes(&value.to_be_bytes())
    }

    pub fn write_bool(&mut self, value: bool) -> &mut Self {
        self.write_u8(u8::from(value))
    }

    pub fn write_string(&mut self, value: &str) -> io::Result<&mut Self> {
        let length = u8::try_from(value.len())
            .map_err(|_| invalid_input("AutoChess String exceeds u8 byte length"))?;
        self.write_u8(length).write_bytes(value.as_bytes());
        Ok(self)
    }

    pub fn write_string2(&mut self, value: &str) -> io::Result<&mut Self> {
        let length = u16::try_from(value.len())
            .map_err(|_| invalid_input("AutoChess String2 exceeds u16 byte length"))?;
        self.write_u16(length).write_bytes(value.as_bytes());
        Ok(self)
    }

    pub fn write_list2<T>(
        &mut self,
        items: &[T],
        mut write_item: impl FnMut(&mut Self, &T) -> io::Result<()>,
    ) -> io::Result<&mut Self> {
        let count = u16::try_from(items.len())
            .map_err(|_| invalid_input("AutoChess List2 exceeds u16 count"))?;
        self.write_u16(count);
        for item in items {
            write_item(self, item)?;
        }
        Ok(self)
    }

    pub fn write_nullable<T>(
        &mut self,
        item: Option<&T>,
        write_item: impl FnOnce(&mut Self, &T) -> io::Result<()>,
    ) -> io::Result<&mut Self> {
        self.write_u16(u16::from(item.is_some()));
        if let Some(item) = item {
            write_item(self, item)?;
        }
        Ok(self)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct JoinRequest<'a> {
    pub uid: &'a str,
    pub server_id: &'a str,
    pub server_token: &'a str,
}

impl<'a> JoinRequest<'a> {
    /// CommonJoinUp.OnWrite, RVA 0x2bbeeb0.
    pub fn decode(body: &'a [u8]) -> io::Result<Self> {
        let mut reader = Reader::new(body);
        let request = Self {
            uid: reader.read_string2()?,
            server_id: reader.read_string2()?,
            server_token: reader.read_string2()?,
        };
        reader.finish()?;
        Ok(request)
    }
}

/// CommonJoinDn.OnRead (RVA 0x2bbec30) reads time before retCode and reason.
pub fn encode_join_response(server_time: i64, ret_code: i32, reason: &str) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_i64(server_time).write_i32(ret_code);
    writer.write_string2(reason)?;
    Ok(writer.into_inner())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Heartbeat {
    pub sequence: u32,
    pub time: i64,
}

impl Heartbeat {
    /// HeartBeat.OnWrite 0x2bc2530 and HeartBeatRet.OnRead 0x2bc2360.
    pub fn decode(body: &[u8]) -> io::Result<Self> {
        let mut reader = Reader::new(body);
        let heartbeat = Self {
            sequence: reader.read_u32()?,
            time: reader.read_i64()?,
        };
        reader.finish()?;
        Ok(heartbeat)
    }

    pub fn encode(self) -> Vec<u8> {
        let mut writer = Writer::new();
        writer.write_u32(self.sequence).write_i64(self.time);
        writer.into_inner()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SceneInfo<'a> {
    pub scene_id: &'a str,
    pub address: &'a str,
    pub token: &'a str,
}

impl SceneInfo<'_> {
    /// STSceneInfo.Read, RVA 0x20d5200.
    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_string2(self.scene_id)?;
        writer.write_string2(self.address)?;
        writer.write_string2(self.token)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoundEnemyInfo<'a> {
    pub enemy_type: u8,
    pub enemy_key: &'a str,
    pub action_index: u8,
    pub count: u8,
    pub round: u8,
}

impl<'a> RoundEnemyInfo<'a> {
    /// AutoChessBattleRoundEnemyInfo.Write, RVA 0x2935670.
    fn read(reader: &mut Reader<'a>) -> io::Result<Self> {
        Ok(Self {
            enemy_type: reader.read_u8()?,
            enemy_key: reader.read_string2()?,
            action_index: reader.read_u8()?,
            count: reader.read_u8()?,
            round: reader.read_u8()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChessPosition {
    pub instance_id: i32,
    pub position: i32,
    pub direction: u8,
    pub chess_type: u8,
}

impl ChessPosition {
    /// AutoChessBattleChessPosUnitInfo.Write, RVA 0x2933c00.
    fn read(reader: &mut Reader<'_>) -> io::Result<Self> {
        Ok(Self {
            instance_id: reader.read_i32()?,
            position: reader.read_i32()?,
            direction: reader.read_u8()?,
            chess_type: reader.read_u8()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BattleKill {
    pub enemy_instance_id: i32,
    pub attacker_instance_id: i32,
    pub damage_source: u8,
}

impl BattleKill {
    fn read(reader: &mut Reader<'_>) -> io::Result<Self> {
        Ok(Self {
            enemy_instance_id: reader.read_i32()?,
            attacker_instance_id: reader.read_i32()?,
            damage_source: reader.read_u8()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CharacterBattleStatus {
    pub instance_id: i32,
    pub hp_ratio: u8,
    pub sp_ratio: u8,
    pub respawn_ratio: u8,
}

impl CharacterBattleStatus {
    fn read(reader: &mut Reader<'_>, legacy_season: bool) -> io::Result<Self> {
        Ok(Self {
            instance_id: reader.read_i32()?,
            hp_ratio: reader.read_u8()?,
            sp_ratio: reader.read_u8()?,
            respawn_ratio: if legacy_season { 0 } else { reader.read_u8()? },
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum BattleStepOperation {
    EnemyKilled = 1,
    EnemyEscaped = 2,
    CostBossHp = 3,
    SummonedEnemyEscaped = 4,
    EnemyAppear = 5,
    SummonedEnemyAppear = 6,
    EnemyFinished = 7,
    BossStateChanged = 8,
    BattleStateChanged = 9,
    PlayerStatusChanged = 10,
    CharacterBattleStatus = 11,
    AddBondLayer = 12,
    BossDamageStats = 20,
}

impl TryFrom<u8> for BattleStepOperation {
    type Error = io::Error;

    fn try_from(value: u8) -> io::Result<Self> {
        match value {
            1 => Ok(Self::EnemyKilled),
            2 => Ok(Self::EnemyEscaped),
            3 => Ok(Self::CostBossHp),
            4 => Ok(Self::SummonedEnemyEscaped),
            5 => Ok(Self::EnemyAppear),
            6 => Ok(Self::SummonedEnemyAppear),
            7 => Ok(Self::EnemyFinished),
            8 => Ok(Self::BossStateChanged),
            9 => Ok(Self::BattleStateChanged),
            10 => Ok(Self::PlayerStatusChanged),
            11 => Ok(Self::CharacterBattleStatus),
            12 => Ok(Self::AddBondLayer),
            20 => Ok(Self::BossDamageStats),
            _ => Err(invalid_data("unknown AutoChess battle step operation")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BattleStepAction {
    pub operation: BattleStepOperation,
    pub params: Vec<i32>,
}

impl BattleStepAction {
    /// AutoChessBattleStepActionData.Write, RVA 0x214a070.
    fn read(reader: &mut Reader<'_>) -> io::Result<Self> {
        Ok(Self {
            operation: BattleStepOperation::try_from(reader.read_u8()?)?,
            params: reader.read_list2(Reader::read_i32)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BattleBondChange {
    pub temporary: bool,
    pub bond_identifier: u8,
    pub add_count: i16,
    pub total_count: i16,
}

impl BattleBondChange {
    /// AutoChessSelfBattleBondAddInfo.Write, RVA 0x294a080.
    fn read(reader: &mut Reader<'_>) -> io::Result<Self> {
        Ok(Self {
            temporary: reader.read_bool()?,
            bond_identifier: reader.read_u8()?,
            add_count: reader.read_i16()?,
            total_count: reader.read_i16()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpBattleEnemy<'a> {
    pub owner_index: u8,
    pub enemy_id: &'a str,
    pub instance_id: i32,
    pub token: bool,
    pub special: bool,
}

impl<'a> HelpBattleEnemy<'a> {
    /// AutoChessBattleEscapedEnemyInfo.Write, RVA 0x2934060.
    fn read(reader: &mut Reader<'a>, legacy_season: bool) -> io::Result<Self> {
        Ok(Self {
            owner_index: reader.read_u8()?,
            enemy_id: reader.read_string2()?,
            instance_id: reader.read_i32()?,
            token: reader.read_bool()?,
            special: !legacy_season && reader.read_bool()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelpBattleKill<'a> {
    pub killer_index: u8,
    pub enemy: HelpBattleEnemy<'a>,
    pub attacker_instance_id: i32,
    pub damage_source: u8,
}

impl<'a> HelpBattleKill<'a> {
    /// AutoChessHelpBattleKillInfo.Write, RVA 0x2949c10.
    fn read(reader: &mut Reader<'a>, legacy_season: bool) -> io::Result<Self> {
        Ok(Self {
            killer_index: reader.read_u8()?,
            enemy: HelpBattleEnemy::read(reader, legacy_season)?,
            attacker_instance_id: reader.read_i32()?,
            damage_source: reader.read_u8()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BattleRequest<'a> {
    LoadingReady {
        round_enemies: Vec<RoundEnemyInfo<'a>>,
    },
    PreparationReady {
        ready_type: u8,
    },
    SelfBattleFinish {
        round: u8,
        from_rejoin: bool,
        escaped_instance_ids: Vec<i32>,
        escaped_token_instance_ids: Vec<i32>,
        killed: Vec<BattleKill>,
        characters: Vec<CharacterBattleStatus>,
    },
    HelpBattleFinish {
        round: u8,
        from_rejoin: bool,
        escaped: Vec<HelpBattleEnemy<'a>>,
        killed: Vec<HelpBattleKill<'a>>,
    },
    ShopRefresh,
    ShopBuy {
        request_id: i32,
        slot_id: u8,
        is_special: bool,
    },
    ShopFrozen {
        is_frozen: bool,
    },
    ShopUpgrade,
    UseEquip {
        char_chess_instance_id: i32,
        equip_chess_instance_id: i32,
        is_change_equip: bool,
        unload_instance_id: i32,
    },
    DestroyChess {
        instance_id: i32,
        chess_type: u8,
    },
    ChangePosition {
        deploy_count: u8,
        positions: Vec<ChessPosition>,
    },
    SpecialPreparationPick {
        slot_id: u8,
    },
    SelfChoicePick {
        slot_id: u8,
    },
    AddBondLayers {
        source_instance_id: i32,
        request_sequence: i16,
        changes: Vec<BattleBondChange>,
    },
    BossActions {
        sequence: i32,
        player_index: u8,
        actions: Vec<BattleStepAction>,
    },
    BossHistory {
        sequence: i32,
    },
    UseMagic {
        instance_id: i32,
        deploy_count: u8,
        positions: Vec<ChessPosition>,
    },
    UsePlayerSkill {
        target_type: u8,
        params: Vec<i32>,
    },
    Observe {
        player_index: u8,
    },
    CancelObserve,
    Chat {
        emoji_group: &'a str,
        emoji_id: &'a str,
    },
    Pause,
    Resume,
    Quit,
}

impl<'a> BattleRequest<'a> {
    /// Unknown message IDs return None. Known messages must consume the whole body.
    pub fn decode(
        message_id: u32,
        body: &'a [u8],
        legacy_season: bool,
    ) -> io::Result<Option<Self>> {
        let mut reader = Reader::new(body);
        let request = match message_id {
            message_id::BATTLE_LOADING_READY_UP => Self::LoadingReady {
                round_enemies: reader.read_list2(RoundEnemyInfo::read)?,
            },
            message_id::BATTLE_PREPARATION_READY_UP => Self::PreparationReady {
                ready_type: reader.read_u8()?,
            },
            // AutoChessBattleSceneSelfBattleFinishUp.OnWrite, RVA 0x2937530.
            message_id::BATTLE_SELF_FINISH_UP => Self::SelfBattleFinish {
                round: reader.read_u8()?,
                from_rejoin: reader.read_bool()?,
                escaped_instance_ids: reader.read_list2(Reader::read_i32)?,
                escaped_token_instance_ids: reader.read_list2(Reader::read_i32)?,
                killed: reader.read_list2(BattleKill::read)?,
                characters: reader
                    .read_list2(|reader| CharacterBattleStatus::read(reader, legacy_season))?,
            },
            // AutoChessBattleSceneHelpBattleFinishUp.OnWrite, RVA 0x2936550.
            message_id::BATTLE_HELP_FINISH_UP => Self::HelpBattleFinish {
                round: reader.read_u8()?,
                from_rejoin: reader.read_bool()?,
                escaped: reader
                    .read_list2(|reader| HelpBattleEnemy::read(reader, legacy_season))?,
                killed: reader.read_list2(|reader| HelpBattleKill::read(reader, legacy_season))?,
            },
            message_id::BATTLE_SHOP_REFRESH_UP => Self::ShopRefresh,
            // OnWrite 0x2937c20 narrows slotId to a byte despite its int field.
            message_id::BATTLE_SHOP_BUY_UP => Self::ShopBuy {
                request_id: reader.read_i32()?,
                slot_id: reader.read_u8()?,
                is_special: reader.read_bool()?,
            },
            message_id::BATTLE_SHOP_FROZEN_UP => Self::ShopFrozen {
                is_frozen: reader.read_bool()?,
            },
            message_id::BATTLE_SHOP_UPGRADE_UP => Self::ShopUpgrade,
            // AutoChessBattleSceneUseEquipUp.OnWrite, RVA 0x2938640.
            message_id::BATTLE_USE_EQUIP_UP => Self::UseEquip {
                char_chess_instance_id: reader.read_i32()?,
                equip_chess_instance_id: reader.read_i32()?,
                is_change_equip: reader.read_bool()?,
                unload_instance_id: reader.read_i32()?,
            },
            // AutoChessBattleSceneDestroyChessUp.OnWrite, RVA 0x2936340.
            message_id::BATTLE_DESTROY_CHESS_UP => Self::DestroyChess {
                instance_id: reader.read_i32()?,
                chess_type: reader.read_u8()?,
            },
            // OnWrite 0x2935df0 also narrows deployCount to one byte.
            message_id::BATTLE_CHANGE_POSITION_UP => Self::ChangePosition {
                deploy_count: reader.read_u8()?,
                positions: reader.read_list2(ChessPosition::read)?,
            },
            message_id::BATTLE_SPECIAL_PREPARATION_PICK_UP => Self::SpecialPreparationPick {
                slot_id: reader.read_u8()?,
            },
            message_id::BATTLE_SELF_CHOICE_PICK_UP => Self::SelfChoicePick {
                slot_id: reader.read_u8()?,
            },
            // AutoChessBattleSceneSelfBattleAddBondUp.OnWrite, RVA 0x2937310.
            message_id::BATTLE_ADD_BOND_LAYERS_UP => Self::AddBondLayers {
                source_instance_id: reader.read_i32()?,
                request_sequence: reader.read_i16()?,
                changes: reader.read_list2(BattleBondChange::read)?,
            },
            // AutoChessBattleSceneActionUp.OnWrite, RVA 0x2935790.
            message_id::BATTLE_BOSS_ACTION_UP => Self::BossActions {
                sequence: reader.read_i32()?,
                player_index: reader.read_u8()?,
                actions: reader.read_list2(BattleStepAction::read)?,
            },
            message_id::BATTLE_BOSS_HISTORY_UP => Self::BossHistory {
                sequence: reader.read_i32()?,
            },
            message_id::BATTLE_USE_MAGIC_UP => Self::UseMagic {
                instance_id: reader.read_i32()?,
                deploy_count: reader.read_u8()?,
                positions: reader.read_list2(ChessPosition::read)?,
            },
            message_id::BATTLE_USE_PLAYER_SKILL_UP => Self::UsePlayerSkill {
                target_type: reader.read_u8()?,
                params: reader.read_list2(Reader::read_i32)?,
            },
            message_id::BATTLE_OBSERVE_UP => Self::Observe {
                player_index: reader.read_u8()?,
            },
            message_id::BATTLE_CANCEL_OBSERVE_UP => Self::CancelObserve,
            message_id::BATTLE_CHAT_UP => Self::Chat {
                emoji_group: reader.read_string2()?,
                emoji_id: reader.read_string2()?,
            },
            message_id::BATTLE_PAUSE_UP => Self::Pause,
            message_id::BATTLE_RESUME_UP => Self::Resume,
            message_id::BATTLE_QUIT_UP => Self::Quit,
            _ => return Ok(None),
        };
        reader.finish()?;
        Ok(Some(request))
    }
}

fn invalid_data(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn invalid_input(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn truncated() -> io::Error {
    io::Error::new(io::ErrorKind::UnexpectedEof, "truncated AutoChess payload")
}
