//! IRRP 在协议正文前额外写入 i32 请求号。

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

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
    let Some(length) = crate::frame::read_length(reader).await? else {
        return Ok(None);
    };
    if length > max_payload_len {
        return Err(invalid_data("AutoChess frame payload exceeds limit"));
    }

    let message_id = reader.read_u32().await?;
    let mut body = Vec::new();
    body.try_reserve_exact(length)
        .map_err(|error| io::Error::other(error.to_string()))?;
    body.resize(length, 0);
    reader.read_exact(&mut body).await?;
    Ok(Some(Frame { message_id, body }))
}

impl Frame {
    pub(crate) fn empty(message_id: u32) -> Self {
        Self { message_id, body: Vec::new() }
    }

    /// Flush remains the caller's responsibility. Cancellation requires closing the stream.
    pub async fn write_to<W: AsyncWrite + Unpin + ?Sized>(&self, writer: &mut W) -> io::Result<()> {
        let length = u32::try_from(self.body.len())
            .map_err(|_| invalid_input("AutoChess frame payload exceeds u32"))?;
        let mut header = [0; HEADER_LEN];
        header[..4].copy_from_slice(&length.to_be_bytes());
        header[4..].copy_from_slice(&self.message_id.to_be_bytes());
        writer.write_all(&header).await?;
        writer.write_all(&self.body).await
    }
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

    pub fn read_bool(&mut self) -> io::Result<bool> {
        Ok(self.read_u8()? != 0)
    }

    pub fn read_string2(&mut self) -> io::Result<&'a str> {
        let length = usize::from(self.read_u16()?);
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

    pub(crate) fn into_frame(self, message_id: u32) -> Frame {
        Frame { message_id, body: self.bytes }
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.bytes.extend_from_slice(bytes);
        self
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

    pub fn write_strings(&mut self, strings: &[&str]) -> io::Result<()> {
        self.write_list2(strings, |writer, value| writer.write_string2(value).map(|_| ()))?;
        Ok(())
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

pub(crate) trait ReadField<'a>: Sized {
    fn read(reader: &mut Reader<'a>, legacy: bool) -> io::Result<Self>;
}

pub(crate) trait WriteField {
    fn put(&self, writer: &mut Writer, legacy: bool) -> io::Result<()>;

    fn encode_fields(&self, legacy: bool) -> io::Result<Vec<u8>> {
        let mut writer = Writer::new();
        self.put(&mut writer, legacy)?;
        Ok(writer.into_inner())
    }
}

macro_rules! integers {
    ($($ty:ty => $read:ident, $write:ident;)+) => {
        impl Reader<'_> {
            $(pub fn $read(&mut self) -> io::Result<$ty> {
                Ok(<$ty>::from_be_bytes(self.read_array()?))
            })+
        }

        impl Writer {
            $(pub fn $write(&mut self, value: $ty) -> &mut Self {
                self.write_bytes(&value.to_be_bytes())
            })+
        }

        $(
            impl<'a> ReadField<'a> for $ty {
                fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
                    reader.$read()
                }
            }

            impl WriteField for $ty {
                fn put(&self, writer: &mut Writer, _: bool) -> io::Result<()> {
                    writer.$write(*self);
                    Ok(())
                }
            }
        )+
    };
}

integers! {
    u8 => read_u8, write_u8;
    i8 => read_i8, write_i8;
    u16 => read_u16, write_u16;
    i16 => read_i16, write_i16;
    u32 => read_u32, write_u32;
    i32 => read_i32, write_i32;
    u64 => read_u64, write_u64;
    i64 => read_i64, write_i64;
}

impl<'a> ReadField<'a> for bool {
    fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
        reader.read_bool()
    }
}

impl<'a> ReadField<'a> for &'a str {
    fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
        reader.read_string2()
    }
}

impl<'a> ReadField<'a> for String {
    fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
        reader.read_string2().map(str::to_owned)
    }
}

impl<'a, T: ReadField<'a>> ReadField<'a> for Vec<T> {
    fn read(reader: &mut Reader<'a>, legacy: bool) -> io::Result<Self> {
        reader.read_list2(|reader| T::read(reader, legacy))
    }
}

impl WriteField for bool {
    fn put(&self, writer: &mut Writer, _: bool) -> io::Result<()> {
        writer.write_bool(*self);
        Ok(())
    }
}

impl WriteField for str {
    fn put(&self, writer: &mut Writer, _: bool) -> io::Result<()> {
        writer.write_string2(self).map(|_| ())
    }
}

impl WriteField for String {
    fn put(&self, writer: &mut Writer, legacy: bool) -> io::Result<()> {
        self.as_str().put(writer, legacy)
    }
}

impl<T: WriteField + ?Sized> WriteField for &T {
    fn put(&self, writer: &mut Writer, legacy: bool) -> io::Result<()> {
        (*self).put(writer, legacy)
    }
}

impl<T: WriteField> WriteField for [T] {
    fn put(&self, writer: &mut Writer, legacy: bool) -> io::Result<()> {
        writer.write_list2(self, |out, value| value.put(out, legacy))?;
        Ok(())
    }
}

impl<T: WriteField> WriteField for Vec<T> {
    fn put(&self, writer: &mut Writer, legacy: bool) -> io::Result<()> {
        self.as_slice().put(writer, legacy)
    }
}

impl<T: WriteField> WriteField for Option<T> {
    fn put(&self, writer: &mut Writer, legacy: bool) -> io::Result<()> {
        writer.write_nullable(self.as_ref(), |out, value| value.put(out, legacy))?;
        Ok(())
    }
}

// 字段按声明顺序写入。字符串、列表、可空值均沿用原生协议的 u16 前缀。
macro_rules! wire_records {
    ($($(#[$meta:meta])* struct $name:ident $(<$lt:lifetime>)? {
        $($(#[$flag:ident])* $field:ident: $ty:ty,)+
    })+) => {$(
        $(#[$meta])*
        pub struct $name $(<$lt>)? {
            $(pub $field: $ty,)+
        }

        impl $(<$lt>)? WriteField for $name $(<$lt>)? {
            fn put(&self, out: &mut Writer, legacy: bool) -> io::Result<()> {
                $(wire_records!(@field out, legacy, self.$field $(, $flag)*);)+
                Ok(())
            }
        }
    )+};
    (@field $out:ident, $legacy:ident, $value:expr, current $(, $flag:ident)*) => {
        if !$legacy {
            wire_records!(@field $out, $legacy, $value $(, $flag)*);
        }
    };
    (@field $out:ident, $legacy:ident, $value:expr, seat) => {
        $out.write_u8(wire_player_index($value, $legacy));
    };
    (@field $out:ident, $legacy:ident, $value:expr, signed_seat) => {
        $out.write_i8(wire_signed_player_index($value, $legacy));
    };
    (@field $out:ident, $legacy:ident, $value:expr, byte) => {
        $out.write_u8($value as u8);
    };
    (@field $out:ident, $legacy:ident, $value:expr) => {
        $value.put($out, $legacy)?;
    };
}
pub(crate) use wire_records;

// 未知消息交给各频道处理，已知消息必须恰好读完整个正文。
macro_rules! wire_requests {
    ($(#[$meta:meta])* enum $name:ident $(<$lt:lifetime>)? {
        $($id:pat => $variant:ident $({ $($field:ident: $ty:ty),+ $(,)? })?,)+
        $(; $fallback:ident)?
    }) => {
        $(#[$meta])*
        pub enum $name $(<$lt>)? {
            $($variant $({ $($field: $ty),+ })?,)+
            $($fallback,)?
        }

        impl $(<$lt>)? $name $(<$lt>)? {
            fn parse(id: u32, body: & $( $lt )? [u8], legacy: bool) -> io::Result<Option<Self>> {
                let mut reader = Reader::new(body);
                let request = match id {
                    $($id => Self::$variant $({
                        $($field: $crate::autochess::codec::ReadField::read(&mut reader, legacy)?),+
                    })?,)+
                    _ => return Ok(None),
                };
                reader.finish()?;
                Ok(Some(request))
            }
        }
    };
}
pub(crate) use wire_requests;

pub fn encode_chat(uid: &str, emoji_group: &str, emoji_id: &str) -> io::Result<Vec<u8>> {
    let mut writer = Writer::new();
    writer.write_string2(uid)?.write_string2(emoji_group)?.write_string2(emoji_id)?;
    Ok(writer.into_inner())
}

#[derive(Clone, PartialEq, Eq)]
pub struct JoinRequest<'a> {
    pub uid: &'a str,
    pub server_id: &'a str,
    pub server_token: &'a str,
}

impl<'a> JoinRequest<'a> {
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

pub(crate) const MAX_STATS_BYTES: u64 = 2 * 1024 * 1024;

pub(crate) fn read_battle_stats(reader: impl std::io::Read) -> Option<serde_json::Value> {
    use std::io::Read;
    let mut decoded = Vec::new();
    reader.take(MAX_STATS_BYTES + 1).read_to_end(&mut decoded).ok()?;
    if decoded.len() as u64 > MAX_STATS_BYTES {
        return None;
    }
    dtnext_json::from_slice(&decoded).ok()
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct SceneInfo<'a> {
    pub scene_id: &'a str,
    pub address: &'a str,
    pub token: &'a str,
}

impl SceneInfo<'_> {
    pub fn write(&self, writer: &mut Writer) -> io::Result<()> {
        writer.write_string2(self.scene_id)?;
        writer.write_string2(self.address)?;
        writer.write_string2(self.token)?;
        Ok(())
    }
}

wire_records! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct RoundEnemyInfo<'a> {
        enemy_type: u8,
        enemy_key: &'a str,
        action_index: u8,
        count: u8,
        round: u8,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct ChessPosition {
        instance_id: i32,
        position: i32,
        direction: u8,
        chess_type: u8,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct CharacterBattleStatus {
        instance_id: i32,
        hp_ratio: u8,
        sp_ratio: u8,
        #[current] respawn_ratio: u8,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    struct BattleStepAction {
        #[byte] operation: BattleStepOperation,
        params: Vec<i32>,
    }
}

impl<'a> ReadField<'a> for RoundEnemyInfo<'a> {
    fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
        Ok(Self {
            enemy_type: reader.read_u8()?,
            enemy_key: reader.read_string2()?,
            action_index: reader.read_u8()?,
            count: reader.read_u8()?,
            round: reader.read_u8()?,
        })
    }
}

impl<'a> ReadField<'a> for ChessPosition {
    fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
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

impl<'a> ReadField<'a> for BattleKill {
    fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
        Ok(Self {
            enemy_instance_id: reader.read_i32()?,
            attacker_instance_id: reader.read_i32()?,
            damage_source: reader.read_u8()?,
        })
    }
}

impl<'a> ReadField<'a> for CharacterBattleStatus {
    fn read(reader: &mut Reader<'a>, legacy_season: bool) -> io::Result<Self> {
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

impl<'a> ReadField<'a> for BattleStepAction {
    fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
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

impl<'a> ReadField<'a> for BattleBondChange {
    fn read(reader: &mut Reader<'a>, _: bool) -> io::Result<Self> {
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

impl<'a> ReadField<'a> for HelpBattleEnemy<'a> {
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

impl<'a> ReadField<'a> for HelpBattleKill<'a> {
    fn read(reader: &mut Reader<'a>, legacy_season: bool) -> io::Result<Self> {
        Ok(Self {
            killer_index: reader.read_u8()?,
            enemy: HelpBattleEnemy::read(reader, legacy_season)?,
            attacker_instance_id: reader.read_i32()?,
            damage_source: reader.read_u8()?,
        })
    }
}

wire_requests! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    enum BattleRequest<'a> {
        message_id::BATTLE_LOADING_READY_UP => LoadingReady { round_enemies: Vec<RoundEnemyInfo<'a>> },
        message_id::BATTLE_PREPARATION_READY_UP => PreparationReady { ready_type: u8 },
        message_id::BATTLE_SELF_FINISH_UP => SelfBattleFinish {
            round: u8,
            from_rejoin: bool,
            escaped_instance_ids: Vec<i32>,
            escaped_token_instance_ids: Vec<i32>,
            killed: Vec<BattleKill>,
            characters: Vec<CharacterBattleStatus>,
        },
        message_id::BATTLE_HELP_FINISH_UP => HelpBattleFinish {
            round: u8,
            from_rejoin: bool,
            escaped: Vec<HelpBattleEnemy<'a>>,
            killed: Vec<HelpBattleKill<'a>>,
        },
        message_id::BATTLE_SHOP_REFRESH_UP => ShopRefresh,
        // OnWrite 0x2937c20 narrows slotId to a byte despite its int field.
        message_id::BATTLE_SHOP_BUY_UP => ShopBuy {
            request_id: i32,
            slot_id: u8,
            is_special: bool,
        },
        message_id::BATTLE_SHOP_FROZEN_UP => ShopFrozen { is_frozen: bool },
        message_id::BATTLE_SHOP_UPGRADE_UP => ShopUpgrade,
        message_id::BATTLE_USE_EQUIP_UP => UseEquip {
            char_chess_instance_id: i32,
            equip_chess_instance_id: i32,
            is_change_equip: bool,
            unload_instance_id: i32,
        },
        message_id::BATTLE_DESTROY_CHESS_UP => DestroyChess { instance_id: i32, chess_type: u8 },
        // OnWrite 0x2935df0 also narrows deployCount to one byte.
        message_id::BATTLE_CHANGE_POSITION_UP => ChangePosition {
            deploy_count: u8,
            positions: Vec<ChessPosition>,
        },
        message_id::BATTLE_SPECIAL_PREPARATION_PICK_UP => SpecialPreparationPick { slot_id: u8 },
        message_id::BATTLE_SELF_CHOICE_PICK_UP => SelfChoicePick { slot_id: u8 },
        message_id::BATTLE_ADD_BOND_LAYERS_UP => AddBondLayers {
            source_instance_id: i32,
            request_sequence: i16,
            changes: Vec<BattleBondChange>,
        },
        message_id::BATTLE_BOSS_ACTION_UP => BossActions {
            sequence: i32,
            player_index: u8,
            actions: Vec<BattleStepAction>,
        },
        message_id::BATTLE_BOSS_HISTORY_UP => BossHistory { sequence: i32 },
        message_id::BATTLE_USE_MAGIC_UP => UseMagic {
            instance_id: i32,
            deploy_count: u8,
            positions: Vec<ChessPosition>,
        },
        message_id::BATTLE_USE_PLAYER_SKILL_UP => UsePlayerSkill { target_type: u8, params: Vec<i32> },
        message_id::BATTLE_OBSERVE_UP => Observe { player_index: u8 },
        message_id::BATTLE_CANCEL_OBSERVE_UP => CancelObserve,
        message_id::BATTLE_CHAT_UP => Chat { emoji_group: &'a str, emoji_id: &'a str },
        message_id::BATTLE_PAUSE_UP => Pause,
        message_id::BATTLE_RESUME_UP => Resume,
        message_id::BATTLE_QUIT_UP => Quit,
    }
}

impl<'a> BattleRequest<'a> {
    /// Unknown message IDs return None. Known messages must consume the whole body.
    pub fn decode(
        message_id: u32,
        body: &'a [u8],
        legacy_season: bool,
    ) -> io::Result<Option<Self>> {
        Self::parse(message_id, body, legacy_season)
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
